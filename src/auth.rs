//! The guards in front of the web routes: which credential a request carries,
//! and which site it came from. Who a sign-in belongs to is `people`'s answer.

use std::net::IpAddr;
use std::sync::Arc;

#[cfg(test)]
use std::cell::Cell;

use axum::Extension;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::api_types::ErrorResponse;
use crate::arrival::Arrival;
use crate::people::{Actor, Agent, NewSignIn, PeopleAccess, Refused, TRIP_LASTS, VaultAccess};

#[cfg(test)]
thread_local! {
    static COMPARISON_WORK: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
fn reset_comparison_work() {
    COMPARISON_WORK.with(|work| work.set(0));
}

#[cfg(test)]
fn comparison_work() -> usize {
    COMPARISON_WORK.with(Cell::get)
}

#[cfg(test)]
fn record_comparison_work() {
    COMPARISON_WORK.with(|work| work.set(work.get() + 1));
}

/// Compare two bearer credentials without short-circuiting. Configuration
/// permits arbitrary token strings, so first derive fixed-size BLAKE3
/// representations before doing the fixed-width comparison.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let a = blake3::hash(a);
    let b = blake3::hash(b);
    let mut diff = 0u8;
    for (x, y) in a.as_bytes().iter().zip(b.as_bytes()) {
        #[cfg(test)]
        record_comparison_work();
        diff |= x ^ y;
    }
    diff == 0
}

/// The credential an `Authorization` header carries under the Bearer scheme.
/// The scheme name is matched case-insensitively (RFC 7235 section 2.1) and
/// any run of spaces or tabs may separate it from the credential, so `bearer
/// <token>` and `BEARER  <token>` both present `<token>`. The credential itself
/// is returned as sent, for a constant-time comparison by the caller.
pub(crate) fn bearer_credential(value: &str) -> Option<&str> {
    let is_space = |ch: char| ch == ' ' || ch == '\t';
    let (scheme, rest) = value.trim_matches(is_space).split_once(is_space)?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let credential = rest.trim_start_matches(is_space);
    (!credential.is_empty()).then_some(credential)
}

/// The Bearer credential in a request's `Authorization` header, if any.
pub(crate) fn presented_bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(bearer_credential)
}

/// The start of the name of the cookie a sign-in lives in; the instance's own
/// mark follows.
const SIGN_IN_COOKIE: &str = "hatchdoor_sign_in";

/// The name of a cookie of this instance. One given over HTTPS has another
/// (ADR-58 decision 10): browsers take a cookie called `__Host-` only over
/// HTTPS and from the host itself, so nobody on the network and no other site
/// of the same domain can put their own in its place.
fn cookie_name(people: &PeopleAccess, kind: &str, https: bool) -> Option<String> {
    let secure = if https { "__Host-" } else { "" };
    Some(format!("{secure}{kind}_{}", people.cookie_mark()?))
}

/// The codes in a request's sign-in cookies. Usually one: a browser can hold
/// an older one of the same name beside it. Over HTTPS only the one given
/// over HTTPS counts: the other has crossed a network where anybody can read
/// it.
pub(crate) fn presented_sign_ins<'a>(
    people: &PeopleAccess,
    https: bool,
    headers: &'a HeaderMap,
) -> Vec<&'a str> {
    cookie_name(people, SIGN_IN_COOKIE, https)
        .map(|name| cookies_named(&name, headers))
        .unwrap_or_default()
}

/// Every sign-in a browser sends, also one that does not count here: someone
/// signing out means all of them.
pub(crate) fn all_presented_sign_ins(people: &PeopleAccess, headers: &HeaderMap) -> Vec<String> {
    [true, false]
        .into_iter()
        .flat_map(|https| presented_sign_ins(people, https, headers))
        .map(str::to_string)
        .collect()
}

/// Read as bytes: another app at the same host name can have set a cookie
/// that is no plain text, and it comes in the same header.
fn cookies_named<'a>(name: &str, headers: &'a HeaderMap) -> Vec<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b';'))
        .filter_map(|cookie| {
            let code = cookie
                .trim_ascii()
                .strip_prefix(name.as_bytes())?
                .strip_prefix(b"=")?;
            std::str::from_utf8(code).ok()
        })
        .collect()
}

/// The web app puts this header on what it asks by itself while nobody has
/// touched the page for a while.
const UNATTENDED_HEADER: &str = "x-hatchdoor-unattended";

