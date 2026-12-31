//! HTTP redemption of transfer links (ADR-27, widened by ADR-32).
//!
//! `GET /api/v1/vaults/{vault_id}/transfers/{*path}` downloads one attachment
//! and `POST` on the same path uploads one file, each on the strength of the
//! link's own signed query string rather than an agent key's secret. These routes sit
//! beside the asset and attachment routes instead of inside their guards, so
//! the key and sign-in admission those guards perform is untouched.
//!
//! A link is only as good as the agent key that asked for it and the live
//! configuration that honours it. Every request asks `people` what that key
//! can do now, and re-reads the runtime snapshot: MCP disabled refuses every
//! link, and MCP write mode off refuses every upload link. Once admitted, a download runs
//! through the asset handler under the same byte ceiling and tool budget an
//! MCP-admitted asset read gets, and an upload through the same mutation core
//! the upload route uses, under `HATCHDOOR_MAX_ATTACHMENT_BYTES`. An upload to
//! a `.md` target is a note write, `create_note`'s or `update_note`'s, and
//! answers as one; the multipart part's declared content type plays no part.

use std::sync::Arc;

use axum::extract::{Extension, Multipart, Path, State};
use axum::http::{StatusCode, Uri};
use axum::response::Response;

use crate::app_state::AppState;
use crate::auth::{McpAssetRead, too_many_requests};
use crate::git::WriteOrigin;
use crate::handlers::vault_content::vault_scoped_asset_handler;
use crate::handlers::vault_write::{
    UploadForm, agents_may_write_now, agents_only_read, attachment_outcome_response,
    invalid_input_error, mutation_error_response, note_write_response, read_upload_form,
};
use crate::handlers::vaults::{VaultApiError, internal_error_response, parse_vault_id};
use crate::mcp::limits::RateLimiter;
use crate::people::VaultAccess;
use crate::transfer_link::{LinkRefusal, NoteUploadRule, RedeemedLink, link_path};
use crate::vault_mutation::{VaultMutationCore, is_note_upload_target};
use crate::vault_registry::VaultId;

