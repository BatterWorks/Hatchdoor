//! A person's own page over HTTP, under `/api/v1/me`: how they sign in, where
//! they are signed in, and what happened to either.
//!
//! A sign-in guards every route here. Each change takes `proof`, the code the
//! person's app shows or the password of someone without one, which is needed
//! once in 15 minutes and may be left out until the answer says `proof_needed`.
//! Someone with neither proves it at the outside sign-in service first
//! (`handlers::sign_in_service`). `people` decides all of it. A visitor to a
//! demo reads the demo person's page (`src/demo_answers.rs`).

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::people::{AuthenticatorResponse, RequestCaller, done, no_store, refusal, unreadable};
use crate::app_state::AppState;
use crate::arrival::Arrival;
use crate::people::{Actor, NewPassword, OwnPage, PasswordAlone};

#[derive(Serialize)]
struct OwnPageResponse {
    #[serde(flatten)]
    page: OwnPage,
    agents: AgentSwitches,
}

/// The two switches of the server over every agent key, which only an admin
/// flips and which decide what anyone's key can do now.
#[derive(Serialize)]
struct AgentSwitches {
    connect: bool,
    change_notes: bool,
}

/// `GET /api/v1/me`
pub async fn own_page_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    let agents = match AppState::runtime_mcp_config(&state.runtime_snapshot()) {
        Ok(mcp) => AgentSwitches {
            connect: mcp.enabled,
            change_notes: mcp.write_enabled,
        },
        // `/mcp` lets nobody in under settings it cannot read.
        Err(_) => AgentSwitches {
            connect: false,
            change_notes: false,
        },
    };
    match state.people.own_page(&actor) {
        Ok(page) => no_store(Json(OwnPageResponse { page, agents }).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct ProofRequest {
    pub(super) proof: Option<String>,
}

/// `POST /api/v1/me/proof`: give the proof alone, for a change that follows.
pub async fn prove_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    arrival: Arrival,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state.people.prove(&actor, request.proof, arrival.address);
    done(proved.await)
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
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
        return refusal(refused);
    }
    let given = NewPassword {
        current: request.current_password,
        new: request.new_password,
        sign_out_others: request.sign_out_others,
    };
    done(state.people.change_password(&actor, given, caller).await)
}

#[derive(Deserialize)]
pub struct FirstPasswordRequest {
    new_password: String,
    proof: Option<String>,
}

/// `POST /api/v1/me/password`: choose a password, for someone who has none.
pub async fn add_password_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<FirstPasswordRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
        return refusal(refused);
    }
    let added = state
        .people
        .add_password(&actor, request.new_password, caller);
    done(added.await)
}

/// `POST /api/v1/me/password/remove`: go on with the outside sign-in service
/// alone.
pub async fn remove_password_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
        return refusal(refused);
    }
    done(state.people.remove_password(&actor, caller).await)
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
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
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
pub struct GiveUpCodeRequest {
    /// Of 15 characters or more, because it stands alone from then on.
    new_password: String,
    #[serde(default = "yes")]
    sign_out_others: bool,
    proof: Option<String>,
}

/// `POST /api/v1/me/authenticator/remove`: do without a code, for someone an
/// admin excused from it.
pub async fn give_up_code_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<GiveUpCodeRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
        return refusal(refused);
    }
    let given = PasswordAlone {
        new: request.new_password,
        sign_out_others: request.sign_out_others,
    };
    done(state.people.give_up_code(&actor, given, caller).await)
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
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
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
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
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
