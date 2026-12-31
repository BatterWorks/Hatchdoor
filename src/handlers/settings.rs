//! HTTP adapter for the settings of the instance.

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Serialize;

use crate::api_types::ErrorResponse;
use crate::app_state::AppState;
use crate::arrival::{Arrival, ArrivalRules};
use crate::auth::sign_in_cookie;
use crate::people::{Actor, VaultAccess};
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
    extensions: Extensions,
    headers: HeaderMap,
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
    let arrives = |rules: &ArrivalRules| Arrival::of(rules, &extensions, &headers);
    match settings::save(&state, &access, request, arrives).await {
        Ok(saved) => {
            let cookie = cookie_over_https(&state, &extensions, &headers).await;
            super::people::with_cookie(Json(saved).into_response(), cookie)
        }
        Err(refusal) => refused(refusal),
    }
}

/// The cookie an admin goes on with once the proxy they came through has its
/// name. Hatchdoor took their request for plain HTTP until then, and over HTTPS
/// it reads another cookie. The code in it is new: the one before may have
/// crossed the network unencrypted.
async fn cookie_over_https(
    state: &AppState,
    extensions: &Extensions,
    headers: &HeaderMap,
) -> Option<HeaderValue> {
    let rules = ArrivalRules::from_snapshot(&state.runtime_snapshot()).ok()?;
    if Arrival::read(extensions, headers).https || !Arrival::of(&rules, extensions, headers).https {
        return None;
    }
    match state
        .people
        .give_a_new_code(extensions.get::<Actor>()?)
        .await
    {
        Ok((code, keep)) => sign_in_cookie(&state.people, true, &code, keep),
        // They sign in once more.
        Err(refused) => {
            tracing::warn!(?refused, "Could not take a sign-in along to HTTPS");
            None
        }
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