/// `GET /api/v1/vaults/{vault_id}/transfers/{*path}` — redeem a download link.
pub async fn download_transfer_handler(
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<RateLimiter>>,
    Path((raw_vault_id, path)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    let live = match LiveMcp::bind(&state) {
        Ok(live) => live,
        Err(response) => return *response,
    };
    let Ok(vault_id) = parse_vault_id(&raw_vault_id) else {
        return link_refusal(LinkRefusal::Invalid, None);
    };
    let asked = state
        .transfer_links
        .verify_download(vault_id, &path, uri.query())
        .and_then(|key_id| live.what_it_reaches(&state, &key_id));
    let access = match asked {
        Ok(access) => access,
        Err(refusal) => return link_refusal(refusal, Some(vault_id)),
    };

    // The same budget an MCP-admitted asset read spends (`auth.rs`), against
    // the transport's own limiter, so a link is a cheaper transport and not a
    // second allowance.
    let guard = match access.agent() {
        Some(agent) if live.rate_limits_enabled => {
            match limiter.admit_tool_call(agent.key_id()).await {
                Ok(guard) => Some(guard),
                Err(retry_in) => return too_many_requests(retry_in),
            }
        }
        _ => None,
    };

    let response = vault_scoped_asset_handler(
        State(state),
        Extension(access),
        Some(Extension(McpAssetRead {
            max_bytes: live.max_base64_bytes,
        })),
        Path((raw_vault_id, path)),
        axum::http::HeaderMap::new(),
    )
    .await;
    drop(guard);
    response
}

/// `POST /api/v1/vaults/{vault_id}/transfers/{*path}` — redeem an upload link
/// with the upload route's own multipart form. The form's
/// `target_relative_path` may be left out; when sent, it must name the link's
/// own target.
pub async fn upload_transfer_handler(
    State(state): State<AppState>,
    Path((raw_vault_id, path)): Path<(String, String)>,
    uri: Uri,
    mut multipart: Multipart,
) -> Response {
    let live = match LiveMcp::bind(&state) {
        Ok(live) => live,
        Err(response) => return *response,
    };
    let Ok(vault_id) = parse_vault_id(&raw_vault_id) else {
        return link_refusal(LinkRefusal::Invalid, None);
    };
    if !live.write_enabled {
        return agents_only_read(vault_id);
    }
    // Spent here, before the body is read: a link is good for one attempt.
    let links = &state.transfer_links;
    let kind = if is_note_upload_target(&path) {
        links
            .redeem_note_upload(vault_id, &path, uri.query())
            .map(|redeemed| redeemed.map_rule(RedeemedUpload::Note))
    } else {
        links
            .redeem_upload(vault_id, &path, uri.query())
            .map(|redeemed| redeemed.map_rule(|overwrite| RedeemedUpload::Attachment { overwrite }))
    };
    let RedeemedLink {
        rule: kind,
        key_id,
        client_name,
        commit_summary,
    } = match kind {
        Ok(redeemed) => redeemed,
        Err(refusal) => return link_refusal(refusal, Some(vault_id)),
    };
    let access = match live.what_it_reaches(&state, &key_id) {
        Ok(access) => access,
        Err(refusal) => return link_refusal(refusal, Some(vault_id)),
    };

    let UploadForm {
        target_relative_path,
        file_bytes,
    } = match read_upload_form(&mut multipart, vault_id, live.max_attachment_bytes).await {
        Ok(form) => form,
        Err((status, error)) => return error.respond(status),
    };
    if !agents_may_write_now(&state) {
        return agents_only_read(vault_id);
    }
    // Compared as the link spells it, so the `./` spelling the agent asked
    // for still names the link's own target.
    if let Some(named) = target_relative_path
        && link_path(&named) != path
    {
        return VaultApiError::new(
            LinkRefusal::Invalid.code(),
            format!("This upload link is for '{path}', not '{}'.", named.trim()),
            Some(vault_id),
            false,
        )
        .respond(StatusCode::FORBIDDEN);
    }
    let file_bytes = match file_bytes {
        Some(bytes) if !bytes.is_empty() => bytes,
        _ => {
            let (status, error) = invalid_input_error(vault_id, "file");
            return error.respond(status);
        }
    };

    // The upload is the write of the client that asked for the link, under
    // the summary it gave, exactly as if it had written over MCP (ADR-49,
    // #598).
    let sent_by = access.agent().map(|agent| {
        let person = agent.person().map(|person| person.sign_in_name.clone());
        (
            person.unwrap_or_else(|| "An agent".to_string()),
            agent.key_name().to_string(),
        )
    });
    let core =
        VaultMutationCore::from_state(&state, WriteOrigin::mcp(client_name.as_deref()), access)
            .with_commit_summary(commit_summary);
    let written = match kind {
        RedeemedUpload::Attachment { overwrite } => core
            .import_attachment(
                vault_id,
                &path,
                file_bytes,
                live.max_attachment_bytes,
                overwrite,
            )
            .await
            .map(|outcome| attachment_outcome_response(vault_id, outcome)),
        RedeemedUpload::Note(rule) => {
            let expected_content_hash = match &rule {
                NoteUploadRule::Create => None,
                NoteUploadRule::Replace {
                    expected_content_hash,
                } => Some(expected_content_hash.as_str()),
            };
            core.upload_note(
                vault_id,
                &path,
                file_bytes,
                live.max_attachment_bytes,
                expected_content_hash,
            )
            .await
            .map(|outcome| note_write_response(vault_id, outcome))
        }
    };
    if let (Ok(_), Some((person, key))) = (&written, sent_by) {
        tracing::info!(
            "{person} uploaded '{path}' to the Vault {vault_id} through a transfer link, with \
             the agent key '{key}'."
        );
    }
    written.unwrap_or_else(mutation_error_response)
}

/// What a redeemed upload link writes: an attachment under its overwrite
/// rule, or a note under its create-or-replace rule.
enum RedeemedUpload {
    Attachment { overwrite: bool },
    Note(NoteUploadRule),
}

/// What one redemption binds from the live configuration: the limits it runs
/// under.
struct LiveMcp {
    write_enabled: bool,
    rate_limits_enabled: bool,
    max_base64_bytes: u64,
    max_attachment_bytes: u64,
}

impl LiveMcp {
    /// Refuses every link while MCP is off. A configuration that does not
    /// parse refuses too, rather than letting a malformed snapshot open the
    /// route.
    fn bind(state: &AppState) -> Result<Self, Box<Response>> {
        let mcp = AppState::runtime_mcp_config(&state.runtime_snapshot())
            .map_err(|error| Box::new(internal_error_response(error, None)))?;
        if !mcp.enabled {
            return Err(Box::new(
                VaultApiError::new(
                    "mcp_disabled",
                    "Transfer links are off because MCP is disabled.",
                    None,
                    false,
                )
                .respond(StatusCode::FORBIDDEN),
            ));
        }
        Ok(Self {
            write_enabled: mcp.write_enabled,
            rate_limits_enabled: mcp.rate_limits_enabled,
            max_base64_bytes: mcp.max_base64_bytes,
            max_attachment_bytes: mcp.max_attachment_bytes,
        })
    }

    /// What the agent key that asked for a link reaches now. The link stops
    /// with it (ADR-59 decision 12).
    fn what_it_reaches(&self, state: &AppState, key_id: &str) -> Result<VaultAccess, LinkRefusal> {
        let agent = state.people.agent_with(key_id);
        let agent = agent.ok_or(LinkRefusal::Invalid)?;
        Ok(state.people.vaults_of_agent(&agent, self.write_enabled))
    }
}

fn link_refusal(refusal: LinkRefusal, vault_id: Option<VaultId>) -> Response {
    VaultApiError::new(refusal.code(), refusal.message(), vault_id, false)
        .respond(StatusCode::FORBIDDEN)
}
