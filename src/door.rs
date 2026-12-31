//! What every request passes first, whatever route it is for (ADR-58
//! decisions 8 and 11): plain HTTP stops at the home network, and every
//! answer carries the headers that tell a browser what a page of Hatchdoor's
//! may do.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::app_state::AppState;
use crate::arrival::{Arrival, ArrivalRules};
use crate::handlers::spa::needs_https_page;

/// Marks a `403` as the refusal of plain HTTP, so the web app shows its page
/// for that whatever it asked: `required` from outside, `required-everywhere`
/// with "HTTPS only" on.
const HTTPS_NEEDED: HeaderName = HeaderName::from_static("x-hatchdoor-https");

/// What a program is told. It names the reason and what to do about it.
const NEEDS_HTTPS: &str = "This Hatchdoor needs HTTPS from outside its home network. Use its \
                           address that starts with https://.";
const NEEDS_HTTPS_EVERYWHERE: &str = "This Hatchdoor needs HTTPS from everywhere, its home \
                                      network included. Use its address that starts with https://.";

/// Browsers remember it this long, also once "HTTPS only" is off again.
const HSTS: &str = "max-age=31536000";

pub(crate) async fn pass(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let counter = state.demo_analytics.as_ref().filter(|_| state.demo_mode);
    let origin = counter.and_then(|umami| origin_of(&umami.script));
    let rules = match ArrivalRules::from_snapshot(&state.runtime_snapshot()) {
        Ok(rules) => rules,
        // The start refuses these settings. Nobody gets in under rules that
        // cannot be read.
        Err(error) => {
            tracing::error!("Every request is refused: {error}");
            let mut answer = StatusCode::INTERNAL_SERVER_ERROR.into_response();
            protect(answer.headers_mut(), origin);
            return answer;
        }
    };
    let arrival = Arrival::of(&rules, request.extensions(), request.headers());
    request.extensions_mut().insert(arrival);

    let path = request.uri().path();
    let mut answer = if lets_in(&rules, &arrival, state.demo_mode)
        || (is_probe(path) && arrival.may_ask_for_health())
    {
        next.run(request).await
    } else if is_public_file(request.method(), path) {
        // The page that says no is drawn with these. Whoever asks is a
        // stranger: what they sent came over a connection anybody can read.
        let headers = request.headers_mut();
        headers.remove(header::COOKIE);
        headers.remove(header::AUTHORIZATION);
        next.run(request).await
    } else {
        state.people.refused_plain_http(arrival.address);
        refuse(&request, rules.https_only)
    };
    protect(answer.headers_mut(), origin);
    if rules.https_only && arrival.https {
        // Browsers ignore it over plain HTTP.
        let headers = answer.headers_mut();
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static(HSTS),
        );
    }
    answer
}

/// Whether a request that arrives like this gets further than here.
///
/// ADR-63 decision 9: a demo has no sign-in to protect, so plain HTTP will do
/// from anywhere.
pub(crate) fn lets_in(rules: &ArrivalRules, arrival: &Arrival, demo: bool) -> bool {
    arrival.https
        || arrival.is_from_this_computer()
        || (!rules.https_only && (demo || arrival.is_from_home()))
}

/// What the health check of a container asks, from inside it.
fn is_probe(path: &str) -> bool {
    matches!(path, "/health" | crate::server::READINESS_PATH)
}

/// The built app, which is the same for everybody and holds nothing of anyone,
/// and the manual that link on the page opens.
fn is_public_file(method: &Method, path: &str) -> bool {
    let is_top_level_file = || {
        path.strip_prefix('/')
            .is_some_and(|name| !name.contains('/') && name.contains('.'))
    };
    matches!(*method, Method::GET | Method::HEAD)
        && (["/assets/", "/icons/", "/docs/"]
            .iter()
            .any(|folder| path.starts_with(folder))
            || is_top_level_file())
}

