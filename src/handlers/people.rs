//! Setting the instance up, signing in and signing out, over HTTP.
//!
//! These routes are open: they are how someone comes to have a sign-in. What
//! they are given goes to `people`, which decides. A demo refuses all of them
//! but the read of who is here, which says whom a visitor looks around as.

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::app_state::AppState;
use crate::arrival::Arrival;
use crate::auth::{
    AUTH_REQUIRED_HEADER, actor_of, all_presented_sign_ins, device_cookie, presented_device_marks,
    sign_in_cookie, signed_out_cookies,
};
use crate::mcp::limits::retry_after_seconds;
use crate::people::{
    Actor, Caller, Credentials, Denied, NewAuthenticator, NewSignIn, PeopleAccess, Refused,
    Standing,
};
use crate::vault_management::finish_setup;

/// The largest body these routes read, far above a name and a password.
pub const BODY_LIMIT: usize = 16 * 1024;

/// What the web app shows someone: the sign-in page, one of the setup pages,
/// or the app.
#[derive(Serialize)]
struct SessionResponse {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    person: Option<PersonResponse>,
    /// How long "Keep me signed in" lasts at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in_days: Option<u64>,
    /// The name of the outside service people can sign in with here.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in_service: Option<String>,
    /// To go there without a sign-in page in between.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    sign_in_direct: bool,
    /// Nobody has set the instance up since its update from 2.x, and the web
    /// token it had opens the setup page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    old_web_token: bool,
    /// Until when the agents of 2.x keep working with the token they share. Only
    /// for whoever sets the instance up.
    #[serde(skip_serializing_if = "Option::is_none")]
    agents_of_2x_until: Option<String>,
}

#[derive(Serialize)]
pub(super) struct PersonResponse {
    /// Outlives a rename. The web app keeps unsaved text under it.
    id: String,
    sign_in_name: String,
    admin: bool,
}

#[derive(Serialize)]
struct RefusedResponse {
    code: &'static str,
    error: String,
    /// Which of the fields sent is at fault.
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<&'static str>,
    /// For someone who has to add Hatchdoor to their authenticator app.
    #[serde(skip_serializing_if = "Option::is_none")]
    authenticator: Option<AuthenticatorResponse>,
}

/// One key in three forms: to type, to open and to scan.
#[derive(Serialize)]
pub(super) struct AuthenticatorResponse {
    key: String,
    address: String,
    /// One string per row, `1` for a dark square.
    scan: Vec<String>,
}

impl From<NewAuthenticator> for AuthenticatorResponse {
    fn from(offered: NewAuthenticator) -> Self {
        Self {
            key: offered.key.text(),
            address: offered.address,
            scan: offered.scan,
        }
    }
}

/// `GET /api/v1/session`
pub async fn session_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    headers: HeaderMap,
) -> Response {
    let session = match actor_of(&state.people, &arrival, &headers) {
        Some(actor) => session_of(&actor),
        None if let Some(visitor) = state.people.visitor() => SessionResponse {
            state: "visiting",
            ..session_of(&visitor)
        },
        None => {
            let (service, direct) = state.people.offered_service().unzip();
            let standing = state.people.standing();
            SessionResponse {
                agents_of_2x_until: matches!(standing, Standing::NotSetUp)
                    .then(|| state.people.token_from_2x_ends())
                    .flatten(),
                state: match standing {
                    Standing::NotSetUp => "not_set_up",
                    Standing::SetUp => "signed_out",
                    Standing::Damaged => "damaged",
                },
                person: None,
                sign_in_days: None,
                sign_in_service: service,
                sign_in_direct: direct.unwrap_or_default(),
                old_web_token: state.people.takes_the_old_web_token(),
            }
        }
    };
    let session = SessionResponse {
        sign_in_days: Some(state.people.longest_sign_in().as_secs() / (24 * 60 * 60)),
        ..session
    };
    no_store(Json(session).into_response())
}

fn session_of(actor: &Actor) -> SessionResponse {
    SessionResponse {
        state: "signed_in",
        person: Some(signed_in(actor)),
        sign_in_days: None,
        sign_in_service: None,
        sign_in_direct: false,
        old_web_token: false,
        agents_of_2x_until: None,
    }
}

pub(super) fn signed_in(actor: &Actor) -> PersonResponse {
    PersonResponse {
        id: actor.person().id.clone(),
        sign_in_name: actor.person().sign_in_name.clone(),
        admin: actor.person().admin,
    }
}

#[derive(Deserialize)]
pub struct SetupCheckRequest {
    code: String,
}

