//! What an admin does about a Vault as a whole over HTTP: give it to somebody
//! else, bring back a removed one, delete the files of one, and take one whose
//! folder is gone off the list. The core
//! decides all of it (`src/vault_management/removed_and_given.rs`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;

use super::people::{no_store, unreadable};
use super::vaults::{
    json_rejection_response, management_error_response, mutation_response, parse_vault_id,
    sharing_refused_response,
};
use crate::app_state::AppState;
use crate::people::VaultAccess;
use crate::vault_management::VaultCollectionManagement;

/// `PUT /api/v1/vaults/{vault_id}/owner`
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiveVaultRequest {
    expected_registry_revision: u64,
    person_id: String,
}

pub async fn give_vault_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
    Path(raw_id): Path<String>,
    request: Result<Json<GiveVaultRequest>, JsonRejection>,
) -> Response {
    let vault_id = match parse_vault_id(&raw_id) {
        Ok(vault_id) => vault_id,
        Err(error) => return management_error_response(error),
    };
    let Json(request) = match request {
        Ok(request) => request,
        Err(error) => return json_rejection_response(error),
    };
    let core = VaultCollectionManagement::new(&state, access);
    let revision = request.expected_registry_revision;
    match core.give_away(vault_id, request.person_id, revision).await {
        Ok(response) => mutation_response(StatusCode::OK, response),
        Err(refused) => sharing_refused_response(refused),
    }
}

/// `GET /api/v1/removed-vaults`
pub async fn removed_vaults_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
) -> Response {
    match VaultCollectionManagement::new(&state, access).removed_vaults() {
        Ok(removed) => no_store(Json(removed).into_response()),
        Err(error) => management_error_response(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BringBackRequest {
    expected_registry_revision: u64,
}

/// `POST /api/v1/removed-vaults/{vault_id}/bring-back`
pub async fn bring_vault_back_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
    Path(raw_id): Path<String>,
    request: Result<Json<BringBackRequest>, JsonRejection>,
) -> Response {
    let vault_id = match parse_vault_id(&raw_id) {
        Ok(vault_id) => vault_id,
        Err(error) => return management_error_response(error),
    };
    let Json(request) = match request {
        Ok(request) => request,
        Err(error) => return json_rejection_response(error),
    };
    let core = VaultCollectionManagement::new(&state, access);
    let back = core.bring_back(vault_id, request.expected_registry_revision);
    match back.await {
        Ok(response) => mutation_response(StatusCode::OK, response),
        Err(error) => management_error_response(error),
    }
}

/// As every other change that takes `proof`, under `/api/v1/me` and
/// `/api/v1/people`, this one may leave it out until the answer says
/// `proof_needed`.
#[derive(Deserialize)]
pub struct DeleteFilesRequest {
    proof: Option<String>,
}

/// `POST /api/v1/removed-vaults/{vault_id}/delete-files`
pub async fn delete_vault_files_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
    Path(raw_id): Path<String>,
    request: Result<Json<DeleteFilesRequest>, JsonRejection>,
) -> Response {
    let vault_id = match parse_vault_id(&raw_id) {
        Ok(vault_id) => vault_id,
        Err(error) => return management_error_response(error),
    };
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let core = VaultCollectionManagement::new(&state, access);
    match core.delete_files(vault_id, request.proof).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => sharing_refused_response(refused),
    }
}

/// `DELETE /api/v1/removed-vaults/{vault_id}`
pub async fn forget_removed_vault_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
    Path(raw_id): Path<String>,
) -> Response {
    let vault_id = match parse_vault_id(&raw_id) {
        Ok(vault_id) => vault_id,
        Err(error) => return management_error_response(error),
    };
    let core = VaultCollectionManagement::new(&state, access);
    match core.forget_removed(vault_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => sharing_refused_response(refused),
    }
}
