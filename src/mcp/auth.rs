//! Per-request MCP authorization: Origin allow-listing (anti-DNS-rebinding),
//! the agent key, and protocol-version validation. This is the security
//! gate the `/mcp` transport runs before dispatching any tool; it is distinct
//! from the static configuration parsing in `config`.

use std::net::IpAddr;
use std::time::Duration;

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::mcp::protocol::jsonrpc_error_response;
use crate::people::{Agent, PeopleAccess, Refused};

use super::config::{McpConfig, is_supported_protocol_version};
use super::limits::retry_after_seconds;

const DEMO_TAKES_NO_AGENT: &str = "This Hatchdoor is a public demo right now, so no agent key works here. Tell the person you work for: whoever runs this server can switch the demo off, and your key then works again.";

/// Who is asking, once MCP is on, the page that asks is an allowed one and the
/// key works, in that order. Counts as a use of the key.
pub async fn validate_mcp_request(
    headers: &HeaderMap,
    address: Option<IpAddr>,
    config: &McpConfig,
    people: &PeopleAccess,
) -> Result<Agent, Box<Response>> {
    // ADR-63 decision 8. Whatever the key, and whether or not agent access is
    // on or anybody is picked.
    if people.is_a_demo() {
        return Err(Box::new(jsonrpc_error_response(
            StatusCode::FORBIDDEN,
            Value::Null,
            -32001,
            DEMO_TAKES_NO_AGENT.to_string(),
        )));
    }

    if !config.enabled {
        return Err(Box::new(StatusCode::NOT_FOUND.into_response()));
    }

    if let Some(origin) = headers.get(header::ORIGIN).and_then(header_to_str)
        && !is_allowed_origin(origin, &config.allowed_origins)
    {
        return Err(Box::new(jsonrpc_error_response(
            StatusCode::FORBIDDEN,
            Value::Null,
            -32000,
            "Forbidden MCP origin".to_string(),
        )));
    }

    let agent = match crate::auth::presented_bearer(headers) {
        Some(secret) => people.agent_behind(secret, address).await,
        None => Err(Refused::NoSuchKey),
    };
    agent.map_err(|refused| {
        Box::new(match refused {
            Refused::TooManyTries(wait) => too_many_tries(wait),
            Refused::TokenFrom2xEnded(_) => unauthorized(&refused.told().message),
            _ => unauthorized(
                "Missing or unknown agent key. It may have ended or been cancelled: ask the person you work for to make one on their own page in the Hatchdoor web app.",
            ),
        })
    })
}

/// Another unknown key, after too many of them from the same address.
fn too_many_tries(wait: Duration) -> Response {
    (
        [(
            header::RETRY_AFTER,
            retry_after_seconds(wait).to_string(),
        )],
        jsonrpc_error_response(
            StatusCode::TOO_MANY_REQUESTS,
            Value::Null,
            -32001,
            "Unknown agent key, after too many wrong tries from this address. Wait before the next one. A key made in Hatchdoor that works is let in at once.".to_string(),
        ),
    )
        .into_response()
}

/// Hatchdoor's own refusal, marked so the web app can tell it from
/// a sign-in proxy's `401` (#812).
fn unauthorized(message: &str) -> Response {
    (
        [crate::auth::AUTH_REQUIRED_HEADER],
        jsonrpc_error_response(
            StatusCode::UNAUTHORIZED,
            Value::Null,
            -32001,
            message.to_string(),
        ),
    )
        .into_response()
}

/// Rejects a request whose declared protocol revision is retired/unknown.
/// Runs after the body is buffered so the JSON-RPC error can echo the
/// request's `id` (SEP-2575: error responses carry the request id); the
/// earlier origin/bearer checks stay pre-buffer by design.
pub fn reject_unsupported_protocol_version(
    headers: &HeaderMap,
    request_id: Value,
) -> Result<(), Box<Response>> {
    if let Some(protocol_version) = headers
        .get("MCP-Protocol-Version")
        .or_else(|| headers.get("Mcp-Protocol-Version"))
        .and_then(header_to_str)
        && !is_supported_protocol_version(protocol_version)
    {
        return Err(Box::new(jsonrpc_error_response(
            StatusCode::BAD_REQUEST,
            request_id,
            -32002,
            format!("Unsupported MCP protocol version: {protocol_version}"),
        )));
    }

    Ok(())
}

fn header_to_str(value: &HeaderValue) -> Option<&str> {
    value.to_str().ok()
}

pub fn is_allowed_origin(origin: &str, allowed_origins: &[String]) -> bool {
    let origin = origin.trim().trim_end_matches('/');
    allowed_origins
        .iter()
        .map(|allowed| allowed.trim().trim_end_matches('/'))
        .any(|allowed| origin_matches_allowed(origin, allowed))
}

pub fn origin_matches_allowed(origin: &str, allowed: &str) -> bool {
    if origin == allowed {
        return true;
    }

    let Some((scheme, host)) = allowed.split_once("://") else {
        return false;
    };

    if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return false;
    }

    let with_port_prefix = format!("{scheme}://{host}:");
    origin
        .strip_prefix(&with_port_prefix)
        .map(|port| !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::config::McpConfig;

    #[tokio::test]
    async fn validate_mcp_request_takes_an_agent_key_with_the_scheme_in_any_case() {
        let mut config = McpConfig::disabled();
        config.enabled = true;
        let people = PeopleAccess::for_tests();
        people.test_agent_key("secret", crate::people::Level::Read);
        for (value, accepted) in [
            (Some("Bearer secret"), true),
            (Some("bearer secret"), true),
            (Some("BEARER  secret"), true),
            (Some("bearer wrong"), false),
            (Some("Bearersecret"), false),
            (None, false),
        ] {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert(header::AUTHORIZATION, HeaderValue::from_static(value));
            }
            let result = validate_mcp_request(&headers, None, &config, &people).await;
            assert_eq!(result.is_ok(), accepted, "{value:?}");
            if let Err(response) = result {
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
                assert_eq!(response.headers()["x-hatchdoor-auth"], "required");
            }
        }
    }

    #[test]
    fn origin_matching_allows_only_exact_or_local_port_variants() {
        assert!(origin_matches_allowed(
            "http://127.0.0.1:42824",
            "http://127.0.0.1"
        ));
        assert!(origin_matches_allowed(
            "http://localhost:5173",
            "http://localhost"
        ));
        assert!(origin_matches_allowed(
            "https://app.example",
            "https://app.example"
        ));
        assert!(!origin_matches_allowed(
            "https://app.example:443",
            "https://app.example"
        ));
        assert!(!origin_matches_allowed(
            "https://evil.example",
            "https://app.example"
        ));
    }
}