/// `POST /api/v1/setup/check`: whether a setup link still works, asked in the
/// body so that the code stays out of every address and log.
pub async fn check_setup_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    request: Result<Json<SetupCheckRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    match state
        .people
        .check_setup_code(request.code, arrival.address)
        .await
    {
        Ok(()) => no_store(StatusCode::NO_CONTENT.into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct OldTokenRequest {
    token: String,
}

/// The code that goes with `/setup#` in an address, and in `POST /api/v1/setup`.
#[derive(Serialize)]
struct SetupCodeResponse {
    code: String,
}

/// `POST /api/v1/setup/old-token`: after an update from 2.x, trade the web
/// token the instance had for the code of a setup link. A browser that still
/// holds the token does this by itself, and a script does the same (ADR-14).
pub async fn old_token_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    request: Result<Json<OldTokenRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let traded = state
        .people
        .setup_code_for_the_old_token(request.token, arrival.address)
        .await;
    match traded {
        Ok(code) => no_store(Json(SetupCodeResponse { code }).into_response()),
        Err(refused) => refusal(refused),
    }
}

/// What setting up and signing in have in common.
#[derive(Deserialize)]
pub struct CredentialsRequest {
    sign_in_name: String,
    password: String,
    authenticator_code: Option<String>,
    authenticator_key: Option<String>,
    #[serde(default)]
    keep_signed_in: bool,
}

impl From<CredentialsRequest> for Credentials {
    fn from(request: CredentialsRequest) -> Self {
        Self {
            sign_in_name: request.sign_in_name,
            password: request.password,
            authenticator_code: request.authenticator_code,
            authenticator_key: request.authenticator_key,
            keep: request.keep_signed_in,
        }
    }
}

#[derive(Deserialize)]
pub struct SetupRequest {
    /// Of the setup link, not of the authenticator app.
    code: String,
    #[serde(flatten)]
    chosen: CredentialsRequest,
}

/// `POST /api/v1/setup`: make the first admin with the code a setup link
/// carries, and sign them in. A script sends the same (ADR-14).
pub async fn finish_setup_handler(
    State(state): State<AppState>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<SetupRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let https = caller.https;
    let made = finish_setup(&state, request.code, request.chosen.into(), caller).await;
    answer(&state.people, https, made)
}

/// `POST /api/v1/sign-in`. Without a code, a right password gets the answer
/// that says one is needed, and that is how the page knows what to ask next.
pub async fn sign_in_handler(
    State(state): State<AppState>,
    RequestCaller(mut caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<CredentialsRequest>, JsonRejection>,
) -> Response {
    caller.device_marks = presented_device_marks(&state.people, &headers);
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let https = caller.https;
    let made = state.people.sign_in(request.into(), caller).await;
    answer(&state.people, https, made)
}

/// `POST /api/v1/sign-out`: end this sign-in, here and on file. Someone who
/// is not signed in gets the same answer.
pub async fn sign_out_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    headers: HeaderMap,
) -> Response {
    let codes = all_presented_sign_ins(&state.people, &headers);
    state.people.sign_out(codes).await;
    signed_out_cookies(&state.people, arrival.https)
        .into_iter()
        .fold(StatusCode::NO_CONTENT.into_response(), |answer, cookie| {
            with_cookie(answer, Some(cookie))
        })
}

/// `https` is whether the sign-in came over it.
pub(super) fn answer(
    people: &PeopleAccess,
    https: bool,
    made: Result<NewSignIn, Refused>,
) -> Response {
    match made {
        Ok(sign_in) => {
            let response = Json(session_of(&sign_in.actor)).into_response();
            with_sign_in(people, https, &sign_in, response)
        }
        Err(refused) => refusal(refused),
    }
}

/// `response` with the cookies that sign the browser in.
pub(super) fn with_sign_in(
    people: &PeopleAccess,
    https: bool,
    sign_in: &NewSignIn,
    response: Response,
) -> Response {
    let cookie = sign_in_cookie(people, https, &sign_in.code, sign_in.keep);
    let response = with_cookie(response, cookie);
    with_cookie(response, device_cookie(people, https, sign_in))
}

pub(super) fn with_cookie(mut response: Response, cookie: Option<header::HeaderValue>) -> Response {
    if let Some(cookie) = cookie {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    no_store(response)
}

/// A body that is not the JSON the route reads.
pub(super) fn unreadable(rejection: &JsonRejection) -> Response {
    let body = RefusedResponse {
        code: "invalid_request",
        error: rejection.body_text(),
        field: None,
        authenticator: None,
    };
    no_store((rejection.status(), Json(body)).into_response())
}

pub(crate) fn refusal(refused: Refused) -> Response {
    let told = refused.told();
    let status = status_of(&refused);
    let wait = match &refused {
        Refused::TooManyTries(wait) => Some(retry_after_seconds(*wait)),
        _ => None,
    };
    let body = Json(RefusedResponse {
        code: told.code,
        error: told.message,
        field: told.field,
        authenticator: match refused {
            Refused::AuthenticatorNeeded(offered) => Some((*offered).into()),
            _ => None,
        },
    });
    let mut response = if status == StatusCode::UNAUTHORIZED {
        // Marked as Hatchdoor's own, so the page can tell it from a sign-in
        // proxy's refusal.
        (status, [AUTH_REQUIRED_HEADER], body).into_response()
    } else {
        (status, body).into_response()
    };
    if let Some(wait) = wait {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, wait.into());
    }
    no_store(response)
}

fn status_of(refused: &Refused) -> StatusCode {
    match refused {
        Refused::WrongNameOrPassword
        | Refused::CodeNeeded
        | Refused::WrongCode(_)
        | Refused::SignInEnded
        | Refused::WrongOldToken
        | Refused::TokenFrom2xEnded(_)
        | Refused::AuthenticatorNeeded(_) => StatusCode::UNAUTHORIZED,
        Refused::NoSuchSignIn
        | Refused::NoSuchKey
        | Refused::NoSuchPerson
        | Refused::NoVaultAccess(Denied::Unreachable)
        | Refused::NoSuchGroup
        | Refused::NoTie
        | Refused::NoPassword
        | Refused::NoSuchGrant => StatusCode::NOT_FOUND,
        Refused::ProofNeeded
        | Refused::PasswordProofNeeded
        | Refused::ServiceProofNeeded(_)
        | Refused::NoProofPossible
        | Refused::AnotherAccount(_)
        | Refused::NotFresh(_)
        | Refused::WeakProof(_)
        | Refused::WrongProof(_)
        | Refused::WrongPasswordProof
        | Refused::CodeStays
        | Refused::WrongCurrentPassword
        | Refused::PhoneProofNeeded
        | Refused::NotAnAdmin
        | Refused::NotYourself
        | Refused::NoVaultAccess(_)
        | Refused::ServiceRefusesAddress(_)
        | Refused::ServiceRefused(_)
        | Refused::KeyTooLow { .. }
        | Refused::TokenFrom2xIsLimited
        | Refused::NotForAKey
        | Refused::Demo => StatusCode::FORBIDDEN,
        Refused::NotSetUp
        | Refused::LastWayIn
        | Refused::ServiceIsOnlyWayIn(_)
        | Refused::ServiceChangedMeanwhile
        | Refused::KeyEnded
        | Refused::Renamed(_)
        | Refused::LastAdmin
        | Refused::NotJoined
        | Refused::AlreadyJoined
        | Refused::NameTaken(_)
        | Refused::NameUsedBefore(_)
        | Refused::OwnsTheVault
        | Refused::NoService
        | Refused::ServiceSetOnServer
        | Refused::HasAService(_)
        | Refused::AccountTaken(_)
        | Refused::AccountTakenOnALink(_)
        | Refused::TiedAlready(_)
        | Refused::HasAPassword
        | Refused::GroupNameTaken(_)
        | Refused::DemoPersonSetOnServer => StatusCode::CONFLICT,
        Refused::DeadSetupLink
        | Refused::DeadOldToken
        | Refused::DeadInvite
        | Refused::DeadReset
        | Refused::DeadTrip => StatusCode::GONE,
        Refused::Unusable { .. }
        | Refused::WrongNewCode(_)
        | Refused::NothingThere(_)
        | Refused::NoServiceThere(_)
        | Refused::ServiceIsElsewhere(_) => StatusCode::UNPROCESSABLE_ENTITY,
        Refused::TooManyTries(_) => StatusCode::TOO_MANY_REQUESTS,
        // Not 502: some proxies put a page of their own in the place of one.
        Refused::Damaged | Refused::ServiceDown(_) | Refused::ServiceNotTrusted(_) => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        Refused::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(super) fn done(outcome: Result<(), Refused>) -> Response {
    match outcome {
        Ok(()) => no_store(StatusCode::NO_CONTENT.into_response()),
        Err(refused) => refusal(refused),
    }
}

pub(super) fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

/// Where a request comes from, as the door worked it out.
pub struct RequestCaller(pub(super) Caller);

pub(crate) fn caller_of(extensions: &axum::http::Extensions, headers: &HeaderMap) -> Caller {
    let arrival = Arrival::read(extensions, headers);
    Caller {
        address: arrival.address,
        https: arrival.https,
        through_proxy: arrival.through_proxy,
        user_agent: headers
            .get(header::USER_AGENT)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned()),
        device_marks: Vec::new(),
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for RequestCaller {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(caller_of(&parts.extensions, &parts.headers)))
    }
}
