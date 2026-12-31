//! The Security page of an instance over HTTP, under `/api/v1/security`: what
//! an admin should look at, and the button that signs everyone out.
//!
//! `build_router` lets admins alone through to these. The page saves its
//! settings with the others (`handlers/settings.rs`).

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::Extensions;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::own_page::ProofRequest;
use super::people::{RequestCaller, done, no_store, refusal, unreadable};
use crate::app_state::AppState;
use crate::arrival::SeenArrival;
use crate::people::{Actor, SecurityReport};
use crate::settings::{SettingResponse, for_the_security_page};

#[derive(Serialize)]
struct SecurityResponse {
    #[serde(flatten)]
    report: SecurityReport,
    /// How this very request got here.
    arrival: SeenArrival,
    /// The settings the page is about, as `GET /api/settings` gives them.
    settings: Vec<SettingResponse>,
    /// `HATCHDOOR_PUBLIC_URL`, for the addresses an outside sign-in service has
    /// to be given.
    #[serde(skip_serializing_if = "Option::is_none")]
    public_url: Option<String>,
}

/// `GET /api/v1/security`
pub async fn security_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    extensions: Extensions,
    headers: HeaderMap,
) -> Response {
    match state.people.security(&actor) {
        Ok(report) => {
            let page = SecurityResponse {
                report,
                arrival: SeenArrival::of(&extensions, &headers),
                settings: for_the_security_page(&state.runtime_snapshot()),
                public_url: super::spa::public_url(&state),
            };
            no_store(Json(page).into_response())
        }
        Err(refused) => refusal(refused),
    }
}

#[derive(Serialize)]
struct NewsResponse {
    news: bool,
}

/// `GET /api/v1/security/news`: whether the Settings button gets its mark.
pub async fn security_news_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Response {
    match state.people.has_security_news(&actor) {
        Ok(news) => no_store(Json(NewsResponse { news }).into_response()),
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
pub struct SeenRequest {
    /// What `GET /api/v1/security` gave with the page.
    as_of: String,
}

/// `POST /api/v1/security/seen`: the admin has the page in front of them.
pub async fn saw_security_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    request: Result<Json<SeenRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    done(state.people.saw_security(&actor, request.as_of).await)
}

/// `POST /api/v1/security/sign-everyone-out`: every sign-in but this one.
pub async fn sign_everyone_out_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let ended = state
        .people
        .sign_everyone_out(&actor, request.proof, caller);
    done(ended.await)
}