/// Who a request's sign-in belongs to, if it carries one that stands.
///
/// A page left open goes on asking whenever a Vault changes, and opens its
/// event stream again by itself. Neither is a use, or a forgotten tab would
/// keep a sign-in going that ends after a day without one.
pub(crate) fn actor_of(
    people: &PeopleAccess,
    arrival: &Arrival,
    headers: &HeaderMap,
) -> Option<Actor> {
    let event_stream = headers
        .get(header::ACCEPT)
        .is_some_and(|accept| accept.as_bytes() == b"text/event-stream");
    let in_use = !event_stream && !headers.contains_key(UNATTENDED_HEADER);
    people.actor(&presented_sign_ins(people, arrival.https, headers), in_use)
}

/// The web app names the person its page is for with this header, by id.
const PERSON_HEADER: &str = "x-hatchdoor-person";

/// [`actor_of`], for a route that reads or changes anything. A page left open
/// while somebody else signed in to the browser is refused, or what the first
/// person typed there would be saved as the other's (#1062).
fn expected_actor(people: &PeopleAccess, request: &Request) -> Option<Actor> {
    let headers = request.headers();
    let arrival = Arrival::read(request.extensions(), headers);
    let actor = actor_of(people, &arrival, headers)?;
    headers
        .get(PERSON_HEADER)
        .is_none_or(|id| id.as_bytes() == actor.person().id.as_bytes())
        .then_some(actor)
}

/// The `Set-Cookie` that signs a browser in. The page's scripts cannot read
/// it, and another site's page cannot send it along with a change. A sign-in
/// that is not kept goes when the browser closes.
pub(crate) fn sign_in_cookie(
    people: &PeopleAccess,
    https: bool,
    code: &str,
    keep: bool,
) -> Option<HeaderValue> {
    let lasts = if keep {
        format!("; Max-Age={}", people.longest_sign_in().as_secs())
    } else {
        String::new()
    };
    let name = cookie_name(people, SIGN_IN_COOKIE, https)?;
    set_cookie(&name, https, code, &lasts)
}

fn set_cookie(name: &str, https: bool, value: &str, lasts: &str) -> Option<HeaderValue> {
    let secure = if https { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax{secure}{lasts}"
    ))
    .ok()
}

/// The `Set-Cookie`s that take the sign-in out of a browser. Over HTTPS that
/// is the plain one too. Over plain HTTP no browser lets go of the other.
pub(crate) fn signed_out_cookies(people: &PeopleAccess, https: bool) -> Vec<HeaderValue> {
    let kinds: &[bool] = if https { &[true, false] } else { &[false] };
    kinds
        .iter()
        .filter_map(|https| {
            let name = cookie_name(people, SIGN_IN_COOKIE, *https)?;
            set_cookie(&name, *https, "", "; Max-Age=0")
        })
        .collect()
}

/// The start of the name of the cookie a browser is known by after a sign-in
/// ends. It opens nothing.
const DEVICE_COOKIE: &str = "hatchdoor_device";
/// The longest a browser keeps a cookie. Each sign-in starts it again.
const DEVICE_COOKIE_LASTS: u64 = 400 * 24 * 60 * 60;

/// The marks a browser is known by. One it got at home over plain HTTP still
/// tells who it is over HTTPS.
pub(crate) fn presented_device_marks(people: &PeopleAccess, headers: &HeaderMap) -> Vec<String> {
    [true, false]
        .into_iter()
        .filter_map(|https| cookie_name(people, DEVICE_COOKIE, https))
        .flat_map(|name| cookies_named(&name, headers))
        .map(str::to_string)
        .collect()
}

/// The `Set-Cookie` that marks the browser someone signed in from, so that
/// they hear of one they never used before.
pub(crate) fn device_cookie(
    people: &PeopleAccess,
    https: bool,
    sign_in: &NewSignIn,
) -> Option<HeaderValue> {
    set_cookie(
        &cookie_name(people, DEVICE_COOKIE, https)?,
        https,
        &sign_in.device_mark,
        &format!("; Max-Age={DEVICE_COOKIE_LASTS}"),
    )
}

/// The start of the name of the cookie a browser carries to the outside sign-in
/// service and back, and until a code that is still missing.
const TRIP_COOKIE: &str = "hatchdoor_trip";

/// The cookie of one browser's trip to the outside sign-in service.
pub(crate) struct TripCookie {
    name: String,
    https: bool,
}

