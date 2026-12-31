//! HTTP adapter for the settings of the instance.

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Serialize;

use crate::api_types::ErrorResponse;
use crate::app_state::AppState;
use crate::people::VaultAccess;
use crate::settings::{self, FieldError, PatchSettingsRequest, SettingsRefusal};

#[derive(Debug, Serialize)]
struct SettingsValidationError {
    error: String,
    fields: Vec<FieldError>,
}

pub async fn get_settings_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(settings::listed(&state).await)
}

pub async fn patch_settings_handler(
    State(state): State<AppState>,
    Extension(access): Extension<VaultAccess>,
    request: Result<Json<PatchSettingsRequest>, JsonRejection>,
) -> Response {
    let request = match request {
        Ok(Json(request)) => request,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: error.body_text(),
                }),
            )
                .into_response();
        }
    };
    match settings::save(&state, &access, request).await {
        Ok(saved) => Json(saved).into_response(),
        Err(refusal) => refused(refusal),
    }
}

fn refused(refusal: SettingsRefusal) -> Response {
    match refusal {
        SettingsRefusal::Validation(fields) => (
            StatusCode::BAD_REQUEST,
            Json(SettingsValidationError {
                error: "Nothing was saved. Check the highlighted settings.".to_string(),
                fields,
            }),
        )
            .into_response(),
        // The server sends only the machine-readable consequence; issue #55
        // moved the words describing it (what will happen, and its permanence)
        // onto the page, keyed off this identifier.
        SettingsRefusal::Confirmation { kind } => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "confirmation_required": kind })),
        )
            .into_response(),
        // No agent key reaches this route.
        SettingsRefusal::NotForAKey(_) => {
            super::people::refusal(crate::people::Refused::NotForAKey)
        }
        SettingsRefusal::Person(refused) => super::people::refusal(refused),
        SettingsRefusal::Internal(message) => {
            crate::app_state::internal_error(message).into_response()
        }
    }
}
