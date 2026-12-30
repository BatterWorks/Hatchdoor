//! The people of an instance over HTTP, under `/api/v1/people`: who is here,
//! and what an admin does to them. And the two open routes an invite link
//! leads to.
//!
//! A sign-in guards `/api/v1/people`. Everyone who has one reads the list, and
//! `people` refuses every change to someone who is not an admin. A demo has
//! none of these routes (`src/server.rs`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::people::{RequestCaller, answer, done, no_store, refusal, unreadable};
use super::spa::public_url;
use crate::app_state::AppState;
use crate::auth::presented_device_marks;
use crate::people::{Actor, InviteLink, Joining};

/// `GET /api/v1/people`
pub async fn list_people_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    match state.people.list(&actor) {
        Ok(people) => no_store(Json(people).into_response()),
        Err(refused) => refusal(refused),
    }
}

/// An invite link, which no later answer shows again.
#[derive(Serialize)]
struct InviteResponse {
    /// What stands behind the `#` of the link.
    code: String,
    /// `null` when no public address is set. The link is then `/invite#<code>`
    /// at whatever address people open this instance.
    link: Option<String>,
    ends_at: String,
}

impl InviteResponse {
    fn of(state: &AppState, invite: InviteLink) -> Self {
        Self {
            link: public_url(state).map(|address| invite.at(&address)),
            code: invite.code,
            ends_at: invite.ends_at,
        }
    }
}

#[derive(Deserialize)]
pub struct SignInNameRequest {
    sign_in_name: String,
}

#[derive(Serialize)]
struct AddedResponse {
    id: String,
    sign_in_name: String,
    #[serde(flatten)]
    invite: InviteResponse,
}

/// `POST /api/v1/people`: add someone, and get the link they join with.
pub async fn add_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<SignInNameRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let added = state
        .people
        .add_person(&actor, request.sign_in_name, caller)
        .await;
    match added {
        Ok(added) => {
            let added = AddedResponse {
                id: added.id,
                sign_in_name: added.sign_in_name,
                invite: InviteResponse::of(&state, added.invite),
            };
            no_store((StatusCode::CREATED, Json(added)).into_response())
        }
        Err(refused) => refusal(refused),
    }
}

/// `POST /api/v1/people/{person_id}/invite`: a new link, which ends the one
/// before it.
pub async fn invite_again_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
) -> Response {
    match state.people.invite_again(&actor, id, caller).await {
        Ok(invite) => no_store(Json(InviteResponse::of(&state, invite)).into_response()),
        Err(refused) => refusal(refused),
    }
}

/// `PUT /api/v1/people/{person_id}/sign-in-name`
pub async fn rename_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<SignInNameRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let renamed = state
        .people
        .rename(&actor, id, request.sign_in_name, caller)
        .await;
    done(renamed)
}

#[derive(Deserialize)]
pub struct AdminRequest {
    admin: bool,
    proof: Option<String>,
}

/// `PUT /api/v1/people/{person_id}/admin`
pub async fn set_admin_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<AdminRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let set = state
        .people
        .set_admin(&actor, id, request.admin, request.proof, caller)
        .await;
    done(set)
}

#[derive(Deserialize)]
pub struct RemovePersonRequest {
    /// Needed when the person is an admin.
    proof: Option<String>,
}

/// `POST /api/v1/people/{person_id}/remove`
pub async fn remove_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<RemovePersonRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let removed = state
        .people
        .remove_person(&actor, id, request.proof, caller)
        .await;
    done(removed)
}

#[derive(Deserialize)]
pub struct InviteCheckRequest {
    code: String,
}

/// `POST /api/v1/invite/check`: whom a link is for and who sent it, without
/// using it up. The code comes in the body, as for a setup link.
pub async fn check_invite_handler(
    State(state): State<AppState>,
    request: Result<Json<InviteCheckRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    match state.people.check_invite(&request.code) {
        Ok(invited) => no_store(Json(invited).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct JoinRequest {
    /// Of the invite link, not of the authenticator app.
    code: String,
    /// The name the invite page showed. Left out, the one on file is it.
    sign_in_name: Option<String>,
    password: String,
    authenticator_code: Option<String>,
    authenticator_key: Option<String>,
    #[serde(default)]
    keep_signed_in: bool,
}

/// `POST /api/v1/invite`: join with the code an invite link carries, and be
/// signed in. A script sends the same (ADR-14).
pub async fn join_handler(
    State(state): State<AppState>,
    RequestCaller(mut caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<JoinRequest>, JsonRejection>,
) -> Response {
    caller.device_marks = presented_device_marks(&state.people, &headers);
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let given = Joining {
        sign_in_name: request.sign_in_name,
        password: request.password,
        authenticator_code: request.authenticator_code,
        authenticator_key: request.authenticator_key,
        keep: request.keep_signed_in,
    };
    let made = state.people.join(request.code, given, caller).await;
    answer(&state.people, made)
}