impl TripCookie {
    /// Read before the trip ends: a setup that ends with it gives the instance
    /// its mark, and with that every cookie another name.
    pub(crate) fn of(people: &PeopleAccess, https: bool) -> Self {
        let name = cookie_name(people, TRIP_COOKIE, https);
        let secure = if https { "__Host-" } else { "" };
        Self {
            // Nobody is on file while the first admin is on their way.
            name: name.unwrap_or_else(|| format!("{secure}{TRIP_COOKIE}")),
            https,
        }
    }

    /// What the browser kept of it.
    pub(crate) fn presented(&self, headers: &HeaderMap) -> Option<String> {
        let found = cookies_named(&self.name, headers);
        found.first().map(|it| it.to_string())
    }

    /// The `Set-Cookie` with `value`, or the one that takes it away. The browser
    /// comes back from another site, so the cookie has to be one that comes
    /// along then.
    pub(crate) fn set(&self, value: Option<&str>) -> Option<HeaderValue> {
        let lasts = value.map_or(0, |_| TRIP_LASTS.as_secs());
        let lasts = format!("; Max-Age={lasts}");
        set_cookie(&self.name, self.https, value.unwrap_or_default(), &lasts)
    }
}

/// Leave the [`Actor`] and the Vaults they reach among the request's
/// extensions, where the handler finds them.
fn admit(people: &PeopleAccess, actor: Actor, request: &mut Request) {
    let caller = crate::handlers::people::caller_of(request.extensions(), request.headers());
    let access = people.vaults_of(&actor, &caller);
    request.extensions_mut().insert(actor);
    request.extensions_mut().insert(access);
}

/// Middleware for a demo's routes, which ask nobody to sign in: its handlers
/// get what a visitor reaches, and whom they look around as where there is
/// one.
pub(crate) async fn admit_a_visitor(
    State(people): State<PeopleAccess>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some(visitor) = people.visitor() {
        request.extensions_mut().insert(visitor);
    }
    let access = people.vaults_of_a_visitor();
    request.extensions_mut().insert(access);
    next.run(request).await
}

/// Middleware letting only an admin through, behind [`require_sign_in`]: for
/// the instance settings and the folders of the server, which no Vault core
/// holds (ADR-58 decision 3).
pub(crate) async fn require_admin(
    Extension(access): Extension<VaultAccess>,
    request: Request,
    next: Next,
) -> Response {
    match access.runs_the_instance() {
        Ok(()) => next.run(request).await,
        Err(refused) => crate::handlers::people::refusal(refused),
    }
}

/// Middleware letting only someone who is signed in through. The handler
/// finds the [`Actor`] and their [`VaultAccess`] among the request's
/// extensions.
pub(crate) async fn require_sign_in(
    State(people): State<PeopleAccess>,
    mut request: Request,
    next: Next,
) -> Response {
    match expected_actor(&people, &request) {
        Some(actor) => {
            admit(&people, actor, &mut request);
            next.run(request).await
        }
        None => unauthorized(),
    }
}

