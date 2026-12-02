//! What a demo counts its visits with (ADR-55). `server.rs` mounts the route
//! in demo mode only; the app asks once per page load and adds the script.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::app_state::AppState;
use crate::config::DemoAnalytics;

#[derive(Serialize)]
struct DemoAnalyticsResponse<'a> {
    /// `null` when the demo counts nothing, so the app can tell "no counter"
    /// from "did not say".
    umami: Option<&'a DemoAnalytics>,
}

/// `GET /api/v1/demo/analytics`. Never cached, so removing the settings and
/// restarting stops the script at a returning visitor's next page load.
pub async fn demo_analytics_handler(State(state): State<AppState>) -> Response {
    let mut response = Json(DemoAnalyticsResponse {
        umami: state.demo_analytics.as_ref(),
    })
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
