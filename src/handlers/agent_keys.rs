//! Agent keys over HTTP: a person's own under `/api/v1/me/agent-keys`, and
//! under `/api/v1/people/{person_id}/agent-keys` those an admin makes or
//! cancels for somebody else. The lists come with a person's own page and with
//! `/api/v1/people`, where only an admin gets them.
//!
//! A sign-in guards every route here, so a key never makes or changes one.
//! `people` decides all of it. A demo has none of these routes
//! (`src/server.rs`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Deserializer, Serialize};

use super::people::{RequestCaller, done, no_store, refusal, unreadable};
use crate::app_state::AppState;
use crate::people::{Actor, Caller, KeyChange, KeyVaults, Level, NewKey};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewKeyRequest {
    name: String,
    level: Level,
    vaults: KeyVaults,
    /// Left out or `null` for a key that goes on until it is cancelled.
    ends_at: Option<String>,
    proof: Option<String>,
}

/// The only answer that ever holds the secret.
#[derive(Serialize)]
struct NewKeyResponse {
    id: String,
    key: String,
    /// Where an agent takes it. `null` with no public address set: then it is
    /// `/mcp` at the address the page was opened at.
    address: Option<String>,
}

/// `POST /api/v1/me/agent-keys`
pub async fn make_own_key_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<NewKeyRequest>, JsonRejection>,
) -> Response {
    let person_id = actor.person().id.clone();
    make(&state, &actor, person_id, caller, request).await
}

/// `POST /api/v1/people/{person_id}/agent-keys`: one for somebody else, by an
/// admin, who passes it on.
pub async fn make_key_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(person_id): Path<String>,
    request: Result<Json<NewKeyRequest>, JsonRejection>,
) -> Response {
    make(&state, &actor, person_id, caller, request).await
}

async fn make(
    state: &AppState,
    actor: &Actor,
    person_id: String,
    caller: Caller,
    request: Result<Json<NewKeyRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let asked = NewKey {
        name: request.name,
        level: request.level,
        vaults: request.vaults,
        ends_at: request.ends_at,
    };
    let made = state
        .people
        .make_key(actor, person_id, asked, request.proof, caller)
        .await;
    match made {
        Ok(made) => {
            let made = NewKeyResponse {
                id: made.id,
                key: made.secret,
                address: AppState::runtime_mcp_config(&state.runtime_snapshot())
                    .ok()
                    .and_then(|config| config.public_url)
                    .map(|address| format!("{address}/mcp")),
            };
            no_store((StatusCode::CREATED, Json(made)).into_response())
        }
        Err(refused) => refusal(refused),
    }
}

/// What is left out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyChangeRequest {
    name: Option<String>,
    level: Option<Level>,
    vaults: Option<KeyVaults>,
    /// `null` takes the end date away.
    #[serde(default, deserialize_with = "sent")]
    ends_at: Option<Option<String>>,
    proof: Option<String>,
}

/// Tells a field that was sent as `null` from one that was left out.
fn sent<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// `PATCH /api/v1/me/agent-keys/{key_id}`
pub async fn change_own_key_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(key_id): Path<String>,
    request: Result<Json<KeyChangeRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let change = KeyChange {
        name: request.name,
        level: request.level,
        vaults: request.vaults,
        ends_at: request.ends_at,
    };
    let changed = state
        .people
        .change_key(&actor, key_id, change, request.proof, caller)
        .await;
    if changed.is_ok() {
        tell_agents(&state);
    }
    done(changed)
}

/// `DELETE /api/v1/me/agent-keys/{key_id}`: cancel it, or take one that ended
/// off the list.
pub async fn cancel_own_key_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(key_id): Path<String>,
) -> Response {
    let person_id = actor.person().id.clone();
    cancel(&state, &actor, person_id, key_id, caller).await
}

/// `DELETE /api/v1/people/{person_id}/agent-keys/{key_id}`: the same, of
/// somebody else, by an admin.
pub async fn cancel_key_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path((person_id, key_id)): Path<(String, String)>,
) -> Response {
    cancel(&state, &actor, person_id, key_id, caller).await
}

async fn cancel(
    state: &AppState,
    actor: &Actor,
    person_id: String,
    key_id: String,
    caller: Caller,
) -> Response {
    let cancelled = state
        .people
        .cancel_key(actor, person_id, key_id, caller)
        .await;
    if cancelled.is_ok() {
        tell_agents(state);
    }
    done(cancelled)
}

/// A key's level decides which tools its agent is shown, and a subscription
/// ends with its key: each one looks again when it hears this.
pub(super) fn tell_agents(state: &AppState) {
    // It fails only when no agent is listening.
    let _ = state.mcp_tools_changed.send(());
}