/// Rewrite every credential in a query string to `REDACTED`: a transfer
/// link's `signature` (ADR-27), the `access_token` of an address kept from
/// 2.x, and what the outside sign-in service sends a browser back with. The
/// request trace span logs the full URI (at debug level), so none of them may
/// reach the span. Other query parameters are preserved.
pub fn redact_query_token(query: &str) -> String {
    query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((
                key @ ("access_token" | "code" | "state" | crate::transfer_link::SIGNATURE_PARAM),
                _,
            )) => {
                format!("{key}=REDACTED")
            }
            _ => pair.to_string(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// What the attachment upload route accepts: a sign-in, or an agent key while
/// a live snapshot says that agents can connect.
#[derive(Clone)]
pub(crate) struct SignInOrAgentKey {
    pub(crate) people: PeopleAccess,
    pub(crate) runtime_config: crate::runtime_config::RuntimeConfig,
}

/// The agent whose key a request carries, with the settings that admit it, or
/// the refusal. While MCP is off no key works, on any route, and none is
/// looked at.
async fn agent_of(
    people: &PeopleAccess,
    runtime_config: &crate::runtime_config::RuntimeConfig,
    headers: &HeaderMap,
    address: Option<IpAddr>,
) -> Result<(Agent, crate::mcp::McpConfig), Box<Response>> {
    // A malformed runtime configuration must never turn a security gate into
    // an open route.
    let mcp = crate::mcp::McpConfig::from_snapshot(&runtime_config.snapshot())
        .ok()
        .filter(|mcp| mcp.enabled);
    let (Some(mcp), Some(secret)) = (mcp, presented_bearer(headers)) else {
        return Err(Box::new(unauthorized()));
    };
    match people.agent_behind(secret, address).await {
        Ok(agent) => Ok((agent, mcp)),
        Err(told @ (Refused::TooManyTries(_) | Refused::TokenFrom2xEnded(_))) => {
            Err(Box::new(crate::handlers::people::refusal(told)))
        }
        Err(_) => Err(Box::new(unauthorized())),
    }
}

/// Middleware for the upload route: a sign-in or an agent key.
///
/// The key counts only while MCP and MCP writes are both enabled, so turning
/// either off revokes its uploads at once. A sign-in does not depend on
/// either. Whether the key may change this Vault is the core's answer.
pub(crate) async fn require_sign_in_or_agent_key(
    State(accepted): State<SignInOrAgentKey>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some(actor) = expected_actor(&accepted.people, &request) {
        admit(&accepted.people, actor, &mut request);
        return next.run(request).await;
    }
    let headers = request.headers();
    let address = Arrival::read(request.extensions(), headers).address;
    match agent_of(&accepted.people, &accepted.runtime_config, headers, address).await {
        Ok((agent, mcp)) if mcp.write_enabled => {
            let access = accepted.people.vaults_of_agent(&agent, true);
            request.extensions_mut().insert(access);
            next.run(request).await
        }
        Ok(_) => forbidden(),
        Err(refusal) => *refusal,
    }
}

/// State for the asset-read gate: the people and their agent keys, the live
/// snapshot that says whether agents can connect, and the `/mcp` transport's own
/// rate limiter, shared so an MCP-authenticated asset read spends the same
/// budget a tool call does.
#[derive(Clone)]
pub(crate) struct AssetReaders {
    pub(crate) people: PeopleAccess,
    pub(crate) runtime_config: crate::runtime_config::RuntimeConfig,
    pub(crate) limiter: Arc<crate::mcp::limits::RateLimiter>,
}

/// Marks a request admitted on an agent key rather than a sign-in, and
/// carries the byte ceiling that credential is allowed to read through this
/// route. Absent on a signed-in request, which keeps the route's own larger
/// bound.
#[derive(Clone, Copy)]
pub struct McpAssetRead {
    pub(crate) max_bytes: u64,
}

/// Middleware for the asset *read* route, which `get_attachment`'s default
/// `download_url` points at (#176): a sign-in or an agent key.
///
/// Two differences from [`require_sign_in_or_agent_key`], both following
/// from this being a read rather than a write:
///
/// - An agent key is accepted whenever MCP is enabled, without
///   requiring write mode. Disabling MCP is still an immediate revocation,
///   checked per request.
/// - Admission on an agent key is *not* equivalent to a sign-in, and the two
///   guards below are what make the difference safe. An MCP
///   client reading attachment bytes over `/mcp` is bounded by
///   `HATCHDOOR_MCP_MAX_BASE64_BYTES` (and, inline, by what one reply can carry,
///   #632) and by the #171 tool quota and concurrency
///   caps; this route's own bound is far larger (64 MiB) and it sits outside the
///   `/mcp` transport entirely. Left alone, the `download_url` would hand that
///   credential a way around both limits. So an MCP-admitted request spends the
///   same quota and concurrency budget a tool call spends, and carries
///   [`McpAssetRead`] so the handler applies the same byte ceiling.
pub(crate) async fn require_sign_in_or_reading_key(
    State(readers): State<AssetReaders>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some(actor) = expected_actor(&readers.people, &request) {
        admit(&readers.people, actor, &mut request);
        return next.run(request).await;
    }

    let headers = request.headers();
    let address = Arrival::read(request.extensions(), headers).address;
    let (agent, mcp) =
        match agent_of(&readers.people, &readers.runtime_config, headers, address).await {
            Ok(admitted) => admitted,
            Err(refusal) => return *refusal,
        };

    let access = readers.people.vaults_of_agent(&agent, mcp.write_enabled);
    request.extensions_mut().insert(access);
    request.extensions_mut().insert(McpAssetRead {
        max_bytes: mcp.max_base64_bytes,
    });

    if !mcp.rate_limits_enabled {
        return next.run(request).await;
    }

    let guard = match readers.limiter.admit_tool_call(agent.key_id()).await {
        Ok(guard) => guard,
        Err(retry_in) => return too_many_requests(retry_in),
    };
    let response = next.run(request).await;
    drop(guard);
    response
}

/// Middleware refusing a change another website asks for (ADR-58 decision 10):
/// a browser sends the sign-in cookie along by itself, so the page that asked
/// is all that tells the reader's own click from a trap.
///
/// Anything but `GET`, `HEAD` and `OPTIONS` counts as a change.
/// `Sec-Fetch-Site` decides when the browser sends it: only `same-origin` and
/// `none` (an address typed in) pass. A browser leaves it out on a plain HTTP
/// address other than this machine's, and there `Origin` decides: it has to
/// be the address the request was sent to, or `HATCHDOOR_PUBLIC_URL`'s, for a
/// proxy that rewrites `Host`. A request with neither is no browser page's,
/// such as `curl`'s, and passes: it still needs a credential.
///
/// `/mcp` keeps its own Origin check (ADR-09) and is not behind this one.
pub(crate) async fn refuse_changes_from_other_sites(
    State(runtime_config): State<crate::runtime_config::RuntimeConfig>,
    request: Request,
    next: Next,
) -> Response {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }
    let headers = request.headers();
    let from_here = if let Some(site) = headers.get("sec-fetch-site") {
        matches!(site.as_bytes(), b"same-origin" | b"none")
    } else if let Some(origin) = headers.get(header::ORIGIN) {
        origin.to_str().is_ok_and(|origin| {
            let public_url = crate::mcp::McpConfig::from_snapshot(&runtime_config.snapshot())
                .ok()
                .and_then(|config| config.public_url);
            origin_is_own(origin, request_host(&request), public_url.as_deref())
        })
    } else {
        true
    };
    if from_here {
        next.run(request).await
    } else {
        forbidden_request("Hatchdoor refuses changes sent from another website.")
    }
}

/// The `Host` a request was addressed to: the header, or the URI's authority
/// for an HTTP/2 request that carries it there instead.
fn request_host(request: &Request) -> Option<&str> {
    match request.headers().get(header::HOST) {
        Some(host) => host.to_str().ok(),
        None => request
            .uri()
            .authority()
            .map(|authority| authority.as_str()),
    }
    .map(str::trim)
}

/// The authority (`host[:port]`) of an absolute `http`/`https` address,
/// without the port its scheme stands for, and that port.
fn url_authority(url: &str) -> Option<(&str, &'static str)> {
    let (scheme, rest) = url.split_once("://")?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.strip_suffix(default_port).unwrap_or(authority);
    (!authority.is_empty()).then_some((authority, default_port))
}

fn origin_is_own(origin: &str, host: Option<&str>, public_url: Option<&str>) -> bool {
    let Some((origin, default_port)) = url_authority(origin.trim()) else {
        return false;
    };
    // `Host` has no scheme, so the page's own says which port may be left out.
    let host = host.map(|host| host.strip_suffix(default_port).unwrap_or(host));
    let public_url = public_url.and_then(url_authority).map(|(own, _)| own);
    [host, public_url]
        .into_iter()
        .flatten()
        .any(|own| own.eq_ignore_ascii_case(origin))
}

fn forbidden_request(message: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        axum::Json(ErrorResponse {
            error: message.to_string(),
        }),
    )
        .into_response()
}