fn refuse(request: &Request, everywhere: bool) -> Response {
    let (mark, reason) = if everywhere {
        ("required-everywhere", NEEDS_HTTPS_EVERYWHERE)
    } else {
        ("required", NEEDS_HTTPS)
    };
    let path = request.uri().path();
    let is_navigation = matches!(*request.method(), Method::GET | Method::HEAD)
        && request
            .headers()
            .get_all(header::ACCEPT)
            .iter()
            .any(|accept| {
                let accept = accept.as_bytes();
                accept.windows(9).any(|part| part == b"text/html")
            });
    let mut answer = if path == "/mcp" || path.starts_with("/mcp/") {
        crate::mcp::protocol::jsonrpc_error_response(
            StatusCode::FORBIDDEN,
            Value::Null,
            -32000,
            reason.to_string(),
        )
    } else if is_navigation {
        (StatusCode::FORBIDDEN, needs_https_page(everywhere)).into_response()
    } else {
        let body = json!({ "code": "https_needed", "error": reason });
        (StatusCode::FORBIDDEN, axum::Json(body)).into_response()
    };
    answer
        .headers_mut()
        .insert(HTTPS_NEEDED, HeaderValue::from_static(mark));
    answer
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}

/// #702: no site may show an answer in a frame, its own included, so a hidden
/// frame cannot trick a click. Scripts come from Hatchdoor alone, and a page
/// talks to Hatchdoor alone, `analytics` excepted: the origin of the script a
/// demo counts its visits with (ADR-55). An answer that already has a policy,
/// such as the `sandbox` of an SVG, keeps it and gains this one.
fn protect(headers: &mut HeaderMap, analytics: Option<&str>) {
    let own = {
        let from = analytics.map_or_else(String::new, |origin| format!(" {origin}"));
        format!(
            "script-src 'self'{from}; connect-src 'self'{from}; object-src 'none'; \
             base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        )
    };
    let policy = match headers.get(header::CONTENT_SECURITY_POLICY) {
        Some(existing) if !existing.is_empty() => {
            [existing.as_bytes(), b"; ", own.as_bytes()].concat()
        }
        _ => own.into_bytes(),
    };
    let policy = HeaderValue::from_bytes(&policy)
        .unwrap_or_else(|_| HeaderValue::from_static("default-src 'none'"));
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Not `no-referrer`: a browser then sends `Origin: null` with a change,
    // which over plain HTTP is all that says it came from Hatchdoor's page.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
}

/// `https://example.com` of `https://example.com/script.js`. The start took
/// only a plain address without a query.
fn origin_of(address: &str) -> Option<&str> {
    let after_scheme = address.find("://")? + 3;
    let end = address[after_scheme..]
        .find('/')
        .map_or(address.len(), |slash| after_scheme + slash);
    Some(&address[..end])
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::Router;
    use axum::body::{Body, to_bytes};
    use tempfile::TempDir;
    use tower::ServiceExt;

    use crate::arrival::{HTTPS_ONLY, TRUSTED_PROXY};
    use crate::config::log_capture::CapturedLogs;
    use crate::handlers::spa::serve_test_index;
    use crate::server::test_instance::{
        FIRST_ADMIN, FIRST_PASSWORD, TestInstance, post_json, stopped_clock,
    };

    use super::*;

    const APP: &str = "<html><body><div id=\"root\"></div></body></html>";
    const API: &str = "/api/v1/session";
    const HOME: &str = "192.168.1.20";
    const OUTSIDE: &str = "203.0.113.9";
    const PROXY: &str = "172.18.0.5";
    const HTTPS_OUTSIDE: [(&str, &str); 2] =
        [("x-forwarded-for", OUTSIDE), ("x-forwarded-proto", "https")];

    async fn started(data: &TempDir, settings: &[(&str, &str)]) -> TestInstance {
        serve_test_index(APP);
        TestInstance::start(data.path(), settings, &stopped_clock())
            .await
            .expect("start")
    }

    fn data_folder() -> TempDir {
        TempDir::new_in("/tmp").expect("data folder")
    }

    fn from(instance: &TestInstance, address: &str) -> Router {
        let address = address.parse().expect("address");
        instance.app_from(SocketAddr::new(address, 50_001))
    }

    async fn ask(app: &Router, uri: &str, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::get(uri).header("host", "localhost");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::empty()).expect("request");
        app.clone().oneshot(request).await.expect("response")
    }

    async fn text(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX);
        String::from_utf8(bytes.await.expect("body").to_vec()).expect("text")
    }

    async fn status(instance: &TestInstance, address: &str, headers: &[(&str, &str)]) -> u16 {
        let answer = ask(&from(instance, address), API, headers).await;
        answer.status().as_u16()
    }

    #[tokio::test]
    async fn plain_http_is_served_at_home_and_refused_from_elsewhere() {
        let data = data_folder();
        let instance = started(&data, &[("HATCHDOOR_MCP_ENABLED", "true")]).await;
        for address in [
            "127.0.0.1",
            "::1",
            HOME,
            "10.1.2.3",
            "172.31.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "100.127.255.254",
            "::ffff:192.168.1.20",
            "fd7a:115c:a1e0::1",
            "fe80::1",
        ] {
            assert_eq!(status(&instance, address, &[]).await, 200, "{address}");
        }
        for address in [
            OUTSIDE,
            "100.128.0.1",
            "172.32.0.1",
            "2001:db8::7",
            "8.8.8.8",
        ] {
            assert_eq!(status(&instance, address, &[]).await, 403, "{address}");
        }

        let app = from(&instance, OUTSIDE);
        for page in [
            "/",
            "/settings",
            "/setup",
            "/v/some/n/note",
            "/api/v1/vaults",
        ] {
            let accept = [("accept", "text/html,application/xhtml+xml,*/*;q=0.8")];
            let answer = ask(&app, page, &accept).await;
            assert_eq!(answer.status(), 403, "{page}");
            assert_eq!(answer.headers()["cache-control"], "no-store");
            let shown = text(answer).await;
            assert!(shown.contains("<div id=\"root\">"), "{shown}");
            assert!(
                shown.contains("Hatchdoor won't sign you in here"),
                "{shown}"
            );
        }
        for uri in [API, "/api/v1/vaults", "/health", "/ready", "/nope"] {
            let answer = ask(&app, uri, &[]).await;
            assert_eq!(answer.status(), 403, "{uri}");
            assert_eq!(answer.headers()["x-hatchdoor-https"], "required");
            let told: Value = serde_json::from_str(&text(answer).await).expect("json");
            assert_eq!(told["code"], "https_needed");
            assert!(
                told["error"]
                    .as_str()
                    .is_some_and(|told| told.contains("HTTPS"))
            );
        }
        let asked = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        let agent = app.clone().oneshot(post_json("/mcp", asked)).await;
        let agent = agent.expect("response");
        assert_eq!(agent.status(), 403);
        let told: Value = serde_json::from_str(&text(agent).await).expect("json");
        let message = told["error"]["message"].as_str().expect("message");
        assert!(message.contains("needs HTTPS"), "{message}");
        instance.stop().await;
    }

    /// What the page needs to draw itself and to open the manual. A sign-in
    /// that comes along has crossed the open internet and is not looked at.
    #[tokio::test]
    async fn the_public_files_are_served_from_everywhere_as_to_a_stranger() {
        let data = data_folder();
        let instance = started(&data, &[]).await;
        let cookie = instance.set_up(data.path()).await;
        let at_home = ask(&from(&instance, HOME), API, &[("cookie", &cookie)]).await;
        assert!(text(at_home).await.contains("signed_in"));

        let app = from(&instance, OUTSIDE);
        for uri in [
            "/docs/index.md",
            "/llms.txt",
            "/assets/none.js",
            "/theme.js",
        ] {
            assert_ne!(ask(&app, uri, &[]).await.status(), 403, "{uri}");
        }
        let private = crate::docs_bundle::manual()
            .pages()
            .iter()
            .find(|page| page.private)
            .map(|page| format!("/docs/{}.md", page.name));
        if let Some(private) = private {
            let signed_in = [("cookie", &*cookie)];
            let at_home = ask(&from(&instance, HOME), &private, &signed_in).await;
            assert_eq!(at_home.status(), 200, "{private}");
            assert_ne!(ask(&app, &private, &signed_in).await.status(), 200);
        }
        // Reading them is all.
        let changed = post_json("/assets/none.js", json!({}));
        let answer = app.clone().oneshot(changed).await.expect("response");
        assert_eq!(answer.status(), 403);
        instance.stop().await;
    }

    #[tokio::test]
    async fn only_the_named_proxy_is_believed() {
        let data = data_folder();
        let instance = started(&data, &[(TRUSTED_PROXY, "172.18.0.0/24")]).await;
        let plain = [("x-forwarded-for", OUTSIDE), ("x-forwarded-proto", "http")];
        assert_eq!(status(&instance, PROXY, &HTTPS_OUTSIDE).await, 200);
        assert_eq!(status(&instance, PROXY, &plain).await, 403);
        assert_eq!(status(&instance, PROXY, &plain[..1]).await, 403, "not said");
        // A proxy that does not say from whom: an address nobody can see.
        assert_eq!(status(&instance, PROXY, &plain[1..]).await, 200);
        // What somebody else says is ignored, for better and for worse.
        assert_eq!(status(&instance, OUTSIDE, &HTTPS_OUTSIDE).await, 403);
        assert_eq!(status(&instance, "172.18.1.5", &plain).await, 200);
        let claims_home = [("x-forwarded-for", HOME)];
        assert_eq!(status(&instance, OUTSIDE, &claims_home).await, 403);
        instance.stop().await;
    }

    #[tokio::test]
    async fn https_only_leaves_plain_http_to_the_servers_own_computer() {
        let data = data_folder();
        let settings = [
            (HTTPS_ONLY, "true"),
            (TRUSTED_PROXY, PROXY),
            ("HATCHDOOR_MCP_ENABLED", "true"),
        ];
        let instance = started(&data, &settings).await;
        let answer = ask(&from(&instance, HOME), API, &[]).await;
        assert_eq!(answer.status(), 403);
        assert_eq!(answer.headers()["x-hatchdoor-https"], "required-everywhere");
        // Whoever is at home is not told that they are outside.
        for headers in [&[][..], &[("accept", "text/html")]] {
            let said = text(ask(&from(&instance, HOME), "/", headers).await).await;
            assert!(
                !said.contains("outside") && said.contains("https://"),
                "{said}"
            );
        }
        assert_eq!(status(&instance, PROXY, &[]).await, 403, "nobody seen");
        for header in ["forwarded", "x-forwarded-for", "x-real-ip"] {
            let through_another = [(header, "127.0.0.1")];
            assert_eq!(status(&instance, "127.0.0.1", &through_another).await, 403);
        }
        let asked = || {
            post_json(
                "/mcp",
                json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
            )
        };
        let agent = from(&instance, HOME).oneshot(asked()).await;
        let agent = agent.expect("response");
        assert_eq!(agent.status(), 403);
        let said = text(agent).await;
        assert!(said.contains("HTTPS from everywhere"), "{said}");
        let agent = from(&instance, "127.0.0.1").oneshot(asked()).await;
        assert_eq!(agent.expect("response").status(), 401, "it has no key");

        // The way back in, for whoever sits at the server.
        instance.set_up(data.path()).await;
        let sign_in = json!({
            "sign_in_name": FIRST_ADMIN,
            "password": FIRST_PASSWORD,
            "authenticator_code": instance.next_code(),
        });
        let made = from(&instance, "::1").oneshot(post_json("/api/v1/sign-in", sign_in));
        assert_eq!(made.await.expect("response").status(), 200);

        let hsts = "strict-transport-security";
        let answer = ask(&from(&instance, PROXY), API, &HTTPS_OUTSIDE).await;
        assert_eq!(answer.status(), 200);
        assert_eq!(answer.headers()[hsts], "max-age=31536000");
        instance.stop().await;

        let instance = started(&data, &settings[1..]).await;
        let answer = ask(&from(&instance, PROXY), API, &HTTPS_OUTSIDE).await;
        assert_eq!(answer.status(), 200);
        assert!(!answer.headers().contains_key(hsts));
        instance.stop().await;
    }

    /// The image asks this from inside the container, also where the proxy
    /// that is named shares the container's network.
    #[tokio::test]
    async fn the_health_check_of_the_container_always_gets_an_answer() {
        let data = data_folder();
        let settings = [(HTTPS_ONLY, "true"), (TRUSTED_PROXY, "127.0.0.1")];
        let instance = started(&data, &settings).await;
        let app = from(&instance, "127.0.0.1");
        assert_eq!(ask(&app, "/health", &[]).await.status(), 200);
        assert_ne!(ask(&app, "/ready", &[]).await.status(), 403);
        assert_eq!(ask(&app, API, &[]).await.status(), 403);
        instance.stop().await;
    }

    #[tokio::test]
    async fn a_demo_lets_visitors_in_over_plain_http_unless_https_only_is_on() {
        let data = data_folder();
        let demo = ("HATCHDOOR_DEMO_MODE", "true");
        for (https_only, expected) in [("false", 200), ("true", 403)] {
            let instance = started(&data, &[demo, (HTTPS_ONLY, https_only)]).await;
            let answer = ask(&from(&instance, OUTSIDE), "/api/v1/vaults", &[]).await;
            assert_eq!(answer.status(), expected, "{https_only}");
            instance.stop().await;
        }
    }

    #[tokio::test]
    async fn a_setting_that_cannot_be_read_refuses_the_start() {
        let data = data_folder();
        for (name, value) in [(TRUSTED_PROXY, "proxy.local"), (HTTPS_ONLY, "maybe")] {
            let refused = TestInstance::start(data.path(), &[(name, value)], &stopped_clock())
                .await
                .err()
                .expect("refused");
            assert!(refused.reason.contains(name), "{}", refused.reason);
            assert!(!refused.reason.contains(value), "{}", refused.reason);
        }

        let logs = CapturedLogs::default();
        let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
        let instance = started(&data, &[(HTTPS_ONLY, "true")]).await;
        drop(guard);
        let logged = logs.lines().join("\n");
        assert!(
            logged.contains("HATCHDOOR_TRUSTED_PROXY is empty"),
            "{logged}"
        );
        instance.stop().await;
    }

    /// What the web app is told about whoever holds `cookie`.
    async fn over_https(proxy: &Router, cookie: &str) -> String {
        let [address, scheme] = HTTPS_OUTSIDE;
        text(ask(proxy, API, &[address, scheme, ("cookie", cookie)]).await).await
    }

    fn cookies_set(answer: &Response) -> Vec<&str> {
        let set = answer.headers().get_all("set-cookie").iter();
        set.map(|cookie| cookie.to_str().expect("text")).collect()
    }

    fn held(cookies: &[&str]) -> String {
        let pairs = cookies.iter().map(|each| each.split(';').next());
        pairs
            .map(|pair| pair.expect("pair"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    #[tokio::test]
    async fn a_sign_in_over_https_has_a_cookie_of_its_own_for_https_only() {
        let data = data_folder();
        let instance = started(&data, &[(TRUSTED_PROXY, PROXY)]).await;
        instance.set_up(data.path()).await;
        let sign_in = |headers: &[(&'static str, &'static str)]| {
            let mut request = post_json(
                "/api/v1/sign-in",
                json!({
                    "sign_in_name": FIRST_ADMIN,
                    "password": FIRST_PASSWORD,
                    "authenticator_code": instance.next_code(),
                }),
            );
            for (name, value) in headers {
                request
                    .headers_mut()
                    .insert(*name, value.parse().expect("value"));
            }
            request
        };
        let (home, outside) = (from(&instance, HOME), from(&instance, PROXY));
        let plain = home.clone().oneshot(sign_in(&[])).await.expect("response");
        let plain = cookies_set(&plain);
        let secure = outside.clone().oneshot(sign_in(&HTTPS_OUTSIDE)).await;
        let secure = secure.expect("response");
        let secure = cookies_set(&secure);
        assert_eq!((plain.len(), secure.len()), (2, 2));
        for cookie in &plain {
            assert!(cookie.starts_with("hatchdoor_"), "{cookie}");
            assert!(!cookie.contains("Secure"), "{cookie}");
        }
        for cookie in &secure {
            // What a browser asks of a cookie with that name.
            assert!(cookie.starts_with("__Host-hatchdoor_"), "{cookie}");
            assert!(cookie.contains("; Path=/;") && cookie.contains("; Secure"));
            assert!(!cookie.contains("Domain"), "{cookie}");
        }

        let (plain, secure) = (held(&plain), held(&secure));
        assert!(over_https(&outside, &secure).await.contains("signed_in"));
        assert!(over_https(&outside, &plain).await.contains("signed_out"));
        let at_home = ask(&home, API, &[("cookie", &secure)]).await;
        assert!(text(at_home).await.contains("signed_out"));

        // Signing out there ends and clears both.
        let mut out = post_json("/api/v1/sign-out", json!({}));
        let both = format!("{plain}; {secure}");
        for (name, value) in HTTPS_OUTSIDE.into_iter().chain([("cookie", &*both)]) {
            let name: HeaderName = name.parse().expect("name");
            out.headers_mut()
                .insert(name, value.parse().expect("value"));
        }
        let out = outside.clone().oneshot(out).await.expect("response");
        assert_eq!(cookies_set(&out).len(), 2);
        assert!(
            cookies_set(&out)
                .iter()
                .all(|each| each.contains("Max-Age=0"))
        );
        assert!(over_https(&outside, &secure).await.contains("signed_out"));
        let at_home = ask(&home, API, &[("cookie", &plain)]).await;
        assert!(text(at_home).await.contains("signed_out"));
        instance.stop().await;
    }
}
