//! A person's own page over HTTP, under `/api/v1/me`: how they sign in, where
//! they are signed in, and what happened to either.
//!
//! A sign-in guards every route here. Each change takes `proof`, the code the
//! person's app shows, which is needed once in 15 minutes and may be left out
//! until the answer says `proof_needed`. `people` decides all of it. A demo has
//! none of these routes (`src/server.rs`).

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;

use super::people::{AuthenticatorResponse, RequestCaller, no_store, refusal, unreadable};
use crate::app_state::AppState;
use crate::people::{Actor, NewPassword, Refused};

/// `GET /api/v1/me`
pub async fn own_page_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    match state.people.own_page(&actor) {
        Ok(page) => no_store(Json(page).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct ProofRequest {
    proof: Option<String>,
}

/// `POST /api/v1/me/proof`: give the proof alone, for a change that follows.
pub async fn prove_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    done(state.people.prove(&actor, request.proof).await)
}

const fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub struct NewPasswordRequest {
    current_password: String,
    new_password: String,
    #[serde(default = "yes")]
    sign_out_others: bool,
    proof: Option<String>,
}

/// `PUT /api/v1/me/password`
pub async fn change_password_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<NewPasswordRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    if let Err(refused) = state.people.prove(&actor, request.proof).await {
        return refusal(refused);
    }
    let given = NewPassword {
        current: request.current_password,
        new: request.new_password,
        sign_out_others: request.sign_out_others,
    };
    done(state.people.change_password(&actor, given, caller).await)
}

/// `POST /api/v1/me/authenticator/new-key`: a key to add to another app.
pub async fn offer_authenticator_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    match state.people.offer_authenticator(&actor) {
        Ok(offered) => no_store(Json(AuthenticatorResponse::from(offered)).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct NewAuthenticatorRequest {
    authenticator_key: String,
    /// What the app that holds that key shows. `proof` is a code of the app
    /// in use so far.
    authenticator_code: String,
    #[serde(default = "yes")]
    sign_out_others: bool,
    proof: Option<String>,
}

/// `PUT /api/v1/me/authenticator`
pub async fn replace_authenticator_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<NewAuthenticatorRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    if let Err(refused) = state.people.prove(&actor, request.proof).await {
        return refusal(refused);
    }
    let replaced = state.people.replace_authenticator(
        &actor,
        request.authenticator_key,
        request.authenticator_code,
        request.sign_out_others,
        caller,
    );
    done(replaced.await)
}

#[derive(Deserialize)]
pub struct EndSignInRequest {
    id: String,
    proof: Option<String>,
}

/// `POST /api/v1/me/sign-ins/end`: sign one device out.
pub async fn end_sign_in_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<EndSignInRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    if let Err(refused) = state.people.prove(&actor, request.proof).await {
        return refusal(refused);
    }
    done(state.people.end_sign_in(&actor, request.id, caller).await)
}

/// `POST /api/v1/me/sign-ins/end-others`: sign every device out but this one.
pub async fn end_other_sign_ins_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    if let Err(refused) = state.people.prove(&actor, request.proof).await {
        return refusal(refused);
    }
    done(state.people.end_other_sign_ins(&actor, caller).await)
}

#[derive(Deserialize)]
pub struct SettleNoticesRequest {
    ids: Vec<String>,
    /// Whether the person says that it was them.
    #[serde(default)]
    mine: bool,
}

/// `POST /api/v1/me/notices/settle`: the person has read these.
pub async fn settle_notices_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    request: Result<Json<SettleNoticesRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let settled = state
        .people
        .settle_notices(&actor, request.ids, request.mine);
    done(settled.await)
}

fn done(outcome: Result<(), Refused>) -> Response {
    match outcome {
        Ok(()) => no_store(StatusCode::NO_CONTENT.into_response()),
        Err(refused) => refusal(refused),
    }
}