/// `429` with `Retry-After`, for a request refused by the MCP tool budget
/// outside `/mcp` (this route, and transfer-link downloads).
pub(crate) fn too_many_requests(retry_in: std::time::Duration) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(
            header::RETRY_AFTER,
            crate::mcp::limits::retry_after_seconds(retry_in).to_string(),
        )],
    )
        .into_response()
}

/// Marks a `401` as Hatchdoor's own refusal for want of a sign-in. A sign-in
/// proxy in front of Hatchdoor answers `401` too; the web app opens its own
/// sign-in page only for a marked one and sends the browser to the proxy's
/// otherwise (#812). The private manual pages and MCP's token gate carry it as well.
pub(crate) const AUTH_REQUIRED_HEADER: (header::HeaderName, &str) = (
    header::HeaderName::from_static("x-hatchdoor-auth"),
    "required",
);

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer"), AUTH_REQUIRED_HEADER],
        axum::Json(ErrorResponse {
            error: "Unauthorized".to_string(),
        }),
    )
        .into_response()
}

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        axum::Json(ErrorResponse {
            error: "MCP writes are disabled".to_string(),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches_only_identical_bytes() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secrf t"));
        assert!(!constant_time_eq(b"secret", b"secre"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn bearer_comparison_uses_fixed_work_for_equal_and_unequal_lengths() {
        let expected = b"an arbitrary configured bearer token";
        let attempts: [(&[u8], bool); 3] = [
            (expected, true),
            (b"an arbitrary configured bearer tokem", false),
            (b"wrong", false),
        ];

        let mut observed_work = Vec::new();
        for (presented, accepted) in attempts {
            reset_comparison_work();
            assert_eq!(constant_time_eq(presented, expected), accepted);
            observed_work.push(comparison_work());
        }

        assert_eq!(observed_work, vec![32, 32, 32]);
    }

    #[test]
    fn bearer_scheme_is_case_insensitive_and_whitespace_tolerant() {
        for (value, credential) in [
            ("Bearer abc", Some("abc")),
            ("bearer abc", Some("abc")),
            ("BEARER abc", Some("abc")),
            ("Bearer   abc", Some("abc")),
            ("Bearer \t abc ", Some("abc")),
            ("Bearer", None),
            ("Bearer   ", None),
            ("Bearerabc", None),
            ("Basic abc", None),
            ("Bear abc", None),
        ] {
            assert_eq!(bearer_credential(value), credential, "{value:?}");
        }
    }

    #[test]
    fn the_sign_in_is_found_among_other_cookies() {
        let headers = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                let value = HeaderValue::from_bytes(value.as_bytes()).expect("cookie");
                headers.append(header::COOKIE, value);
            }
            headers
        };
        for (cookies, codes) in [
            (&["mine=abc"][..], &["abc"][..]),
            (&["a=1; mine=abc; b=2"], &["abc"]),
            (&["a=1", "mine=abc"], &["abc"]),
            (&["mine=old; mine=abc"], &["old", "abc"]),
            // Another app's cookie that is no plain text.
            (&["a=\u{e9}; mine=abc"], &["abc"]),
            (&["not_mine=abc; mine_too=abc"], &[]),
            (&["mine"], &[]),
            (&[], &[]),
        ] {
            assert_eq!(
                cookies_named("mine", &headers(cookies)),
                codes,
                "{cookies:?}"
            );
        }
    }

    #[test]
    fn an_origin_is_ours_when_it_is_the_address_asked_or_the_public_one() {
        let public = Some("https://notes.example.com/hatchdoor");
        for (origin, host, own) in [
            ("http://192.168.1.5:42824", "192.168.1.5:42824", true),
            ("http://Server.lan", "server.lan", true),
            ("http://server.lan", "server.lan:42824", false),
            // A proxy may spell out the port that goes without saying.
            ("http://server.lan", "server.lan:80", true),
            ("https://server.lan", "server.lan:443", true),
            ("https://server.lan", "server.lan:80", false),
            ("https://notes.example.com", "hatchdoor:42824", true),
            ("https://evil.example", "192.168.1.5:42824", false),
            // Another program on the same machine is another site.
            ("http://localhost:3000", "localhost:42824", false),
            ("null", "192.168.1.5:42824", false),
            ("", "192.168.1.5:42824", false),
        ] {
            assert_eq!(
                origin_is_own(origin, Some(host), public),
                own,
                "{origin} on {host}"
            );
        }
        assert!(origin_is_own(
            "https://notes.example.com",
            None,
            Some("https://notes.example.com:443")
        ));
        assert!(!origin_is_own("http://server.lan", None, None));
    }

    #[test]
    fn redact_query_token_hides_only_the_access_token() {
        assert_eq!(
            redact_query_token("foo=1&access_token=super-secret&bar=2"),
            "foo=1&access_token=REDACTED&bar=2"
        );
        assert_eq!(redact_query_token("foo=1"), "foo=1");
        assert_eq!(
            redact_query_token("access_token=x"),
            "access_token=REDACTED"
        );
    }

    #[test]
    fn redact_query_token_hides_a_transfer_link_signature() {
        assert_eq!(
            redact_query_token("expires=1&replace=false&nonce=n&signature=s3cr3t"),
            "expires=1&replace=false&nonce=n&signature=REDACTED"
        );
    }

    #[test]
    fn redact_query_token_hides_what_the_sign_in_service_sends_along() {
        assert_eq!(
            redact_query_token("code=one-time&state=s3cr3t&iss=https%3A%2F%2Fid.example.org"),
            "code=REDACTED&state=REDACTED&iss=https%3A%2F%2Fid.example.org"
        );
    }
}
