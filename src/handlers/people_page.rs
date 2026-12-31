//! The people of an instance over HTTP, under `/api/v1/people`: who is here,
//! and what an admin does to them. And the open routes an invite link and a
//! reset link lead to.
//!
//! A sign-in guards `/api/v1/people`. Everyone who has one reads the list, and
//! `people` refuses every change to someone who is not an admin. A visitor
//! to a demo reads the list as the demo person does (`src/demo_answers.rs`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::people::{RequestCaller, answer, done, no_store, refusal, unreadable};
use super::spa::public_url;
use crate::app_state::AppState;
use crate::arrival::Arrival;
use crate::auth::presented_device_marks;
use crate::people::Refused;
use crate::people::{Actor, Joining, OneTimeLink, Resetting};
use crate::vault_management::{add_person, remove_person, rename_person, set_admin};

/// `GET /api/v1/people`
pub async fn list_people_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    match state.people.list(&actor).await {
        Ok(people) => no_store(Json(people).into_response()),
        Err(refused) => refusal(refused),
    }
}

/// An invite link or a reset link, which no later answer shows again.
#[derive(Serialize)]
struct LinkResponse {
    /// What stands behind the `#` of the link.
    code: String,
    /// `null` when no public address is set. The link is then `/invite#<code>`
    /// or `/reset#<code>` at whatever address people open this instance.
    link: Option<String>,
    ends_at: String,
}

impl LinkResponse {
    fn of(state: &AppState, made: OneTimeLink) -> Self {
        Self {
            link: public_url(state).map(|address| made.at(&address)),
            code: made.code,
            ends_at: made.ends_at,
        }
    }
}

#[derive(Deserialize)]
pub struct SignInNameRequest {
    sign_in_name: String,
}

#[derive(Deserialize)]
pub struct AddPersonRequest {
    sign_in_name: String,
    /// The groups they are in from the start.
    #[serde(default)]
    group_ids: Vec<String>,
}

#[derive(Serialize)]
struct AddedResponse {
    id: String,
    sign_in_name: String,
    #[serde(flatten)]
    invite: LinkResponse,
}

/// `POST /api/v1/people`: add someone, and get the link they join with.
pub async fn add_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<AddPersonRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let AddPersonRequest {
        sign_in_name,
        group_ids,
    } = request;
    match add_person(&state, &actor, sign_in_name, group_ids, caller).await {
        Ok(added) => {
            let added = AddedResponse {
                id: added.id,
                sign_in_name: added.sign_in_name,
                invite: LinkResponse::of(&state, added.invite),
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
    link_answer(&state, state.people.invite_again(&actor, id, caller).await)
}

fn link_answer(state: &AppState, made: Result<OneTimeLink, Refused>) -> Response {
    match made {
        Ok(link) => no_store(Json(LinkResponse::of(state, link)).into_response()),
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
    done(rename_person(&state, &actor, id, request.sign_in_name, caller).await)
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
    done(set_admin(&state, &actor, id, request.admin, request.proof, caller).await)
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
    done(remove_person(&state, &actor, id, request.proof, caller).await)
}

/// A change to somebody's ways in, which asks the admin for proof.
#[derive(Deserialize)]
pub struct WayInRequest {
    proof: Option<String>,
}

/// `POST /api/v1/people/{person_id}/reset-link`: a link with which they choose
/// a new password. It ends the one before it.
pub async fn make_reset_link_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<WayInRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let made = state
        .people
        .make_reset_link(&actor, id, request.proof, caller)
        .await;
    link_answer(&state, made)
}

/// `POST /api/v1/people/{person_id}/reset-link/cancel`
pub async fn cancel_reset_link_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
) -> Response {
    done(state.people.cancel_reset_link(&actor, id, caller).await)
}

/// `POST /api/v1/people/{person_id}/authenticator/remove`: for a lost phone.
pub async fn remove_authenticator_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<WayInRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let removed = state
        .people
        .remove_authenticator(&actor, id, request.proof, caller)
        .await;
    done(removed)
}

