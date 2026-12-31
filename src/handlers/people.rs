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
    AUTH_REQUIRED_HEADER, actor_of, device_cookie, presented_device_marks, presented_sign_ins,
    sign_in_cookie, signed_out_cookie,
};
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
}

#[derive(Serialize)]
struct PersonResponse {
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
            id: actor.person().id.clone(),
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
    let made = finish_setup(&state, request.code, request.chosen.into(), caller).await;
    answer(&state.people, made)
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

pub(super) fn answer(people: &PeopleAccess, made: Result<NewSignIn, Refused>) -> Response {
    match made {
        Ok(sign_in) => {
            let response = Json(signed_in(&sign_in.actor)).into_response();
            let response = with_cookie(response, sign_in_cookie(people, &sign_in));
            with_cookie(response, device_cookie(people, &sign_in))
        }
        Err(refused) => refusal(refused),
    }
}

fn with_cookie(mut response: Response, cookie: Option<header::HeaderValue>) -> Response {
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
            authenticator: Some((*offered).into()),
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
        Refused::SignInEnded => {
            unauthorized(body("sign_in_ended", "Your sign-in has ended. Sign in again.", None))
        }
        Refused::ProofNeeded => (
            StatusCode::FORBIDDEN,
            body(
                "proof_needed",
                "Send the six digits your authenticator app shows for Hatchdoor as proof.",
                Some("proof"),
            ),
        )
            .into_response(),
        Refused::WrongProof(wrong) => (
            StatusCode::FORBIDDEN,
            body("wrong_proof", wrong.message(), Some("proof")),
        )
            .into_response(),
        Refused::WrongCurrentPassword => (
            StatusCode::FORBIDDEN,
            body(
                "wrong_current_password",
                "That isn't your current password.",
                Some("current_password"),
            ),
        )
            .into_response(),
        Refused::WrongNewCode(wrong) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            body(
                "wrong_authenticator_code",
                wrong.message(),
                Some("authenticator_code"),
            ),
        )
            .into_response(),
        Refused::LastWayIn => (
            StatusCode::CONFLICT,
            body(
                "last_way_in",
                "It is your only way in, so it can't be removed.",
                None,
            ),
        )
            .into_response(),
        Refused::NoSuchSignIn => (
            StatusCode::NOT_FOUND,
            body(
                "sign_in_not_found",
                "That device is signed out already.",
                None,
            ),
        )
            .into_response(),
        Refused::NoSuchKey => (
            StatusCode::NOT_FOUND,
            body(
                "agent_key_not_found",
                "That agent key is gone already.",
                None,
            ),
        )
            .into_response(),
        Refused::KeyEnded => (
            StatusCode::CONFLICT,
            body(
                "agent_key_ended",
                "That agent key has ended. Make a new one.",
                None,
            ),
        )
            .into_response(),
        Refused::DeadInvite => (
            StatusCode::GONE,
            body(
                "invite_link_dead",
                "This invite no longer works. It was used already, it is more than 7 days old, or an admin made a newer one or cancelled it.",
                None,
            ),
        )
            .into_response(),
        Refused::DeadReset => (
            StatusCode::GONE,
            body(
                "reset_link_dead",
                "This reset link no longer works. It was used already, it is more than 24 hours old, or an admin cancelled it or made a newer one.",
                None,
            ),
        )
            .into_response(),
        Refused::PhoneProofNeeded => (
            StatusCode::FORBIDDEN,
            body(
                "reset_proof_needed",
                "Send the six digits your authenticator app shows for Hatchdoor to /api/v1/reset/prove first, then the proof it gives with the new password, within 15 minutes.",
                Some("proof"),
            ),
        )
            .into_response(),
        Refused::Renamed(name) => (
            StatusCode::CONFLICT,
            body(
                "sign_in_name_changed",
                &format!(
                    "An admin changed your sign-in name to {name}. That is what you sign in with \
                     from now on."
                ),
                Some("sign_in_name"),
            ),
        )
            .into_response(),
        Refused::NotAnAdmin => (
            StatusCode::FORBIDDEN,
            body(
                "not_an_admin",
                "Only an admin can do that.",
                None,
            ),
        )
            .into_response(),
        Refused::NotYourself => (
            StatusCode::FORBIDDEN,
            body(
                "not_yourself",
                "You can't do that for yourself. Change your own password and authenticator app on your own page, or ask another admin.",
                None,
            ),
        )
            .into_response(),
        Refused::LastAdmin => (
            StatusCode::CONFLICT,
            body(
                "last_admin",
                "A server always needs an admin, and this is the only one. Make someone else an admin first.",
                None,
            ),
        )
            .into_response(),
        Refused::NoSuchPerson => (
            StatusCode::NOT_FOUND,
            body(
                "person_not_found",
                "That person is not on this server any more.",
                None,
            ),
        )
            .into_response(),
        Refused::NotJoined => (
            StatusCode::CONFLICT,
            body(
                "not_joined",
                "They have not joined yet. This can wait until they have.",
                None,
            ),
        )
            .into_response(),
        Refused::AlreadyJoined => (
            StatusCode::CONFLICT,
            body(
                "already_joined",
                "They joined already, so they need no invite link.",
                None,
            ),
        )
            .into_response(),
        Refused::NameTaken(name) => (
            StatusCode::CONFLICT,
            body(
                "sign_in_name_taken",
                &format!("{name} is already on this server."),
                Some("sign_in_name"),
            ),
        )
            .into_response(),
        Refused::NameUsedBefore(name) => (
            StatusCode::CONFLICT,
            body(
                "sign_in_name_used",
                &format!(
                    "{name} was used on this server before, so it can't be given to someone new. \
                     Pick another name."
                ),
                Some("sign_in_name"),
            ),
        )
            .into_response(),
        Refused::NoVaultAccess(denied @ Denied::Unreachable) => (
            StatusCode::NOT_FOUND,
            body("vault_not_found", &denied.to_string(), None),
        )
            .into_response(),
        Refused::NoVaultAccess(denied) => (
            StatusCode::FORBIDDEN,
            body("vault_access_too_low", &denied.to_string(), None),
        )
            .into_response(),
        Refused::OwnsTheVault => (
            StatusCode::CONFLICT,
            body(
                "owns_the_vault",
                "They own this Vault, so they always have access to it.",
                None,
            ),
        )
            .into_response(),
        Refused::NoSuchGroup => (
            StatusCode::NOT_FOUND,
            body(
                "group_not_found",
                "That group is not on this server any more.",
                None,
            ),
        )
            .into_response(),
        Refused::GroupNameTaken(name) => (
            StatusCode::CONFLICT,
            body(
                "group_name_taken",
                &format!("There is already a group called {name}."),
                Some("name"),
            ),
        )
            .into_response(),
        Refused::NoSuchGrant => (
            StatusCode::NOT_FOUND,
            body(
                "vault_not_shared",
                "This Vault is not shared with them any more.",
                None,
            ),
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
            tracing::error!("A change to who can sign in failed: {error}");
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

/// Where a request comes from: the address of its connection, and nothing a
/// header claims (ADR-58 decision 9).
pub struct RequestCaller(pub(super) Caller);

/// The headers a proxy adds. They say that there is one, whoever sent them,
/// and what they hold is not read.
fn came_through_a_proxy(headers: &HeaderMap) -> bool {
    headers.keys().any(|name| {
        let name = name.as_str();
        name == "forwarded" || name == "x-real-ip" || name.starts_with("x-forwarded-")
    })
}

pub(crate) fn caller_of(extensions: &axum::http::Extensions, headers: &HeaderMap) -> Caller {
    Caller {
        address: extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip()),
        through_proxy: came_through_a_proxy(headers),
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
