//! HTTP wire shaping for the Vault asset route in `handlers/vault_content.rs`:
//! the success response's headers, and the status each contained-resource
//! failure carries.
//!
//! The policy itself — path containment, the servable-extension allow-list, the
//! content-type table, the size bound, and the route's own URL shape — is not
//! here. It belongs to the read core (`vault_read::assets`, reached through
//! `VaultReadCore::contained_asset`), so the MCP `get_attachment` tool answers
//! on exactly the same rules rather than importing this adapter (#188, ADR-19).

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::vault_read::AssetPathError;

/// An asset for someone who had to be let in. The browser keeps it and asks
/// before each use, so that it shows nothing after a sign-out, and an asset
/// that did not change costs no second download. A demo, open to all, keeps
/// the plain hour of [`asset_response`].
pub(crate) fn guarded_asset_response(
    request: &HeaderMap,
    content_type: &'static str,
    bytes: Vec<u8>,
) -> Response {
    let tag = format!("\"{}\"", &blake3::hash(&bytes).to_hex()[..32]);
    let known = request
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        // A proxy that compresses marks the tag as weak.
        .is_some_and(|tags| {
            tags.split(',')
                .any(|known| known.trim().trim_start_matches("W/") == tag)
        });
    let mut response = asset_response(content_type, bytes);
    if known {
        // With every header of the full answer: a browser puts these over the
        // ones it kept, an SVG's sandbox among them.
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        *response.body_mut() = axum::body::Body::empty();
    }
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        headers.insert(header::ETAG, tag);
    }
    response
}

/// Shared response shape for a resolved, in-bounds asset/attachment file,
/// used by the Vault-scoped route in `handlers/vault_content.rs`.
pub(crate) fn asset_response(content_type: &'static str, bytes: Vec<u8>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    // Cacheable in the browser (assets re-render on every note view) but never
    // in shared caches: only the person who is signed in may see it, which a
    // proxy's cache does not check.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    if content_type == "image/svg+xml" {
        // SVGs can carry scripts that execute on direct navigation. Sandbox the
        // document and force a download on navigation; <img> embedding (which
        // never executes scripts) is unaffected by either header.
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
    if content_type == "application/json" {
        // The one JSON asset is an Obsidian canvas, which Hatchdoor does not
        // draw: a navigation to it saves the file (ADR-53).
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }

    (StatusCode::OK, headers, bytes).into_response()
}

/// The HTTP status one contained-resource failure carries. The `code` and the
/// message come from the core's own [`AssetPathError`], so this route's
/// `VaultApiError{code, ...}` body and the MCP tool error cannot silently
/// diverge on the same underlying containment outcome.
pub(crate) fn asset_error_parts(
    kind: AssetPathError,
    requested_path: &str,
) -> (&'static str, StatusCode, String) {
    let status = match kind {
        AssetPathError::BadRequest => StatusCode::BAD_REQUEST,
        AssetPathError::Forbidden => StatusCode::FORBIDDEN,
        AssetPathError::NotFound => StatusCode::NOT_FOUND,
        AssetPathError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        AssetPathError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (kind.code(), status, kind.message(requested_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_error_parts_pairs_each_core_code_with_its_http_meaning() {
        assert_eq!(
            asset_error_parts(AssetPathError::NotFound, "a.png"),
            (
                "asset_not_found",
                StatusCode::NOT_FOUND,
                "Asset not found: a.png".to_string()
            )
        );
        assert_eq!(
            asset_error_parts(AssetPathError::Forbidden, "secret.txt").1,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            asset_error_parts(AssetPathError::TooLarge, "big.pdf").1,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    /// ADR-53: a canvas is JSON Hatchdoor does not draw, so it downloads.
    #[test]
    fn a_canvas_is_served_as_a_json_download_and_a_pdf_stays_inline() {
        let response = asset_response("application/json", b"{}".to_vec());
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE),
            Some(&HeaderValue::from_static("application/json"))
        );
        assert_eq!(
            response.headers().get(header::CONTENT_DISPOSITION),
            Some(&HeaderValue::from_static("attachment"))
        );
        let pdf = asset_response("application/pdf", b"%PDF".to_vec());
        assert_eq!(pdf.headers().get(header::CONTENT_DISPOSITION), None);
    }

    #[test]
    fn an_svg_that_did_not_change_keeps_its_sandbox() {
        let svg = || b"<svg/>".to_vec();
        let first = guarded_asset_response(&HeaderMap::new(), "image/svg+xml", svg());
        let mut request = HeaderMap::new();
        request.insert(header::IF_NONE_MATCH, first.headers()[header::ETAG].clone());
        let again = guarded_asset_response(&request, "image/svg+xml", svg());
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(first.headers(), again.headers());
        assert_eq!(again.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
    }

    #[test]
    fn svg_responses_are_sandboxed_and_forced_to_download_on_navigation() {
        let response = asset_response("image/svg+xml", b"<svg/>".to_vec());
        assert_eq!(
            response.headers().get(header::CONTENT_SECURITY_POLICY),
            Some(&HeaderValue::from_static("sandbox"))
        );
        assert_eq!(
            response.headers().get(header::CONTENT_DISPOSITION),
            Some(&HeaderValue::from_static("attachment"))
        );
    }
}