/// `POST /api/v1/people/{person_id}/sign-in-service/remove`: their account at
/// the outside sign-in service.
pub async fn untie_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<WayInRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let people = &state.people;
    let removed = people.untie_person(&actor, id, request.proof, caller);
    done(removed.await)
}

/// `POST /api/v1/people/{person_id}/sign-ins/end`: sign them out everywhere.
/// The answer says nothing about where that was.
pub async fn sign_out_person_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    Path(id): Path<String>,
    request: Result<Json<WayInRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let ended = state
        .people
        .sign_out_person(&actor, id, request.proof, caller)
        .await;
    done(ended)
}

/// The code a one-time link carries.
#[derive(Deserialize)]
pub struct LinkCheckRequest {
    code: String,
}

/// `POST /api/v1/invite/check`: whom a link is for and who sent it, without
/// using it up. The code comes in the body, as for a setup link.
pub async fn check_invite_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    request: Result<Json<LinkCheckRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    match state.people.check_invite(&request.code, arrival.address) {
        Ok(invited) => no_store(Json(invited).into_response()),
        Err(refused) => refusal(refused),
    }
}

/// What someone chooses on the page of a one-time link.
#[derive(Deserialize)]
struct ChosenRequest {
    /// The name that page showed. Left out, the one on file is it.
    sign_in_name: Option<String>,
    password: String,
    authenticator_code: Option<String>,
    authenticator_key: Option<String>,
    /// Someone an admin excused from a code sets one up all the same.
    #[serde(default)]
    with_a_code: bool,
    #[serde(default)]
    keep_signed_in: bool,
}

impl From<ChosenRequest> for Joining {
    fn from(chosen: ChosenRequest) -> Self {
        Self {
            sign_in_name: chosen.sign_in_name,
            password: chosen.password,
            authenticator_code: chosen.authenticator_code,
            authenticator_key: chosen.authenticator_key,
            with_a_code: chosen.with_a_code,
            keep: chosen.keep_signed_in,
        }
    }
}

#[derive(Deserialize)]
pub struct JoinRequest {
    /// Of the invite link, not of the authenticator app.
    code: String,
    #[serde(flatten)]
    chosen: ChosenRequest,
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
    let https = caller.https;
    let made = state
        .people
        .join(request.code, request.chosen.into(), caller)
        .await;
    answer(&state.people, https, made)
}

/// `POST /api/v1/reset/check`: whom a reset link is for and what it asks first,
/// without using it up.
pub async fn check_reset_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    request: Result<Json<LinkCheckRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let checked = state.people.check_reset(request.code, arrival.address);
    match checked.await {
        Ok(person) => no_store(Json(person).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct ResetProofRequest {
    /// Of the reset link.
    code: String,
    authenticator_code: String,
}

/// What the page sends back with the new password.
#[derive(Serialize)]
struct ResetProofResponse {
    proof: String,
}

/// `POST /api/v1/reset/prove`: give the code of the person's app, where the
/// link asks one, before the new password.
pub async fn prove_for_reset_handler(
    State(state): State<AppState>,
    arrival: Arrival,
    request: Result<Json<ResetProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state
        .people
        .prove_for_reset(request.code, request.authenticator_code, arrival.address)
        .await;
    match proved {
        Ok(proof) => no_store(Json(ResetProofResponse { proof }).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct ResetRequest {
    /// Of the reset link.
    code: String,
    /// What `/api/v1/reset/prove` gave, where the link asks for a code.
    proof: Option<String>,
    #[serde(flatten)]
    chosen: ChosenRequest,
}

/// `POST /api/v1/reset`: choose a new password with the code a reset link
/// carries, and be signed in.
pub async fn finish_reset_handler(
    State(state): State<AppState>,
    RequestCaller(mut caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<ResetRequest>, JsonRejection>,
) -> Response {
    caller.device_marks = presented_device_marks(&state.people, &headers);
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let given = Resetting {
        proof: request.proof,
        chosen: request.chosen.into(),
    };
    let https = caller.https;
    let made = state.people.finish_reset(request.code, given, caller).await;
    answer(&state.people, https, made)
}
