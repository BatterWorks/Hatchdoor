//! The groups of an instance over HTTP, under `/api/v1/groups`: what an admin
//! does to them. Everyone reads them with the people, at `/api/v1/people`.
//!
//! A sign-in guards these routes, and `people` refuses every one of them to
//! someone who is not an admin. A demo has none of them (`src/server.rs`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::people::{RequestCaller, done, no_store, refusal, unreadable};
use crate::app_state::AppState;
use crate::people::Actor;
use crate::vault_management::{GroupChange, add_group, change_group};

#[derive(Deserialize)]
pub struct AddGroupRequest {
    name: String,
    /// The IDs of the people in it from the start.
    #[serde(default)]
    person_ids: Vec<String>,
}

#[derive(Serialize)]
struct AddedGroupResponse {
    id: String,
    name: String,
}

/// `POST /api/v1/groups`
pub async fn add_group_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<AddGroupRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let AddGroupRequest { name, person_ids } = request;
    match add_group(&state, &actor, name, person_ids, caller).await {
        Ok(added) => {
            let added = AddedGroupResponse {
                id: added.id,
                name: added.name,
            };
            no_store((StatusCode::CREATED, Json(added)).into_response())
        }
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct GroupNameRequest {
    name: String,
}

/// `PUT /api/v1/groups/{group_id}/name`
pub async fn rename_group_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<GroupNameRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let change = GroupChange::Rename(request.name);
    done(change_group(&state, &actor, id, change, caller).await)
}

/// `DELETE /api/v1/groups/{group_id}`: the group and every grant it holds.
pub async fn remove_group_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
) -> Response {
    done(change_group(&state, &actor, id, GroupChange::Remove, caller).await)
}

/// `PUT /api/v1/groups/{group_id}/people/{person_id}`
pub async fn put_in_group_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path((id, person_id)): Path<(String, String)>,
) -> Response {
    let change = GroupChange::PutIn(person_id);
    done(change_group(&state, &actor, id, change, caller).await)
}

/// `DELETE /api/v1/groups/{group_id}/people/{person_id}`
pub async fn take_out_of_group_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path((id, person_id)): Path<(String, String)>,
) -> Response {
    let change = GroupChange::TakeOut(person_id);
    done(change_group(&state, &actor, id, change, caller).await)
}
