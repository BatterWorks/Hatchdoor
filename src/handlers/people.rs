//! Setting the instance up, signing in and signing out, over HTTP.
//!
//! These routes are open: they are how someone comes to have a sign-in. What
//! they are given goes to `people`, which decides. A demo has none of them
//! (`src/server.rs`).

use std::net::SocketAddr;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::app_state::AppState;
use crate::auth::{
    AUTH_REQUIRED_HEADER, actor_of, presented_sign_ins, sign_in_cookie, signed_out_cookie,
};
use crate::people::{Actor, Caller, Credentials, NewSignIn, PeopleAccess, Refused, Standing};

/// The largest body these routes read, far above a name and a password.
pub const BODY_LIMIT: usize = 16 * 1024;

/// What the web app shows someone: the sign-in page, one of the setup pages,
/// or the app.
#[derive(Serialize)]
struct SessionResponse {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    person: Option<PersonResponse>,
}

#[derive(Serialize)]
struct PersonResponse {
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
struct AuthenticatorResponse {
    key: String,
    address: String,
    /// One string per row, `1` for a dark square.
    scan: Vec<String>,
}

/// `GET /api/v1/session`
pub async fn session_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let session = match actor_of(&state.people, &headers) {
        Some(actor) => signed_in(&actor),
        None => SessionResponse {
            state: match state.people.standing() {
                Standing::NotSetUp => "not_set_up",
                Standing::SetUp => "signed_out",
                Standing::Damaged => "damaged",
            },
            person: None,
        },
    };
    no_store(Json(session).into_response())
}

fn signed_in(actor: &Actor) -> SessionResponse {
    SessionResponse {
        state: "signed_in",
        person: Some(PersonResponse {
            sign_in_name: actor.person().sign_in_name.clone(),
            admin: actor.person().admin,
        }),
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
    request: Result<Json<SetupCheckRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    match state.people.check_setup_code(request.code).await {
        Ok(()) => no_store(StatusCode::NO_CONTENT.into_response()),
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
    let made = state
        .people
        .finish_setup(request.code, request.chosen.into(), caller)
        .await;
    answer(&state.people, made)
}

/// `POST /api/v1/sign-in`. Without a code, a right password gets the answer
/// that says one is needed, and that is how the page knows what to ask next.
pub async fn sign_in_handler(
    State(state): State<AppState>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<CredentialsRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let made = state.people.sign_in(request.into(), caller).await;
    answer(&state.people, made)
}

/// `POST /api/v1/sign-out`: end this sign-in, here and on file. Someone who
/// is not signed in gets the same answer.
pub async fn sign_out_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let codes = presented_sign_ins(&state.people, &headers)
        .into_iter()
        .map(str::to_string)
        .collect();
    state.people.sign_out(codes).await;
    with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        signed_out_cookie(&state.people),
    )
}

fn answer(people: &PeopleAccess, made: Result<NewSignIn, Refused>) -> Response {
    match made {
        Ok(sign_in) => with_cookie(
            Json(signed_in(&sign_in.actor)).into_response(),
            sign_in_cookie(people, &sign_in),
        ),
        Err(refused) => refusal(refused),
    }
}

fn with_cookie(mut response: Response, cookie: Option<header::HeaderValue>) -> Response {
    if let Some(cookie) = cookie {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    no_store(response)
}

/// A body that is not the JSON the route reads.
fn unreadable(rejection: &JsonRejection) -> Response {
    let body = RefusedResponse {
        code: "invalid_request",
        error: rejection.body_text(),
        field: None,
        authenticator: None,
    };
    no_store((rejection.status(), Json(body)).into_response())
}

fn refusal(refused: Refused) -> Response {
    let body = |code, error: &str, field| {
        Json(RefusedResponse {
            code,
            error: error.to_string(),
            field,
            authenticator: None,
        })
    };
    // Marked as Hatchdoor's own, so the page can tell it from a sign-in
    // proxy's refusal.
    let unauthorized = |body: Json<RefusedResponse>| {
        (StatusCode::UNAUTHORIZED, [AUTH_REQUIRED_HEADER], body).into_response()
    };
    let response = match refused {
        Refused::WrongNameOrPassword => unauthorized(body(
            "wrong_name_or_password",
            "That sign-in name and password don't go together. Check both, then try again.",
            None,
        )),
        Refused::CodeNeeded => unauthorized(body(
            "authenticator_code_needed",
            "Send the six digits your authenticator app shows for Hatchdoor as authenticator_code.",
            Some("authenticator_code"),
        )),
        Refused::AuthenticatorNeeded(offered) => unauthorized(Json(RefusedResponse {
            code: "authenticator_setup_needed",
            error: "Add this key to an authenticator app, then send it as authenticator_key with \
                    the six digits the app shows as authenticator_code."
                .to_string(),
            field: Some("authenticator_key"),
            authenticator: Some(AuthenticatorResponse {
                key: offered.key.text(),
                address: offered.address,
                scan: offered.scan,
            }),
        })),
        Refused::WrongCode(wrong) => unauthorized(body(
            "wrong_authenticator_code",
            wrong.message(),
            Some("authenticator_code"),
        )),
        Refused::NotSetUp => (
            StatusCode::CONFLICT,
            body(
                "not_set_up",
                "This Hatchdoor isn't set up yet. The person who runs the server goes first, with a setup link.",
                None,
            ),
        )
            .into_response(),
        Refused::DeadSetupLink => (
            StatusCode::GONE,
            body(
                "setup_link_dead",
                "This setup link no longer works. It was used already, or it is more than 24 hours old.",
                None,
            ),
        )
            .into_response(),
        Refused::Unusable { field, message } => (
            StatusCode::UNPROCESSABLE_ENTITY,
            body("unusable", message, Some(field)),
        )
            .into_response(),
        Refused::Damaged => (
            StatusCode::SERVICE_UNAVAILABLE,
            body(
                "people_files_damaged",
                "Nobody can sign in right now. Ask the person who runs this Hatchdoor to look at its log.",
                None,
            ),
        )
            .into_response(),
        Refused::Failed(error) => {
            tracing::error!("Setup, sign-in or sign-out failed: {error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                body(
                    "internal_error",
                    "Hatchdoor could not save that. Its log says why.",
                    None,
                ),
            )
                .into_response()
        }
    };
    no_store(response)
}

fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

/// Where a request comes from: the address of its connection, and nothing a
/// header claims (ADR-58 decision 9).
pub struct RequestCaller(Caller);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for RequestCaller {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(Caller {
            address: parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(address)| address.ip()),
            user_agent: parts
                .headers
                .get(header::USER_AGENT)
                .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned()),
        }))
    }
}
