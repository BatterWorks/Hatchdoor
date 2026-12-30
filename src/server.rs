//! HTTP server composition: router construction, startup security-posture
//! checks, and the `serve` run loop. Kept in the library (rather than the binary
//! root) so the HTTP surface is reachable from integration tests.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Extension;
use axum::extract::DefaultBodyLimit;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use tokio::task::JoinHandle;
use tower_http::classify::{
    ClassifiedResponse, ClassifyResponse, MakeClassifier, NeverClassifyEos,
    ServerErrorsFailureClass,
};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{error, info, warn};

use crate::app_state::AppState;
use crate::auth::{
    AssetReadTokens, WebOrLiveMcpToken, WebToken, require_local_host_and_origin,
    require_web_or_live_mcp_read_token, require_web_or_live_mcp_token, require_web_token,
};
use crate::cache::{ModelFiles, SqliteCache};
use crate::clock::Clock;
use crate::config::AppConfig;
use crate::embed::{
    Embedder, ExternalEmbedder, ExternalSearchModel, FastembedEmbedder, RuntimeEmbedder,
};
use crate::handlers::{
    MAX_IN_MEMORY_UPLOAD_BYTES, app_docs_page_handler, create_folder_handler, create_vault_handler,
    demo_analytics_handler, demo_read_only_response, disable_vault_handler,
    disconnect_vault_handler, docs_router, download_transfer_handler, edit_vault_handler,
    enable_vault_handler, generate_mcp_token_handler, get_settings_handler, health_handler,
    list_folders_handler, list_vaults_handler, patch_settings_handler,
    publish_recovery_branch_handler, refresh_vault_handler, retry_vault_handler,
    reveal_mcp_token_handler, reveal_web_token_handler, spa_index_handler, spa_not_found_handler,
    spa_note_handler, sync_vault_handler, upload_transfer_handler, vault_collection_events_handler,
    vault_scope_graph_handler, vault_scope_recent_handler, vault_scope_search_handler,
    vault_scope_stats_handler, vault_scope_tree_handler, vault_scoped_archive_note_handler,
    vault_scoped_asset_handler, vault_scoped_create_note_handler, vault_scoped_delete_note_handler,
    vault_scoped_move_note_handler, vault_scoped_move_rename_note_handler,
    vault_scoped_note_download_handler, vault_scoped_note_handler, vault_scoped_note_links_handler,
    vault_scoped_note_saved_queries_handler, vault_scoped_rename_note_handler,
    vault_scoped_resolve_batch_handler, vault_scoped_resolve_handler,
    vault_scoped_stats_detail_handler, vault_scoped_undo_delete_handler,
    vault_scoped_update_note_handler, vault_scoped_upload_attachment_handler,
    vault_scoped_write_capabilities_handler, whats_new_handler,
};
use crate::mcp::{HatchdoorMcpTransport, McpConfig};
use crate::model_setup::{
    CacheIntegrity, GEMMA_REVISION, ModelSetup, NOMIC_REVISION, SelectedModel,
};
use crate::runtime_config::{
    Environment, RuntimeConfig, live_settings_defaults, settings_file_path,
};
use crate::startup::StartupTracker;
use crate::transfer_link::TransferLinks;
use crate::update_check::FetchLatest;
use crate::usage_report::SendReport;
use crate::vault_executor::VaultWorkExecutor;
use crate::vault_migration::prepare_registry;
use crate::vault_registry::{VaultRegistryState, VaultRegistryStore};
use crate::vault_runtime::{VaultCollectionRuntime, VaultRuntime, VaultSource};
#[cfg(test)]
use crate::vault_work::VaultWorkError;
use crate::vault_work::{VaultWorkCoordinator, VaultWorkKind};

/// Hosts that only accept connections from the local machine. Binding to any
/// other address exposes the port to the network.
fn is_loopback_host(host: &str) -> bool {
    matches!(host.trim(), "127.0.0.1" | "::1" | "[::1]" | "localhost")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("install Ctrl-C shutdown signal handler");
    };

    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("install SIGTERM shutdown signal handler");
        tokio::select! {
            () = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }

    #[cfg(not(unix))]
    ctrl_c.await;
}

/// Refuse to serve mutating routes unauthenticated on a public interface. A
/// non-loopback bind with no web token would let anyone on the network
/// create/overwrite/delete vault notes, guarded only by a log line.
///
/// The refusal hands the operator a ready token, but never through the log
/// (ADR-08), where it would outlive the start in container logs and any log
/// shipper (#629). It is saved to [`NEW_WEB_TOKEN_FILE`] in `state_dir`,
/// readable by its owner only, and the message names that file. A file left by
/// an earlier refused start is reused, so a restart loop offers one token.
pub fn check_web_auth_posture(
    host: &str,
    has_web_token: bool,
    demo_mode: bool,
    state_dir: &std::path::Path,
) -> Result<(), String> {
    if demo_mode {
        return Ok(());
    }
    if !is_loopback_host(host) && !has_web_token {
        let next_step = match save_new_web_token(state_dir) {
            Ok(path) => format!(
                "A new token is saved in {path}: add the line in that file to .env, then \
                 restart. With the shipped compose.yaml that file is data/state/{NEW_WEB_TOKEN_FILE} \
                 next to it.",
                path = path.display()
            ),
            Err(error) => format!(
                "Could not save a new token ({error}). Set HATCHDOOR_WEB_BEARER_TOKEN in .env \
                 to a long random value, for example from `openssl rand -hex 32`, then restart."
            ),
        };
        return Err(format!(
            "HOST={host} is non-loopback but HATCHDOOR_WEB_BEARER_TOKEN is unset: refusing to \
             start unauthenticated on a public interface. {next_step} Or bind to 127.0.0.1. \
             For a read-only public demo, set HATCHDOOR_DEMO_MODE=true."
        ));
    }
    Ok(())
}

/// The file a refused start leaves its generated web token in, as one
/// `HATCHDOOR_WEB_BEARER_TOKEN=...` line ready for `.env`.
pub(crate) const NEW_WEB_TOKEN_FILE: &str = "new-web-token.env";

const NEW_WEB_TOKEN_KEY: &str = "HATCHDOOR_WEB_BEARER_TOKEN=";

/// Save a generated web token to `state_dir`, or keep the one an earlier
/// refused start saved there, and return the file's path.
fn save_new_web_token(state_dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let path = state_dir.join(NEW_WEB_TOKEN_FILE);
    if let Ok(existing) = std::fs::read_to_string(&path)
        && existing
            .trim()
            .strip_prefix(NEW_WEB_TOKEN_KEY)
            .is_some_and(|token| !token.trim().is_empty())
    {
        return Ok(path);
    }
    let token = crate::auth::generate_bearer_token()?;
    std::fs::create_dir_all(state_dir)
        .map_err(|error| format!("could not create {}: {error}", state_dir.display()))?;
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("could not replace {}: {error}", path.display())),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&path)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    std::io::Write::write_all(
        &mut file,
        // The leading newline keeps `cat file >> .env` from joining the
        // token onto a last line that lacks one.
        format!("\n{NEW_WEB_TOKEN_KEY}{token}\n").as_bytes(),
    )
    .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok(path)
}

/// Refuse a demo start whose operator has MCP configured. The registry check
/// in [`check_demo_mode_registry_posture`] is the one that refuses Git
/// writeback; the retired `HATCHDOOR_GIT_SYNC_ENABLED` is never read, so a
/// value left in `.env` cannot stop a start (#644).
pub fn check_demo_mode_posture(demo_mode: bool, mcp_enabled: bool) -> Result<(), String> {
    if !demo_mode {
        return Ok(());
    }
    if mcp_enabled {
        return Err(
            "HATCHDOOR_DEMO_MODE=true is incompatible with HATCHDOOR_MCP_ENABLED=true; disable MCP for public demos."
                .to_string(),
        );
    }
    Ok(())
}

/// Name per-Vault settings still set in the environment. Each Vault keeps its
/// own settings in the registry, so an environment value is ignored: the
/// operator's `.env` and Hatchdoor's actual behaviour disagree, and a change
/// made in Settings looks overridden by a line that has no effect.
///
/// `VAULT_PATH` is deliberately absent: Compose sets it on every deployment as
/// the container's Vault mount, the root the folder picker lists.
fn legacy_environment_warning(environment_keys: &[String]) -> Option<String> {
    use crate::config::{LegacyVaultEnvironmentKeyKind, legacy_vault_environment_key_kind};

    let named = |kind| {
        environment_keys
            .iter()
            .map(String::as_str)
            .filter(|key| legacy_vault_environment_key_kind(key) == Some(kind))
            .collect::<Vec<_>>()
    };
    let per_vault = named(LegacyVaultEnvironmentKeyKind::Migrated);
    let retired = named(LegacyVaultEnvironmentKeyKind::Retired);
    if per_vault.is_empty() && retired.is_empty() {
        return None;
    }

    let mut message = String::new();
    if !per_vault.is_empty() {
        message.push_str(&format!(
            "These variables in your .env have no effect, because each Vault keeps its own \
             settings in Hatchdoor: {}. Remove them from your .env, and change a Vault's \
             settings in Settings or with the edit_vault MCP tool.",
            per_vault.join(", ")
        ));
    }
    if !retired.is_empty() {
        if !message.is_empty() {
            message.push(' ');
        }
        message.push_str(&format!(
            "{} no longer does anything: Hatchdoor coalesces writes on its own now. Remove it too.",
            retired.join(", ")
        ));
    }
    Some(message)
}

/// `check_demo_mode_posture` above only inspects the legacy single-vault Git
/// sync of `config.vault_source`; it cannot see the durable Vault registry,
/// which is
/// loaded afterward and then activated by
/// `VaultCollectionRuntime::reconcile_and_reconstruct`. A registry Vault
/// configured for two-way Git sync would otherwise pass startup and later
/// have Git writeback scheduled for it while demo mode is enabled, missing
/// the same fail-fast refusal (#109). Read-only acquisition/pull
/// (`LocalHistory`/`PullOnly`) remains permitted, matching the accepted demo
/// boundary.
pub fn check_demo_mode_registry_posture(
    demo_mode: bool,
    snapshot: &crate::vault_registry::VaultRegistrySnapshot,
) -> Result<(), String> {
    if !demo_mode {
        return Ok(());
    }
    for definition in snapshot.definitions() {
        if !definition.enabled() {
            continue;
        }
        let mode = match definition.source() {
            crate::vault_registry::VaultSource::ExistingGit { mode, .. }
            | crate::vault_registry::VaultSource::ManagedGit { mode, .. } => Some(*mode),
            crate::vault_registry::VaultSource::Local { .. } => None,
        };
        if mode == Some(crate::vault_registry::VaultGitMode::TwoWay) {
            return Err(format!(
                "HATCHDOOR_DEMO_MODE=true is incompatible with Git writeback; Vault {} is \
                 registered with two-way Git mode; disable demo mode or change the Vault to \
                 pull-only/local-history for public demos.",
                definition.vault_id()
            ));
        }
    }
    Ok(())
}

fn initial_model_for_startup(demo_mode: bool, selected: SelectedModel) -> SelectedModel {
    // A public, read-only demo has no person available to accept Gemma's terms.
    // It may use an already-selected model, otherwise use the no-terms Nomic
    // fallback without persisting that choice for a later normal deployment.
    if demo_mode && selected == SelectedModel::TermsRequired {
        SelectedModel::Nomic
    } else {
        selected
    }
}

/// Multipart framing (boundary lines, field headers, the small
/// `target_relative_path` text field) wrapped around the uploaded file. The
/// attachment body limit is the configured max file size plus this slack, so a
/// file right at the advertised cap is not rejected by the framework before the
/// handler's own precise size check runs. Non-attachment routes keep axum's
/// small default limit.
const ATTACHMENT_MULTIPART_OVERHEAD: u64 = 64 * 1024;

pub fn build_router(state: AppState, web_bearer_token: Option<Arc<str>>) -> Router {
    // This is only an outer DoS guard. The upload handler binds the current
    // runtime snapshot and enforces the operator-selected limit precisely.
    let attachment_body_limit = MAX_IN_MEMORY_UPLOAD_BYTES
        .saturating_add(ATTACHMENT_MULTIPART_OVERHEAD)
        .min(usize::MAX as u64) as usize;
    // This is merely the largest process-safe MCP body. The handler validates
    // token/origin, binds its live snapshot, and reapplies the method-aware
    // limit before collecting a request.
    let mcp_body_limit = McpConfig::maximum_request_body_limit();
    // ADR-45: added to each group below before its web-token layer, so the
    // token check runs first.
    let web_activity = axum::middleware::from_fn_with_state(state.clone(), record_web_activity);

    let model_setup = Router::new()
        .route("/api/model/accept-gemma", post(accept_gemma_handler))
        .route("/api/model/decline-gemma", post(decline_gemma_handler))
        .route("/api/model/retry", post(retry_model_setup_handler))
        .layer(web_activity.clone());
    let model_setup = match web_bearer_token.clone() {
        Some(token) => model_setup.layer(axum::middleware::from_fn_with_state(
            WebToken(token),
            require_web_token,
        )),
        None => model_setup,
    };
    let model_setup = model_setup.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        reject_demo_model_setup,
    ));

    // Settings deliberately do not exist in demo mode, rather than existing
    // and refusing writes. They are operator controls, not demo content.
    let settings = if state.demo_mode {
        Router::new()
    } else {
        let settings = Router::new()
            .route(
                "/api/settings",
                get(get_settings_handler).patch(patch_settings_handler),
            )
            .route(
                "/api/settings/web-token/reveal",
                post(reveal_web_token_handler),
            )
            .route(
                "/api/settings/mcp-token/generate",
                post(generate_mcp_token_handler),
            )
            .route(
                "/api/settings/mcp-token/reveal",
                post(reveal_mcp_token_handler),
            )
            .layer(Extension(web_bearer_token.clone()))
            .layer(web_activity.clone());
        match web_bearer_token.clone() {
            Some(token) => settings.layer(axum::middleware::from_fn_with_state(
                WebToken(token),
                require_web_token,
            )),
            None => settings,
        }
    };

    // MCP remains reachable during initial setup. It advertises the full stable
    // tool list; `tools::dispatch` blocks content read/write/search tools
    // until the legacy embedding-model setup is ready, but Vault collection
    // discovery/management tools stay reachable throughout (#103), mirroring
    // `vaults_v1`'s own independence from that legacy readiness signal below.
    // The transport itself is rmcp-owned (ADR-17); the sub-router layers the
    // per-request authorization/body-limit middleware in front of it.
    let mcp_transport = HatchdoorMcpTransport::new(state.clone());
    let mcp = mcp_transport
        .router(&state)
        .layer(DefaultBodyLimit::max(mcp_body_limit));

    // Vault-collection discovery, management, events, exact content reads, and
    // #101's Vault-scoped mutations are deliberately behind no instance-wide
    // readiness middleware: connecting the first Vault and recovering a
    // corrupt registry must stay reachable at zero enabled Vaults. Every
    // operation gates per-request on its own targeted Vault
    // instead (`vault_not_found`/`vault_disabled`/`vault_unavailable`/
    // `capability_unavailable` from `VaultReadCore`/`VaultControlBlock`),
    // which is the per-Vault equivalent this surface needs.
    //
    // #109: this whole group is now mounted in demo mode too — a demo
    // deployment publishes every enabled Vault as a public read-only
    // collection instead of having no working content surface at all
    // (#101's documented gap). Discovery, events, exact reads, contained
    // assets/downloads, resolve/resolve-batch, and one-or-all
    // tree/recent/stats/graph/search stay reachable unauthenticated. Every
    // mutation and Vault-control route (collection management, manual Git
    // sync/retry, Markdown mutations, write-capabilities discovery) is
    // wrapped individually below in `reject_demo_mutation`, which refuses
    // with the shared `403 demo_read_only` error before running — mounted
    // per mutating route/method rather than over this whole group, so a GET
    // read sharing a path with a mutating verb is unaffected.
    let demo_guard = axum::middleware::from_fn_with_state(state.clone(), reject_demo_mutation);
    let vaults_v1 = {
        let vaults_v1 = Router::new()
            .route(
                "/api/v1/vaults",
                get(list_vaults_handler)
                    .merge(post(create_vault_handler).layer(demo_guard.clone())),
            )
            .route(
                "/api/v1/vaults/events",
                get(vault_collection_events_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}",
                patch(edit_vault_handler)
                    .delete(disconnect_vault_handler)
                    .layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/enable",
                post(enable_vault_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/disable",
                post(disable_vault_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/sync",
                post(sync_vault_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/retry",
                post(retry_vault_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/recovery-branch",
                post(publish_recovery_branch_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/refresh",
                post(refresh_vault_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes",
                post(vault_scoped_create_note_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}",
                get(vault_scoped_note_handler).merge(
                    put(vault_scoped_update_note_handler)
                        .delete(vault_scoped_delete_note_handler)
                        .layer(demo_guard.clone()),
                ),
            )
            .route(
                "/api/v1/vaults/{vault_id}/undo-delete",
                post(vault_scoped_undo_delete_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/rename",
                patch(vault_scoped_rename_note_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/move",
                patch(vault_scoped_move_note_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/move-rename",
                patch(vault_scoped_move_rename_note_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/archive",
                patch(vault_scoped_archive_note_handler).layer(demo_guard.clone()),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/links",
                get(vault_scoped_note_links_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/download",
                get(vault_scoped_note_download_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/notes/{slug}/saved-queries",
                get(vault_scoped_note_saved_queries_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/resolve",
                get(vault_scoped_resolve_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/resolve-batch",
                post(vault_scoped_resolve_batch_handler),
            )
            // Grouped with mutation-related routes (not #109's exposed safe-read
            // list) since it is write-capability discovery, not content
            // browsing; gated the same as the mutations it describes.
            .route(
                "/api/v1/vaults/{vault_id}/write-capabilities",
                get(vault_scoped_write_capabilities_handler).layer(demo_guard.clone()),
            )
            // #137: the rich, exact single-Vault statistics report the lean
            // `{vault_id}/stats` collection projection below cannot back. A
            // distinct nested path, not a query flag, keeping the exact/
            // collection route split this group already uses everywhere else.
            .route(
                "/api/v1/vaults/{vault_id}/stats/detail",
                get(vault_scoped_stats_detail_handler),
            )
            // #100: one-or-all collection reads and search. `{vault_id}` here
            // is a Vault-or-`all` scope (parsed by `parse_vault_scope`); the
            // path parameter keeps the name `vault_id` for every route in
            // this group because axum's router requires one consistent
            // parameter name per path position — the segment is a Vault ID in
            // every sibling route above, and `all` is simply the one
            // additional value this group's handlers accept for it.
            .route(
                "/api/v1/vaults/{vault_id}/tree",
                get(vault_scope_tree_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/recent",
                get(vault_scope_recent_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/stats",
                get(vault_scope_stats_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/graph",
                get(vault_scope_graph_handler),
            )
            .route(
                "/api/v1/vaults/{vault_id}/search",
                get(vault_scope_search_handler),
            )
            .layer(web_activity.clone());
        // #109: demo mode publishes every enabled Vault's reads
        // unauthenticated even when this instance also has
        // `HATCHDOOR_WEB_BEARER_TOKEN` configured. Gating the whole group
        // behind `require_web_token` here would intercept an unauthenticated
        // demo request with a bare `401` before the mutation-specific
        // `demo_guard` (`reject_demo_mutation`) already layered on individual
        // routes above ever runs, which must be the one to answer mutations
        // with the stable `403 demo_read_only` refusal.
        match web_bearer_token.clone() {
            Some(token) if !state.demo_mode => vaults_v1.layer(
                axum::middleware::from_fn_with_state(WebToken(token), require_web_token),
            ),
            Some(_) | None => vaults_v1,
        }
    };

    // Vault-scoped asset reads sit outside `vaults_v1`'s web-token-only auth for
    // the same reason the upload route below does, in the opposite direction:
    // `get_attachment`'s default response is a `download_url` pointing here
    // (#176), and an MCP client holding only the MCP bearer token could not
    // fetch it while this route accepted the web token alone. Read-only MCP
    // already exposes the same bytes through `encoding: "base64"`, so accepting
    // the MCP credential here widens no capability. The web token still works,
    // including as an `access_token` query parameter, which is how the browser's
    // `<img>` tags and download navigations reach it.
    let vault_assets = Router::new().route(
        "/api/v1/vaults/{vault_id}/assets/{*path}",
        get(vault_scoped_asset_handler),
    );
    // Gated on exactly the condition `vaults_v1` uses above, and for the same
    // two reasons: a deployment with no web token configured serves this route
    // openly (enabling MCP must not suddenly demand a credential the browser
    // has never had), and #109's demo mode publishes reads unauthenticated,
    // with asset visibility decided by the handler's own layer rules rather
    // than by this token check.
    let vault_assets = match web_bearer_token.clone() {
        Some(token) if !state.demo_mode => {
            vault_assets.layer(axum::middleware::from_fn_with_state(
                AssetReadTokens {
                    web: token,
                    runtime_config: state.runtime_config.clone(),
                    limiter: mcp_transport.limiter(),
                },
                require_web_or_live_mcp_read_token,
            ))
        }
        Some(_) | None => vault_assets,
    };

    // Vault-scoped attachment upload sits outside `vaults_v1`'s web-token-only
    // auth, mirroring the legacy `/api/attachment` route it replaces: an MCP
    // agent that already holds the MCP bearer token can use it directly,
    // without provisioning the separate web token just for this one route. It
    // still accepts the web token too, since the web UI's paste-to-upload flow
    // hits the same endpoint. #109: mounted in demo mode too, like the rest of
    // this router, but gated by `reject_demo_mutation` since it is a content
    // mutation.
    let vault_attachment = Router::new().route(
        "/api/v1/vaults/{vault_id}/attachments",
        post(vault_scoped_upload_attachment_handler)
            .layer(DefaultBodyLimit::max(attachment_body_limit))
            .layer(demo_guard.clone()),
    );
    // #109: same reasoning as `vaults_v1` above. This route is a content
    // mutation, so demo mode must answer with `403 demo_read_only` from the
    // route's own `demo_guard` layer rather than a bare `401` from the token
    // gate that would otherwise wrap the whole subrouter first.
    let vault_attachment = if state.demo_mode {
        vault_attachment
    } else {
        vault_attachment.layer(axum::middleware::from_fn_with_state(
            WebOrLiveMcpToken {
                web: web_bearer_token.clone(),
                runtime_config: state.runtime_config.clone(),
            },
            require_web_or_live_mcp_token,
        ))
    };

    // Transfer links (ADR-27): an agent that holds neither the MCP token nor
    // the server's address downloads or uploads one file through a link an
    // MCP call minted. Deliberately outside both guards above: the link's own
    // signature is the credential, and the bearer and web-token admission
    // those guards perform must not change. The handlers re-read the live
    // configuration per request and share the transport's limiter, so a
    // download spends the same budget an MCP-admitted asset read does.
    let transfers = Router::new()
        .route(
            "/api/v1/vaults/{vault_id}/transfers/{*path}",
            get(download_transfer_handler).merge(
                post(upload_transfer_handler)
                    .layer(DefaultBodyLimit::max(attachment_body_limit))
                    .layer(demo_guard.clone()),
            ),
        )
        .layer(Extension(mcp_transport.limiter()));

    // ADR-41: the folders under the Vault mount, for the folder picker, and
    // ADR-44: the one new, empty folder a person may make there. An operator
    // surface, so demo mode refuses both with `demo_read_only` before the
    // token check could answer, and otherwise they sit behind the web token
    // like the rest of the API.
    let folders = Router::new()
        .route(
            "/api/v1/folders",
            get(list_folders_handler).post(create_folder_handler),
        )
        .layer(web_activity.clone());
    let folders = match web_bearer_token.clone() {
        _ if state.demo_mode => folders.layer(demo_guard.clone()),
        Some(token) => folders.layer(axum::middleware::from_fn_with_state(
            WebToken(token),
            require_web_token,
        )),
        None => folders,
    };

    // ADR-55: what a demo counts its visits with. The address exists in demo
    // mode only, so a regular install answers it like any unknown API path.
    let demo_analytics = if state.demo_mode {
        Router::new().route("/api/v1/demo/analytics", get(demo_analytics_handler))
    } else {
        Router::new()
    };

    // ADR-42: the version record and the release highlights up to the
    // running version. The answer names the running version, so it sits
    // behind the web token, and demo mode refuses it like the folder listing
    // (ADR-38 decision 6). The manual's private pages, What's new among them,
    // share that guard at an app address for Help (#582): with no web token
    // configured the public `/docs/` addresses never serve them.
    let version_routes = Router::new()
        .route("/api/v1/whats-new", get(whats_new_handler))
        .route("/api/v1/docs/{*path}", get(app_docs_page_handler))
        .layer(web_activity);
    let version_routes = match web_bearer_token.clone() {
        _ if state.demo_mode => version_routes.layer(demo_guard.clone()),
        Some(token) => version_routes.layer(axum::middleware::from_fn_with_state(
            WebToken(token),
            require_web_token,
        )),
        None => version_routes,
    };

    // ADR-38: the bundled manual as public plain Markdown and `llms.txt`.
    // Outside every auth layer and mounted in demo mode too, like `/health`;
    // the web token only decides whether private pages are served.
    let docs = docs_router(web_bearer_token.clone());
    // #629: with no web token (a loopback bind, ADR-07) the Host and Origin
    // checks are all that keep other websites out. `/mcp` is merged after this
    // layer: it requires its own token and keeps its own Origin check (ADR-09).
    let tokenless = web_bearer_token.is_none() && !state.demo_mode;

    let web = Router::new()
        .route("/health", get(health_handler))
        .route(READINESS_PATH, get(readiness_handler))
        .route("/api/startup-status", get(startup_status_handler))
        .merge(docs)
        .merge(model_setup)
        .merge(settings)
        .merge(vaults_v1)
        .merge(vault_assets)
        .merge(vault_attachment)
        .merge(transfers)
        .merge(folders)
        .merge(version_routes)
        .merge(demo_analytics)
        .route("/", get(spa_index_handler))
        // Canonical Vault-qualified browser Note URL (issue #62): unambiguous
        // when multiple Vaults contain the same slug. The legacy slug-only
        // `/n/{slug}` route is retired in #101 along with the rest of the
        // unscoped API — frontend consumption of this route is #67.
        .route("/v/{vault_id}/n/{slug}", get(spa_note_handler))
        .route("/stats", get(spa_index_handler))
        .route("/graph", get(spa_index_handler))
        .route("/settings", get(spa_index_handler))
        .route_service(
            "/manifest.webmanifest",
            ServeFile::new("frontend/dist/manifest.webmanifest"),
        )
        .route_service(
            "/registerSW.js",
            ServeFile::new("frontend/dist/registerSW.js"),
        )
        .route_service("/sw.js", ServeFile::new("frontend/dist/sw.js"))
        .nest_service("/assets", ServeDir::new("frontend/dist/assets"))
        // An address no route or built file matches still loads the app, which
        // renders its own not-found state (#302); the reserved prefixes keep a
        // bare 404.
        .fallback_service(
            ServeDir::new("frontend/dist")
                .fallback(get(spa_not_found_handler).with_state(state.clone())),
        );
    // Can go once a rule reads the caller's address and shows it in an answer.
    #[cfg(test)]
    let web = web.route(
        test_instance::CALLER_ADDRESS_PATH,
        get(test_instance::caller_address),
    );
    let web = if tokenless {
        web.layer(axum::middleware::from_fn_with_state(
            state.runtime_config.clone(),
            require_local_host_and_origin,
        ))
    } else {
        web
    };

    web.merge(mcp)
        .layer(axum::middleware::from_fn(refuse_framing))
        .layer(
            TraceLayer::new(MakeFailureClassifier)
                // Custom span so the URI logged never contains the raw web token
                // that `<img>`/download URLs may carry as ?access_token=..., nor
                // a transfer link's ?signature=...
                .make_span_with(|request: &axum::http::Request<axum::body::Body>| {
                    tracing::info_span!(
                        "request",
                        method = %request.method(),
                        uri = %traced_uri(request.uri()),
                        version = ?request.version(),
                    )
                })
                .on_response(DefaultOnResponse::new().include_headers(false)),
        )
        .with_state(state)
}

const READINESS_PATH: &str = "/ready";

const FRAME_ANCESTORS_NONE: &str = "frame-ancestors 'none'";

/// #702: tells the browser never to show any response inside a frame, another
/// site's or Hatchdoor's own, so a hidden frame cannot trick a click
/// (clickjacking). The app frames nothing of its own: PDFs draw on a canvas,
/// Mermaid renders inline. Layered over
/// every route, `/mcp` and the fallback included. A response that already
/// sets a policy, such as an SVG asset's `sandbox`, keeps it and gains
/// `frame-ancestors 'none'`; no other directive is added.
async fn refuse_framing(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    let policy = match headers.get(header::CONTENT_SECURITY_POLICY) {
        Some(existing) if !existing.is_empty() => {
            let mut combined = existing.as_bytes().to_vec();
            combined.extend_from_slice(b"; ");
            combined.extend_from_slice(FRAME_ANCESTORS_NONE.as_bytes());
            // Cannot fail: a valid header value followed by ASCII is still one.
            HeaderValue::from_bytes(&combined)
                .unwrap_or_else(|_| HeaderValue::from_static(FRAME_ANCESTORS_NONE))
        }
        _ => HeaderValue::from_static(FRAME_ANCESTORS_NONE),
    };
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    response
}

/// Which responses the trace layer logs as failed, at `ERROR`: every 5xx
/// except the readiness probe's `503`. An installing agent polls `/ready`
/// until it answers `200`, so that answer is expected during startup (#472).
#[derive(Clone, Copy)]
struct MakeFailureClassifier;

impl MakeClassifier for MakeFailureClassifier {
    type Classifier = FailureClassifier;
    type FailureClass = ServerErrorsFailureClass;
    type ClassifyEos = NeverClassifyEos<ServerErrorsFailureClass>;

    fn make_classifier<B>(&self, request: &axum::http::Request<B>) -> Self::Classifier {
        FailureClassifier {
            readiness_probe: request.uri().path() == READINESS_PATH,
        }
    }
}

#[derive(Clone, Copy)]
struct FailureClassifier {
    readiness_probe: bool,
}

impl ClassifyResponse for FailureClassifier {
    type FailureClass = ServerErrorsFailureClass;
    type ClassifyEos = NeverClassifyEos<ServerErrorsFailureClass>;

    fn classify_response<B>(
        self,
        response: &axum::http::Response<B>,
    ) -> ClassifiedResponse<Self::FailureClass, Self::ClassifyEos> {
        let status = response.status();
        let expected = self.readiness_probe && status == StatusCode::SERVICE_UNAVAILABLE;
        if status.is_server_error() && !expected {
            ClassifiedResponse::Ready(Err(ServerErrorsFailureClass::StatusCode(status)))
        } else {
            ClassifiedResponse::Ready(Ok(()))
        }
    }

    fn classify_error<E>(self, error: &E) -> Self::FailureClass
    where
        E: std::fmt::Display + 'static,
    {
        ServerErrorsFailureClass::Error(error.to_string())
    }
}

/// The request URI as the trace span records it: the path, and the query with
/// every credential redacted (`auth::redact_query_token`), so neither the web
/// token's `access_token` nor a transfer link's `signature` reaches a log.
fn traced_uri(uri: &axum::http::Uri) -> String {
    match uri.query() {
        Some(query) => format!("{}?{}", uri.path(), crate::auth::redact_query_token(query)),
        None => uri.path().to_string(),
    }
}

async fn startup_status_handler(State(state): State<AppState>) -> Response {
    let mut response = Json(state.startup.status()).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn readiness_handler(State(state): State<AppState>) -> Response {
    if state.startup.collection_indexes_ready() {
        (StatusCode::OK, "ready").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready").into_response()
    }
}

async fn accept_gemma_handler(State(state): State<AppState>) -> Response {
    match select_model_and_start(state, SelectedModel::Gemma) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(ModelChoiceError::AlreadyActive) => model_setup_conflict(),
        Err(ModelChoiceError::Persist(error)) => model_setup_error(error),
    }
}

async fn decline_gemma_handler(State(state): State<AppState>) -> Response {
    match select_model_and_start(state, SelectedModel::Nomic) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(ModelChoiceError::AlreadyActive) => model_setup_conflict(),
        Err(ModelChoiceError::Persist(error)) => model_setup_error(error),
    }
}

async fn retry_model_setup_handler(State(state): State<AppState>) -> Response {
    // The model comes from the environment, and its start never gives up.
    if state.model_setup.external().is_some() {
        return model_setup_conflict();
    }
    match state.model_setup.selected() {
        selected @ (SelectedModel::Gemma | SelectedModel::Nomic) => {
            if spawn_model_startup(state, selected) {
                StatusCode::ACCEPTED.into_response()
            } else {
                model_setup_conflict()
            }
        }
        SelectedModel::TermsRequired => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "Gemma terms must be accepted or declined first." })),
        )
            .into_response(),
    }
}

fn model_setup_error(error: String) -> Response {
    error!("Model setup error: {error}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": "Model setup could not be started." })),
    )
        .into_response()
}

fn model_setup_conflict() -> Response {
    (
        StatusCode::CONFLICT,
        Json(serde_json::json!({
            "error": "The running search model cannot be changed until Hatchdoor restarts."
        })),
    )
        .into_response()
}

/// The only failures that can occur before the background model lifecycle is
/// spawned. Kept crate-visible so the MCP setup tools can report the same
/// persisted-choice/activation outcome as the HTTP setup endpoints.
pub(crate) enum ModelChoiceError {
    AlreadyActive,
    Persist(String),
}

/// Persist a first-run model choice only after claiming the one model setup
/// lifecycle. Both HTTP and MCP choices must use this function: a loser must
/// leave `selection.json` untouched because the winning lifecycle owns the
/// runtime embedder and ensuing index rebuild.
pub(crate) fn select_model_and_start(
    state: AppState,
    selected: SelectedModel,
) -> Result<(), ModelChoiceError> {
    // An external search model named in the environment is the running
    // model for the life of the process (ADR-56); the claim alone would
    // let a choice replace it once startup has settled.
    if state.model_setup.external().is_some() || !claim_model_setup(&state) {
        return Err(ModelChoiceError::AlreadyActive);
    }

    let persist = match selected {
        SelectedModel::Gemma => state.model_setup.accept_gemma(),
        SelectedModel::Nomic => state.model_setup.decline_gemma(),
        SelectedModel::TermsRequired => Err("model terms have not been accepted".to_string()),
    };
    if let Err(error) = persist {
        state.model_setup_started.store(false, Ordering::Release);
        return Err(ModelChoiceError::Persist(error));
    }

    spawn_claimed_model_startup(state, selected);
    Ok(())
}

/// Claim the sole model-setup lifecycle before a choice is persisted. This
/// makes choice persistence and runtime activation one serialized operation.
fn claim_model_setup(state: &AppState) -> bool {
    state
        .model_setup_started
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

pub(crate) fn spawn_model_startup(state: AppState, selected: SelectedModel) -> bool {
    if state.model_setup.external().is_some() || !claim_model_setup(&state) {
        return false;
    }
    spawn_claimed_model_startup(state, selected);
    true
}

/// The name the startup status gives the model being downloaded or loaded.
fn startup_model_name(selected: SelectedModel) -> &'static str {
    selected.id().unwrap_or("search model")
}

fn spawn_claimed_model_startup(state: AppState, selected: SelectedModel) {
    let tracker = state.startup.clone();
    let model_name = startup_model_name(selected);
    tracker.set_downloading(model_name, None, None);
    info!(
        model = model_name,
        "Downloading and loading startup embedding model"
    );

    tokio::spawn(async move {
        let model_dir = state.model_setup.model_cache_dir(selected);
        let runtime = state.runtime_embedder.clone();
        let sqlite = state.startup_sqlite.clone();
        let model_setup = state.model_setup.clone();
        let download_tracker = tracker.clone();
        let load_result = tokio::task::spawn_blocking(move || -> Result<(), SetupFailure> {
            // A cache that already matches the shipped digests needs no
            // download, and was just checked, so it is not hashed twice
            // before its load (#643).
            let mut cache_checked = model_setup
                .prepare_download(selected)
                .map_err(SetupFailure::Other)?
                == CacheIntegrity::Valid;
            for attempt in 0..=1 {
                // A stopped download fails setup at once: the network, not
                // the cache, is what went wrong, and its partial files are
                // kept for the next attempt to resume (#642).
                if !cache_checked {
                    fetch_model_files(&model_setup, selected, &download_tracker)?;
                }
                download_tracker.set_model_loading(model_name);
                // The load covers checking the downloaded files' digests,
                // which reads every model file and is as slow as the load
                // itself on a slow share.
                let loaded = log_model_load(
                    selected,
                    MODEL_STILL_LOADING_EVERY,
                    || -> Result<Arc<dyn Embedder>, String> {
                        if !cache_checked {
                            model_setup.verify_download(selected)?;
                        }
                        model_setup.point_main_at_pinned_revision(selected)?;
                        let embedder: Arc<dyn Embedder> = match selected {
                            SelectedModel::Gemma => {
                                Arc::new(FastembedEmbedder::embedding_gemma_300m_q4_from(
                                    &model_setup.snapshot_dir(selected)?,
                                    GEMMA_REVISION,
                                )?)
                            }
                            SelectedModel::Nomic => Arc::new(FastembedEmbedder::nomic_v1_5_in(
                                model_dir.clone(),
                                NOMIC_REVISION,
                            )?),
                            SelectedModel::TermsRequired => {
                                return Err("model terms have not been accepted".to_string());
                            }
                        };
                        Ok(embedder)
                    },
                );
                match loaded {
                    Ok(embedder) => {
                        // Before the model is installed, so no search reaches
                        // a cache still waiting for its migration (ADR-50).
                        // An Index turn retries the model check on failure, but
                        // without the step that keeps an index from before #643.
                        // A change of model files at this start, or at one
                        // that stopped before this check, decides whether an
                        // index built before #643 is kept (#693).
                        let files = if model_setup.files_changed_since_index(selected) {
                            ModelFiles::Fetched
                        } else {
                            ModelFiles::AlreadyPinned
                        };
                        match sqlite.prepare_for_embedder(embedder.as_ref(), files) {
                            Ok(()) => {
                                if let Err(error) = model_setup.files_reached_index(selected) {
                                    warn!("{error}");
                                }
                            }
                            Err(error) => {
                                warn!("Could not prepare the search cache for the model: {error}");
                            }
                        }
                        runtime.set(embedder, selected == SelectedModel::Gemma);
                        return Ok(());
                    }
                    Err(error) if attempt == 0 => {
                        warn!(
                            model = model_name,
                            "Model setup attempt failed; retrying once: {error}"
                        );
                        model_setup
                            .reset_download_cache(selected)
                            .map_err(SetupFailure::Other)?;
                        cache_checked = false;
                        download_tracker.set_downloading(model_name, None, None);
                    }
                    Err(error) => return Err(SetupFailure::Other(error)),
                }
            }
            unreachable!("the retry loop always returns")
        })
        .await;

        match load_result {
            Ok(Ok(())) => {
                finish_model_setup(&state);
                learn_close_match(&state);
            }
            Ok(Err(failure)) => {
                record_model_setup_failure(&state, &failure);
                error!(model = model_name, "Model download/load failed: {failure}");
            }
            Err(error) => {
                state.model_setup_started.store(false, Ordering::Release);
                tracker.set_model_setup_failed();
                error!(model = model_name, "Model setup task failed: {error}");
            }
        }
    });
}

/// Let the freshly loaded model learn what meaningless text looks like to it,
/// so search can say when nothing is a close match (#846). In the background:
/// it takes a second or more, and search answers without it meanwhile.
fn learn_close_match(state: &AppState) {
    let cache = state.startup_sqlite.clone();
    let embedder = state.embedder.clone();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = cache.close_match.learn(embedder.as_ref()) {
            warn!("Search cannot say when nothing is a close match until a restart: {error}");
        }
    });
}

/// How long the external start waits between attempts to reach a server
/// that has not answered (ADR-56).
const EXTERNAL_CONNECT_RETRY_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a later start waits for the external search model's server to
/// confirm the dimension the index was built with, before it starts on the
/// stored one without the server.
const EXTERNAL_LATER_START_CHECK: std::time::Duration = std::time::Duration::from_secs(5);

/// Start the external search model the operator named (ADR-56) in place of
/// a built-in one: no licence gate and no download. A Gemma choice or a
/// retry is refused while one is named (`select_model_and_start`,
/// `spawn_model_startup`), so nothing replaces it.
fn spawn_external_model_startup(state: AppState) {
    let Some(model) = state.model_setup.external().cloned() else {
        return;
    };
    if !claim_model_setup(&state) {
        return;
    }
    state.startup.set_connecting();
    tokio::spawn(async move {
        let Some(embedder) = connect_external_search_model(
            state.startup_sqlite.clone(),
            model,
            state.startup.clone(),
            EXTERNAL_CONNECT_RETRY_EVERY,
            EXTERNAL_LATER_START_CHECK,
            state.shutdown.clone(),
        )
        .await
        else {
            return;
        };
        install_external_search_model(&state, embedder).await;
        finish_model_setup(&state);
    });
}

/// The external search model, ready to embed. A cache whose stored identity
/// is this model's gives its dimension: the server is asked once, for up to
/// `later_start_check`, whether the model still has it (a new dimension then
/// rebuilds the index), and without an answer the start goes on with the
/// stored one, so browsing and keyword search work while the server is
/// down. Otherwise the server is asked every `retry_every` until it answers,
/// while the setup screen waits. `None` when the process shuts down first.
async fn connect_external_search_model(
    sqlite: Arc<SqliteCache>,
    model: ExternalSearchModel,
    tracker: StartupTracker,
    retry_every: std::time::Duration,
    later_start_check: std::time::Duration,
    shutdown: crate::app_state::ShutdownSignal,
) -> Option<Arc<ExternalEmbedder>> {
    let stored = tokio::task::spawn_blocking(move || sqlite.stored_embedder_identity())
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    if let Some(dimension) = stored
        .as_deref()
        .and_then(|stored| model.dimension_from_identity(stored))
    {
        let attempt = model.clone();
        let checked = tokio::task::spawn_blocking(move || {
            ExternalEmbedder::connect_within(attempt, later_start_check)
        })
        .await;
        return Some(Arc::new(match checked {
            Ok(Ok(embedder)) => {
                if embedder.embedding_dim() != dimension {
                    warn!(
                        model = model.name(),
                        address = model.url(),
                        old = dimension,
                        new = embedder.embedding_dim(),
                        "External search model now answers with another vector size; the index \
                         is rebuilt"
                    );
                }
                embedder
            }
            Ok(Err(error)) => {
                warn!("{error}");
                info!(
                    model = model.name(),
                    address = model.url(),
                    dimension,
                    "External search model matches the index; starting without its server"
                );
                ExternalEmbedder::with_dimension(model, dimension)
            }
            Err(error) => {
                warn!("External search model check failed: {error}");
                ExternalEmbedder::with_dimension(model, dimension)
            }
        }));
    }
    loop {
        let attempt = model.clone();
        match tokio::task::spawn_blocking(move || ExternalEmbedder::connect(attempt)).await {
            Ok(Ok(embedder)) => {
                info!(
                    model = model.name(),
                    address = model.url(),
                    dimension = embedder.embedding_dim(),
                    "External search model answered"
                );
                return Some(Arc::new(embedder));
            }
            Ok(Err(error)) => {
                warn!(
                    retry_seconds = retry_every.as_secs().max(1),
                    "{error} Hatchdoor tries again."
                );
                tracker.set_connect_waiting(error);
            }
            Err(error) => warn!("External search model check failed: {error}"),
        }
        tokio::select! {
            () = shutdown.wait() => return None,
            () = tokio::time::sleep(retry_every) => {}
        }
    }
}

/// Run the model check against the external search model, which wipes an
/// index built by another model, then install it.
async fn install_external_search_model(state: &AppState, embedder: Arc<ExternalEmbedder>) {
    let sqlite = state.startup_sqlite.clone();
    let prepared = embedder.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) =
            sqlite.prepare_for_embedder(prepared.as_ref(), ModelFiles::AlreadyPinned)
        {
            warn!("Could not prepare the search cache for the model: {error}");
        }
    })
    .await;
    state.runtime_embedder.set_external(embedder);
}

/// Publish a failed setup run and release the setup claim, so the next
/// accept, decline or retry is taken without a restart. A stopped download
/// says so in the status message (#642).
fn record_model_setup_failure(state: &AppState, failure: &SetupFailure) {
    state.model_setup_started.store(false, Ordering::Release);
    match failure {
        SetupFailure::Download(fetch) => match fetch.status_message() {
            Some(message) => state.startup.set_model_setup_failed_with(message),
            None => state.startup.set_model_setup_failed(),
        },
        SetupFailure::Other(_) => state.startup.set_model_setup_failed(),
    }
}

/// Why one model setup run failed.
enum SetupFailure {
    /// The supervised download did not complete; the next run resumes it.
    Download(crate::model_setup::FetchFailure),
    Other(String),
}

impl std::fmt::Display for SetupFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Download(failure) => write!(f, "{failure}"),
            Self::Other(error) => f.write_str(error),
        }
    }
}

/// How often a running download logs how far it has got, so the log shows
/// a download moving rather than nothing at all.
const MODEL_DOWNLOAD_LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Download the selected model's files in a child process that is stopped
/// when the download stops moving (#642), reporting progress to the startup
/// status as it arrives.
fn fetch_model_files(
    model_setup: &ModelSetup,
    selected: SelectedModel,
    tracker: &StartupTracker,
) -> Result<(), SetupFailure> {
    let model_name = startup_model_name(selected);
    let command = model_setup
        .fetch_command(selected)
        .map_err(SetupFailure::Other)?;
    let last_log = std::sync::Mutex::new(std::time::Instant::now());
    crate::model_setup::run_supervised_fetch(
        command,
        crate::model_setup::FetchLimits::default(),
        &|downloaded, total| {
            tracker.set_downloading(model_name, Some(downloaded), Some(total));
            let mut last = last_log
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.elapsed() >= MODEL_DOWNLOAD_LOG_EVERY {
                *last = std::time::Instant::now();
                info!(
                    model = model_name,
                    downloaded_mb = downloaded / (1024 * 1024),
                    file_mb = total / (1024 * 1024),
                    "Search model is still downloading"
                );
            }
        },
    )
    .map_err(SetupFailure::Download)
}

/// How often a load that has not finished says so. A load takes seconds on a
/// local disk and can take many minutes on a slow share (#469), where silence
/// reads as a hang.
const MODEL_STILL_LOADING_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Run one model load with a log line when it starts, one every
/// `still_loading_every` while it runs, and one with the duration when it
/// succeeds. `still_loading_every` is a parameter so a test need not wait. A failed load is left to the caller, which logs the error.
fn log_model_load<T>(
    selected: SelectedModel,
    still_loading_every: std::time::Duration,
    load: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let model_name = startup_model_name(selected);
    info!(model = model_name, "Search model downloaded, loading it");
    let started = std::time::Instant::now();
    let elapsed = || format!("{:.1}s", started.elapsed().as_secs_f64());
    // The reporting thread starts with no subscriber of its own when the
    // caller set one per thread, so it is carried across.
    let dispatch = tracing::dispatcher::get_default(tracing::Dispatch::clone);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let loaded = std::thread::scope(|scope| {
        let (dispatch, elapsed) = (&dispatch, &elapsed);
        scope.spawn(move || {
            let _dispatch = tracing::dispatcher::set_default(dispatch);
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                done_rx.recv_timeout(still_loading_every)
            {
                info!(
                    model = model_name,
                    elapsed = elapsed(),
                    "Search model is still loading"
                );
            }
        });
        // Owned by this closure so that a panicking load still drops it and
        // lets the reporting thread end.
        let _done = done_tx;
        load()
    });
    if loaded.is_ok() {
        info!(
            model = model_name,
            elapsed = elapsed(),
            "Search model loaded"
        );
    }
    loaded
}

/// What a loaded search model hands over to: the Vault collection's indexing,
/// and startup readiness when nothing is left to index.
fn finish_model_setup(state: &AppState) {
    // Lifecycle reconstruction may have queued Index work before the shared
    // embedder finished loading. Re-request every active Vault through the
    // same coalescing FIFO now that its candidate snapshots can be built.
    for vault_id in state.vaults.active_vault_ids() {
        state.vault_work.request(vault_id, VaultWorkKind::Index);
    }
    // The Vault collection owns indexing now. Its Index turn publishes a
    // structure-only generation before embedding, so browsing becomes
    // available without a second, legacy single-Vault build contending for
    // the same SQLite writer.
    state.startup.set_scanning();
    // With no active Vault no Index turn follows to settle startup, so it is
    // asked here (#453).
    crate::vault_executor::settle_startup(
        &state.startup,
        &state.vaults,
        &state.vault_registry,
        &state.model_setup_started,
    );
}

async fn reject_demo_model_setup(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if state.demo_mode {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// Demo mode (#109) publishes the whole enabled Vault collection as public
/// read-only: every content mutation and Vault-control route stays mounted
/// and reachable — unlike settings/setup, which stay absent (`404`) as
/// operator-only surfaces — but refuses with the structured `403
/// demo_read_only` error before any state changes. Applied per mutating
/// route/method in `build_router` so a GET read sharing a path with a
/// mutating verb (e.g. `POST /api/v1/vaults`, `PUT
/// .../notes/{slug}`) is unaffected.
async fn reject_demo_mutation(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if state.demo_mode {
        return demo_read_only_response();
    }
    next.run(request).await
}

/// ADR-45: note that a web request arrived, for the usage report's
/// `web_active_7d`. Layered inside the web-token check of each route group
/// that check protects, so it sees a request only once it has been let in,
/// and sees it just the same on an install with no token. It keeps the day
/// and nothing about the request, and does nothing while the report is off.
async fn record_web_activity(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let usage_report = state.usage_report;
    if usage_report.observe_web_request(state.clock.now()) {
        tokio::task::spawn_blocking(move || usage_report.save());
    }
    next.run(request).await
}

/// An install counts as existing when a Vault registry or stored settings are
/// already on disk; with neither, this is a fresh install. Read before startup
/// can write a registry (ADR-40 decision 6).
fn is_existing_install(registry_path: &std::path::Path, settings_path: &std::path::Path) -> bool {
    registry_path.exists() || settings_path.exists()
}

/// Record this start in the instance state and return the version record.
fn record_instance_start(
    store: &crate::instance_state::InstanceStateStore,
    existing_install: bool,
) -> crate::instance_state::VersionRecord {
    let record = store.record_start(&crate::config::version_string(), existing_install);
    info!(
        current = %record.current,
        previous = record.previous.as_deref().unwrap_or("none"),
        fresh_install = record.fresh_install.as_deref().unwrap_or("no"),
        "Instance version record"
    );
    record
}

/// What an instance starts from.
pub struct InstanceStart {
    /// Its environment variables: every setting, where its state folder is
    /// included. Two are still read from the process itself: `TZ`, which
    /// dates a saved query's `today()`, and `HF_ENDPOINT`, by the child that
    /// downloads a model.
    pub environment: BTreeMap<String, String>,
    /// The folder its search models live in.
    pub models_dir: std::path::PathBuf,
    /// The moment, for the rules `clock.rs` names.
    pub clock: Clock,
    /// Asks for the latest release, when the update check is on (ADR-39).
    pub fetch_latest: FetchLatest,
    /// Sends the usage report, when it is on (ADR-45).
    pub send_report: SendReport,
}

impl InstanceStart {
    /// The instance this process runs: its environment, the deployed models
    /// folder, the system clock and the real outside addresses.
    pub fn from_process() -> Self {
        Self {
            environment: std::env::vars().collect(),
            models_dir: ModelSetup::default_models_dir(),
            clock: Clock::default(),
            fetch_latest: crate::update_check::github_latest_release(),
            send_report: crate::usage_report::collector(),
        }
    }
}

/// A start Hatchdoor refused. The log already says why, in the same words.
#[derive(Debug)]
pub struct StartRefused {
    pub reason: String,
}

/// Log why a start is refused.
fn refuse_start(reason: String) -> StartRefused {
    error!("{reason}");
    StartRefused { reason }
}

/// An instance [`start_instance`] started: its state folder is prepared, its
/// background work runs and its port is bound. It answers requests on that
/// port once [`RunningInstance::serve`] runs.
pub struct RunningInstance {
    state: AppState,
    app: Router,
    listener: tokio::net::TcpListener,
    /// Ends by itself once the instance stops.
    cache_recovery_task: JoinHandle<()>,
    /// Ends by itself once the instance stops and its last turn is done.
    dispatch_task: JoinHandle<()>,
    /// Stopped once the instance has: timers and listeners with nothing left
    /// to do.
    background_tasks: Vec<JoinHandle<()>>,
}

/// Start stopping an instance: no new background work, and
/// [`RunningInstance::serve`] returns once open requests are answered.
fn begin_shutdown(state: &AppState) {
    state.vault_work.shutdown();
    state.shutdown.trigger();
}

/// Run the instance this process was started for until it is told to stop.
pub async fn run_server() {
    let Ok(instance) = start_instance(InstanceStart::from_process()).await else {
        std::process::exit(1);
    };
    let shutdown_task = tokio::spawn({
        let state = instance.state.clone();
        async move {
            shutdown_signal().await;
            begin_shutdown(&state);
        }
    });
    if let Err(e) = instance.serve().await {
        error!("Server error: {e}");
        std::process::exit(1);
    }
    if let Err(error) = shutdown_task.await {
        error!(%error, "Server shutdown task exited unexpectedly");
    }
}

/// Start an instance from `start`. A refusal is logged, and leaves on disk
/// what the steps before it had written.
pub async fn start_instance(start: InstanceStart) -> Result<RunningInstance, StartRefused> {
    let InstanceStart {
        environment,
        models_dir,
        clock,
        fetch_latest,
        send_report,
    } = start;
    let mut config = AppConfig::from_environment(&environment)
        .map_err(|e| refuse_start(format!("Configuration error: {e}")))?;

    let settings_path = settings_file_path(
        &config.cache_db_path,
        environment
            .get("HATCHDOOR_SETTINGS_FILE")
            .map(String::as_str),
    );
    let live_defaults = live_settings_defaults();
    let runtime_config = RuntimeConfig::load(
        settings_path.clone(),
        Environment::of_live_settings(&environment, &live_defaults),
        live_defaults,
    )
    .map_err(|e| refuse_start(format!("Settings configuration error: {e}")))?;
    // Named before any refusal below, so an operator whose start fails for
    // another reason still sees which `.env` lines do nothing (#644).
    let environment_keys = environment
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    if let Some(message) = legacy_environment_warning(&environment_keys) {
        warn!("{message}");
    }
    let startup_snapshot = runtime_config.snapshot();
    if let Some(message) =
        crate::vault_migration::stored_retired_settings_warning(&startup_snapshot)
    {
        warn!("{message}");
    }
    // Stated only when it is true of this instance: on a boot with nothing
    // pinned the sentence describes nothing, and running pinned is a
    // legitimate posture rather than something to warn about every start.
    let pinned_count = startup_snapshot.pinned_count();
    if pinned_count > 0 {
        info!(
            pinned_count,
            "{pinned_count} settings are pinned by environment variables and cannot be changed from the settings page; edit .env and restart to change them"
        );
    }
    config
        .apply_runtime_snapshot(&startup_snapshot)
        .map_err(|e| refuse_start(format!("Application settings configuration error: {e}")))?;

    let mcp_config = McpConfig::from_snapshot(&startup_snapshot)
        .and_then(|config| {
            config.validate()?;
            Ok(config)
        })
        .map_err(|e| refuse_start(format!("MCP configuration error: {e}")))?;

    // Only the registry's location is read here; nothing is written to it
    // before the refusals below have passed.
    let vault_registry = VaultRegistryStore::at_configured_path(
        environment
            .get("HATCHDOOR_VAULT_REGISTRY_PATH")
            .map(String::as_str),
    );
    let state_dir = vault_registry
        .path()
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .map_or_else(
            || std::path::PathBuf::from("."),
            std::path::Path::to_path_buf,
        );
    if let Err(message) = check_web_auth_posture(
        &config.host,
        config.web_bearer_token.is_some(),
        config.demo_mode,
        &state_dir,
    ) {
        return Err(refuse_start(message));
    }

    // ADR-55: one warning naming what is wrong, never the values, and the
    // demo counts nothing.
    let demo_analytics = match &config.demo_analytics {
        Ok(analytics) => analytics.clone(),
        Err(message) => {
            warn!("{message}");
            None
        }
    };

    if let Err(message) = check_demo_mode_posture(config.demo_mode, mcp_config.enabled) {
        return Err(refuse_start(message));
    }

    // The registry fences its own state directory off Vault roots; the cache
    // directory and the settings file's directory are instance state too, so
    // no Vault may contain or sit inside them either (#325).
    let vault_registry = vault_registry.with_reserved_directories(
        [config.cache_db_path.as_path(), settings_path.as_path()]
            .into_iter()
            .filter_map(std::path::Path::parent)
            .map(|directory| {
                if directory.as_os_str().is_empty() {
                    std::path::PathBuf::from(".")
                } else {
                    directory.to_path_buf()
                }
            }),
    );
    // The registry step below may write an empty registry, so it runs only
    // after the security and configuration refusals above.
    // ADR-40 decision 6: whether this install existed is read before anything
    // below can write a registry, so a registry or settings file on disk still
    // means an install that existed before this start.
    let existing_install = is_existing_install(vault_registry.path(), &settings_path);
    // A crash mid-write can leave a full registry copy, credentials included,
    // beside the registry. Nothing of this process writes it yet (#640).
    vault_registry.remove_stale_temporary_files();
    // ADR-40: a start with no registry writes an empty one, whatever
    // `VAULT_PATH` holds; an install from 2.4.x or earlier refuses instead,
    // before this start is recorded, so a refusal writes nothing.
    let registry_state = prepare_registry(&vault_registry, &runtime_config)
        .map_err(|error| refuse_start(format!("Vault registry startup failed: {error}")))?;
    let instance_state =
        crate::instance_state::InstanceStateStore::beside_registry(vault_registry.path());
    let instance_versions = Arc::new(record_instance_start(&instance_state, existing_install));
    // One store for every section, so their writes share its lock (#426).
    let agent_connections = Arc::new(crate::instance_state::AgentConnectionLog::load(
        instance_state.clone(),
    ));
    // ADR-45: the usage report's install ID exists only while its setting is
    // on. The setting can change through the environment at a restart, so
    // the section is brought in line here as well as after a settings save.
    let usage_report = Arc::new(crate::usage_report::UsageReport::new(
        instance_state.clone(),
        runtime_config.clone(),
        config.demo_mode,
    ));
    usage_report.reconcile();
    if let VaultRegistryState::Ready(snapshot) = &registry_state
        && let Err(message) = check_demo_mode_registry_posture(config.demo_mode, snapshot)
    {
        return Err(refuse_start(message));
    }

    let sqlite = Arc::new(SqliteCache::open(&config.cache_db_path, 768).map_err(|e| {
        let reason = format!("SQLite cache startup failed: {e}");
        error!(cache_db_path = %config.cache_db_path.display(), "{reason}");
        StartRefused { reason }
    })?);

    for warning in &config.external_search_model_warnings {
        warn!("{warning}");
    }
    // ADR-56: the one line that says where note text goes.
    if let Some(model) = &config.external_search_model {
        warn!(
            model = model.name(),
            address = model.url(),
            "External search model in use: every note and every search query is sent to {}. \
             Hatchdoor has not tested this model's search quality.",
            model.url()
        );
    }
    let model_setup =
        Arc::new(ModelSetup::new(models_dir).with_external(config.external_search_model.clone()));
    let selected_model = model_setup.selected();
    let selected_model = initial_model_for_startup(config.demo_mode, selected_model);
    let runtime_embedder = Arc::new(RuntimeEmbedder::new());
    let embedder: Arc<dyn Embedder> = runtime_embedder.clone();

    info!(
        embed_layers = config.embed_layers,
        "Demoted-layer vector embedding (HATCHDOOR_EMBED_LAYERS)"
    );

    let (mcp_tools_changed, _) = tokio::sync::broadcast::channel(16);
    let vaults = VaultCollectionRuntime::with_watching_and_cache(
        config.cache_db_path.clone(),
        sqlite.clone(),
    );
    // Subscribe before reconciliation starts per-Vault watchers, so an early
    // filesystem event is retained in the bounded intent channel until the
    // forwarding task starts below.
    let watcher_changes = vaults.subscribe_changes();
    // #90 establishes durable reconstruction and lifecycle admission. The
    // dispatch loop below is the one consumer of every admitted turn.
    let (vault_work, vault_worker) = VaultWorkCoordinator::new();
    // Beside the registry, in the same durable state directory: a Vault's
    // poll interval is measured from its last remembered turn, so a redeploy
    // resumes the countdown instead of restarting it (and no longer forces a
    // Git turn on every start).
    let managed_git = Arc::new(crate::git::ManagedGitScheduler::with_state_store(
        vault_work.clone(),
        Arc::new(
            crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(
                vault_registry.path(),
            ),
        ),
    ));
    match &registry_state {
        VaultRegistryState::Ready(snapshot) => {
            vaults
                .reconcile_and_reconstruct(&vault_registry, snapshot, &vault_work, &managed_git)
                .await
        }
        VaultRegistryState::Recovery(recovery) => warn!(
            message = recovery.message(),
            "Vault registry requires operator recovery; no Vault runtimes were activated"
        ),
    }
    let runtime = VaultRuntime::new(config.vault_source.clone());
    let startup = StartupTracker::new(runtime);
    if model_setup.external().is_some() {
        startup.set_connecting();
    } else if selected_model == SelectedModel::TermsRequired {
        startup.set_terms_required();
    } else {
        // A selected model is not set up until it has loaded, which
        // `spawn_model_startup` below starts. Reading as set up before then
        // would let an instance with nothing to index settle `Ready` without
        // a search model (#453).
        startup.set_downloading(startup_model_name(selected_model), None, None);
    }
    let commit_cooldown = Arc::new(crate::git::CommitCooldown::new());
    let state = AppState {
        vault_registry,
        vaults,
        vault_work: vault_work.clone(),
        managed_git: managed_git.clone(),
        commit_cooldown: commit_cooldown.clone(),
        startup_sqlite: sqlite.clone(),
        mcp_tools_changed,
        embedder,
        runtime_embedder,
        model_setup,
        model_setup_started: Arc::new(AtomicBool::new(false)),
        web_auth_enabled: config.web_bearer_token.is_some(),
        demo_mode: config.demo_mode,
        demo_analytics,
        runtime_config,
        startup,
        transfer_links: Arc::new(TransferLinks::with_clock(clock.clone())),
        clock,
        vault_mount_root: match &config.vault_source {
            VaultSource::Local { vault_path } => vault_path.clone(),
        },
        instance_versions,
        agent_connections,
        usage_report,
        shutdown: Default::default(),
    };

    // Bound before the router and the tasks below are made: they run until
    // shutdown, so a port already in use would leave them behind.
    let addr = config
        .socket_addr()
        .map_err(|e| refuse_start(format!("Address error: {e}")))?;

    info!(
        host = %config.host,
        port = config.port,
        vault_source = ?config.vault_source.kind(),
        cache_db_path = %config.cache_db_path.display(),
        "Hatchdoor starting"
    );
    info!("Hatchdoor listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| refuse_start(format!("Failed to bind: {e}")))?;

    let web_bearer_token = config.web_bearer_token.clone().map(Arc::from);
    let app = build_router(state.clone(), web_bearer_token);

    // The one global consumer of `vault_work`/`vault_worker`. It takes each
    // turn the coordinator admits and runs it on its own task through the
    // executor, which owns what a turn does and what the collection concludes
    // from it. The coordinator's lanes bound how many run at once (ADR-31).
    // Repair remains owned by its later packet.
    // Exits on its own once `vault_work.shutdown()` has discarded the queue
    // and every running turn has published its outcome.
    let cache_recovery_task =
        tokio::spawn(crate::vault_executor::recover_corrupt_cache(state.clone()));
    let dispatch_task = tokio::spawn({
        let mut vault_worker = vault_worker;
        let executor = VaultWorkExecutor::from_state(&state);
        async move {
            let mut running = tokio::task::JoinSet::new();
            while let Some(turn) = vault_worker.next_turn().await {
                let executor = executor.clone();
                running.spawn(async move {
                    let outcome = turn.run(|request| executor.run(request)).await;
                    executor.publish_outcome(&outcome);
                    // Released only now, so the next turn in this lane
                    // starts after this one's outcome is published, never
                    // racing it for the Vault's status.
                    drop(turn);
                });
                while let Some(finished) = running.try_join_next() {
                    log_dispatch_join(finished);
                }
            }
            while let Some(finished) = running.join_next().await {
                log_dispatch_join(finished);
            }
        }
    });
    // Startup readiness is also asked when the collection changes: the last
    // Vault still in its first index can leave the active set (#453).
    let startup_settle_task =
        tokio::spawn(crate::vault_executor::settle_startup_on_collection_changes(
            state.startup.clone(),
            state.vaults.clone(),
            state.vault_registry.clone(),
            state.model_setup_started.clone(),
        ));
    let watcher_index_task = watcher_changes.map(|mut changes| {
        let watcher_work = vault_work.clone();
        let watcher_vaults = state.vaults.clone();
        let watcher_cooldown = commit_cooldown.clone();
        tokio::spawn(async move {
            while forward_vault_change_intent(
                changes.recv().await,
                &watcher_work,
                &watcher_vaults,
                &watcher_cooldown,
            ) {}
        })
    });
    let scheduler_tick_task =
        crate::git::spawn_scheduler_tick(managed_git.clone(), crate::git::DEFAULT_TICK_INTERVAL);
    let local_probe_task = spawn_local_content_probe(
        state.vaults.clone(),
        vault_work.clone(),
        crate::vault_runtime::LOCAL_CONTENT_PROBE_INTERVAL,
    );
    // ADR-39: the opt-in daily check for a newer release. The task reads the
    // setting on every tick, so it runs whenever the setting is on; a demo
    // instance never starts it.
    let update_check_task = (!config.demo_mode).then(|| {
        crate::update_check::spawn(
            crate::update_check::UpdateChecker::new(
                state.runtime_config.clone(),
                instance_state,
                fetch_latest,
            ),
            state.clock.clone(),
            state.shutdown.clone(),
        )
    });
    // ADR-45: the opt-in daily usage report. Like the update check, the task
    // reads the setting on every tick and a demo instance never starts it.
    let usage_report_task = crate::usage_report::spawn(
        crate::usage_report::Reporter::new(state.clone(), send_report),
        config.demo_mode,
        state.shutdown.clone(),
    );
    // Lets a Vault whose commit failed resume committing on its own once its
    // cooldown elapses, instead of waiting for the operator's next save.
    let commit_cooldown_tick_task = crate::git::spawn_commit_cooldown_tick(
        commit_cooldown.clone(),
        vault_work.clone(),
        crate::git::COMMIT_COOLDOWN_TICK_INTERVAL,
    );

    // Filesystem watching belongs to each Vault's own runtime
    // (`vault_runtime.rs` spawns one cancellable `VaultWatcherHandle` per
    // active Vault, forwarded through `VaultWorkCoordinator`, which coalesces).
    // Startup deliberately spawns no watcher of its own: audit findings
    // C01-F02/C01-F03 were detached replacement watchers accumulating from
    // exactly that, with no handle to cancel.
    if state.model_setup.external().is_some() {
        spawn_external_model_startup(state.clone());
    } else if selected_model != SelectedModel::TermsRequired {
        spawn_model_startup(state.clone(), selected_model);
    }

    let background_tasks = [
        scheduler_tick_task,
        local_probe_task,
        commit_cooldown_tick_task,
        startup_settle_task,
    ]
    .into_iter()
    .chain(update_check_task)
    .chain(usage_report_task)
    .chain(watcher_index_task)
    .collect();
    Ok(RunningInstance {
        state,
        app,
        listener,
        cache_recovery_task,
        dispatch_task,
        background_tasks,
    })
}

impl RunningInstance {
    /// Answer requests until the instance is told to stop, then wait for its
    /// background work to reach a safe point.
    pub async fn serve(self) -> std::io::Result<()> {
        let Self {
            state,
            app,
            listener,
            cache_recovery_task,
            dispatch_task,
            background_tasks,
        } = self;
        serve_until_shutdown(listener, app, state.shutdown.clone()).await?;

        state.vaults.shutdown(&state.vault_work).await;
        // The scheduler's own timer has nothing left to protect once the
        // coordinator has stopped accepting work; the dispatch loop drains and
        // exits on its own now that `shutdown()` above reached quiescence.
        for task in background_tasks {
            task.abort();
        }
        if let Err(error) = cache_recovery_task.await {
            error!(%error, "SQLite cache recovery waiter exited unexpectedly");
        }
        if let Err(error) = dispatch_task.await {
            error!(%error, "Vault background work dispatch loop exited unexpectedly");
        }
        Ok(())
    }
}

/// A turn's task contains its own panics (`VaultWorkTurn::run` and
/// `VaultWorkExecutor::publish_outcome`), so a failed join is unexpected and
/// only logged.
fn log_dispatch_join(finished: Result<(), tokio::task::JoinError>) {
    if let Err(error) = finished {
        error!(%error, "Vault background work turn task exited unexpectedly");
    }
}

/// Serve `app` until `shutdown` fires, then stop accepting and return once
/// every open connection has closed. Responses that would stay open forever
/// end on the same signal (#353), so this returns promptly.
async fn serve_until_shutdown(
    listener: tokio::net::TcpListener,
    app: Router,
    shutdown: crate::app_state::ShutdownSignal,
) -> std::io::Result<()> {
    // Each request carries the address it came from, as
    // `ConnectInfo<SocketAddr>`: the peer's own, whatever its headers say.
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move { shutdown.wait().await })
        .await
}

/// Look at every Vault's folder again each `interval`, so a folder that
/// appears, disappears or changes permissions after activation moves the
/// Vault's status within one tick (#641). The first tick is skipped:
/// activation has just looked.
///
/// Each Vault is probed on its own blocking task, and a Vault whose last
/// probe has not returned is skipped, so one stalled network share neither
/// holds up the others nor piles up threads waiting on it.
fn spawn_local_content_probe(
    vaults: VaultCollectionRuntime,
    coordinator: VaultWorkCoordinator,
    interval: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let in_flight = Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::<
            crate::vault_registry::VaultId,
        >::new()));
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            for vault_id in vaults.active_vault_ids() {
                let started = in_flight
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(vault_id);
                if !started {
                    continue;
                }
                let vaults = vaults.clone();
                let coordinator = coordinator.clone();
                let in_flight = Arc::clone(&in_flight);
                tokio::task::spawn_blocking(move || {
                    // Cleared on drop, so a probe that panics does not
                    // leave its Vault skipped for good.
                    let _done = ProbeInFlight {
                        in_flight,
                        vault_id,
                    };
                    vaults.reprobe_local_vault(vault_id, &coordinator);
                });
            }
        }
    })
}

/// One Vault's place in `spawn_local_content_probe`'s in-flight set, given
/// up when its probe returns or panics.
struct ProbeInFlight {
    in_flight: Arc<std::sync::Mutex<std::collections::BTreeSet<crate::vault_registry::VaultId>>>,
    vault_id: crate::vault_registry::VaultId,
}

impl Drop for ProbeInFlight {
    fn drop(&mut self) {
        self.in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.vault_id);
    }
}

/// Forward a per-Vault watcher invalidation to the one shared work queue: a
/// commit turn for a Vault whose Git mode commits, and an Index turn always.
/// A lagged broadcast intentionally falls back to every active Vault because
/// the channel is a coalescible hint rather than a durable event log.
///
/// The commit is requested *before* the index, because the coordinator keeps
/// a Vault's requests in the order they arrived and an Index turn can run for
/// minutes on a large Vault. Asking the other way round would make "commits
/// within seconds of the write" mean "commits after the reindex".
///
/// The Index request stays unconditional and independent of the commit, so a
/// Vault whose Git is broken still keeps its search current (#267).
fn forward_vault_change_intent(
    change: Result<crate::vault_registry::VaultId, tokio::sync::broadcast::error::RecvError>,
    coordinator: &VaultWorkCoordinator,
    vaults: &VaultCollectionRuntime,
    commit_cooldown: &crate::git::CommitCooldown,
) -> bool {
    match change {
        Ok(vault_id) => {
            request_commit_for_change(vault_id, coordinator, vaults, commit_cooldown);
            coordinator.request(vault_id, VaultWorkKind::Index);
            true
        }
        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
            for vault_id in vaults.active_vault_ids() {
                request_commit_for_change(vault_id, coordinator, vaults, commit_cooldown);
                coordinator.request(vault_id, VaultWorkKind::Index);
            }
            true
        }
        Err(tokio::sync::broadcast::error::RecvError::Closed) => false,
    }
}

/// Ask for a commit turn for one changed Vault, unless its mode makes no
/// local commits or a previous commit failure has it in cooldown.
fn request_commit_for_change(
    vault_id: crate::vault_registry::VaultId,
    coordinator: &VaultWorkCoordinator,
    vaults: &VaultCollectionRuntime,
    commit_cooldown: &crate::git::CommitCooldown,
) {
    let commits = vaults
        .runtime(vault_id)
        .is_some_and(|runtime| crate::git::source_commits(runtime.definition().source()));
    if commits && commit_cooldown.try_admit(vault_id) {
        coordinator.request(vault_id, VaultWorkKind::Commit);
    }
}

#[cfg(test)]
pub(crate) mod test_instance;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_vault_path_alone_is_never_warned_about() {
        // Every Compose deployment sets VAULT_PATH, as the root the folder
        // picker lists; warning on it would warn on every one of them.
        assert_eq!(
            legacy_environment_warning(&["VAULT_PATH".to_string()]),
            None
        );
    }

    #[test]
    fn per_vault_variables_left_in_the_environment_are_named() {
        let message = legacy_environment_warning(&[
            "VAULT_PATH".to_string(),
            "HATCHDOOR_GIT_AUTHOR_NAME".to_string(),
            "HATCHDOOR_GIT_AUTHOR_EMAIL".to_string(),
            "HATCHDOOR_EXCLUDE".to_string(),
            "HATCHDOOR_GIT_SYNC_ENABLED".to_string(),
        ])
        .expect("stale per-Vault variables are named");
        // The author keys still sign the commits of a Vault without its own
        // identity, so telling the operator to remove them would be wrong.
        assert!(!message.contains("HATCHDOOR_GIT_AUTHOR"), "{message}");
        assert!(message.contains("HATCHDOOR_EXCLUDE"), "{message}");
        assert!(message.contains("HATCHDOOR_GIT_SYNC_ENABLED"), "{message}");
        assert!(!message.contains("VAULT_PATH"), "{message}");
        assert!(message.contains("Settings"), "{message}");
    }

    #[test]
    fn the_commit_author_variables_alone_raise_no_warning() {
        assert_eq!(
            legacy_environment_warning(&[
                "HATCHDOOR_GIT_AUTHOR_NAME".to_string(),
                "HATCHDOOR_GIT_AUTHOR_EMAIL".to_string(),
            ]),
            None
        );
    }

    #[test]
    fn a_retired_debounce_variable_is_named_as_obsolete() {
        let message = legacy_environment_warning(&["HATCHDOOR_GIT_DEBOUNCE_SECONDS".to_string()])
            .expect("an obsolete variable still has to go");
        assert!(message.contains("no longer does anything"), "{message}");
        assert!(!message.contains("each Vault keeps its own"), "{message}");
    }

    #[tokio::test]
    async fn watcher_index_intents_use_the_shared_fifo_and_lag_requeues_active_vaults() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let vault_path = directory.path().join("vault");
        std::fs::create_dir_all(&vault_path).expect("create Vault directory");
        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Watcher Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local { path: vault_path },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add Vault");
        let vault_id = snapshot
            .definitions()
            .next()
            .expect("Vault definition")
            .vault_id();
        let vaults = VaultCollectionRuntime::new();
        vaults.reconcile(&registry, &snapshot);
        let (coordinator, mut worker) = VaultWorkCoordinator::new();
        let commit_cooldown = crate::git::CommitCooldown::new();

        assert!(forward_vault_change_intent(
            Ok(vault_id),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
        let direct = worker
            .run_next(|request| async move {
                assert_eq!(request.vault_id(), vault_id);
                assert_eq!(request.kind(), VaultWorkKind::Index);
                Ok::<(), VaultWorkError>(())
            })
            .await
            .expect("watcher intent queues Index");
        direct.result.expect("watcher Index turn succeeds");

        assert!(forward_vault_change_intent(
            Err(tokio::sync::broadcast::error::RecvError::Lagged(1)),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
        let after_lag = worker
            .run_next(|request| async move {
                assert_eq!(request.vault_id(), vault_id);
                assert_eq!(request.kind(), VaultWorkKind::Index);
                Ok::<(), VaultWorkError>(())
            })
            .await
            .expect("lag requeues active Vault Index");
        after_lag.result.expect("lag recovery turn succeeds");
        assert!(!forward_vault_change_intent(
            Err(tokio::sync::broadcast::error::RecvError::Closed),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
    }

    /// #267: the watcher noticed every change within its debounce window but
    /// only ever asked for an index rebuild, so a Vault that commits never
    /// got a commit requested for it after activation. It does now, and
    /// ahead of the index, because an Index turn can run for minutes and a
    /// commit queued behind one is not "within seconds of the write".
    ///
    /// The same test covers the two things the watcher must *not* do: ask a
    /// Vault that does not commit, and keep asking a Vault whose last commit
    /// failed.
    #[tokio::test]
    async fn a_watcher_change_asks_a_committing_vault_to_commit_before_it_reindexes() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let repository_path = directory.path().join("checkout");
        std::fs::create_dir_all(&repository_path).expect("create checkout");
        git2::Repository::init(&repository_path).expect("init repository");
        let plain_path = directory.path().join("plain");
        std::fs::create_dir_all(&plain_path).expect("create plain Vault directory");

        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Local history".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::ExistingGit {
                        repository_path,
                        repository_url: None,
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::LocalHistory,
                        poll_interval_secs:
                            crate::vault_registry::DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add committing Vault");
        let snapshot = registry
            .add(
                snapshot.revision(),
                crate::vault_registry::NewVaultDefinition {
                    name: "Plain".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local { path: plain_path },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add plain Vault");
        let named = |name: &str| {
            snapshot
                .definitions()
                .find(|definition| definition.name() == name)
                .expect("Vault definition")
                .vault_id()
        };
        let committing = named("Local history");
        let plain = named("Plain");

        let vaults = VaultCollectionRuntime::new();
        vaults.reconcile(&registry, &snapshot);
        let (coordinator, mut worker) = VaultWorkCoordinator::new();
        let commit_cooldown = crate::git::CommitCooldown::new();

        assert!(forward_vault_change_intent(
            Ok(committing),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
        let mut observed = Vec::new();
        for _ in 0..2 {
            observed.push(
                worker
                    .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
                    .await
                    .expect("queued turn")
                    .request,
            );
        }
        assert_eq!(
            observed
                .iter()
                .map(|request| request.kind())
                .collect::<Vec<_>>(),
            vec![VaultWorkKind::Commit, VaultWorkKind::Index],
            "the commit is asked for first, so it does not wait out the reindex"
        );

        // A plain local folder has no Git, so its change asks for the index
        // and nothing else.
        assert!(forward_vault_change_intent(
            Ok(plain),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
        let plain_turn = worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("queued turn");
        assert_eq!(plain_turn.request.vault_id(), plain);
        assert_eq!(plain_turn.request.kind(), VaultWorkKind::Index);
        assert!(
            !coordinator.has_work(plain, VaultWorkKind::Commit),
            "a Vault with no Git is never asked to commit"
        );

        // With the committing Vault in cooldown after a failure, further
        // changes stop asking for a commit but never stop the reindex.
        commit_cooldown.arm(committing);
        assert!(forward_vault_change_intent(
            Ok(committing),
            &coordinator,
            &vaults,
            &commit_cooldown,
        ));
        let suppressed = worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("queued turn");
        assert_eq!(
            suppressed.request.kind(),
            VaultWorkKind::Index,
            "a Vault in cooldown still keeps its search current"
        );
        assert!(
            !coordinator.has_work(committing, VaultWorkKind::Commit),
            "and asks for no further automatic commit while suppressed"
        );
    }

    /// Open `path` as a streaming GET on a raw socket and return once the
    /// response headers have arrived, keeping the connection open.
    async fn open_stream(addr: std::net::SocketAddr, path: &str) -> tokio::net::TcpStream {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
            .await
            .expect("send request");
        let mut head = Vec::new();
        let mut buf = [0_u8; 1024];
        while !head.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buf).await.expect("read response");
            assert!(read > 0, "server closed before sending headers");
            head.extend_from_slice(&buf[..read]);
        }
        let head = String::from_utf8_lossy(&head);
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "unexpected response: {head}"
        );
        stream
    }

    /// #353: one open browser tab holds the collection events stream, and
    /// graceful shutdown waits for every connection, so SIGTERM used to leave
    /// the process running until the supervisor killed it.
    #[tokio::test]
    async fn graceful_shutdown_ends_an_open_collection_events_stream() {
        let (app, _tmp, state) = app_for_tests_with_web_auth(None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(serve_until_shutdown(listener, app, state.shutdown.clone()));
        let _subscriber = open_stream(addr, "/api/v1/vaults/events").await;

        state.shutdown.trigger();

        tokio::time::timeout(std::time::Duration::from_secs(5), server)
            .await
            .expect("shutdown must not wait on an open events subscriber")
            .expect("server task")
            .expect("serve");
    }

    #[test]
    fn web_auth_posture_refuses_public_bind_without_token() {
        // Non-loopback host with no web token must refuse to start, and the
        // refusal must not carry the generated token (#629).
        for host in ["0.0.0.0", "192.168.1.50", "::"] {
            let state = tempfile::TempDir::new().expect("temp dir");
            let error = check_web_auth_posture(host, false, false, state.path())
                .expect_err("public bind rejected");

            assert!(error.contains(&format!("HOST={host}")));
            let file = state.path().join(NEW_WEB_TOKEN_FILE);
            assert!(error.contains(&file.display().to_string()), "{error}");
            let saved = std::fs::read_to_string(&file).expect("token file");
            let token = saved
                .trim()
                .strip_prefix("HATCHDOOR_WEB_BEARER_TOKEN=")
                .expect("one .env line");
            assert_eq!(token.len(), 43);
            assert!(
                token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
            );
            assert!(!error.contains(token), "the token must stay out of the log");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&file)
                    .expect("metadata")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600);
            }
        }
        // A token makes any host acceptable.
        let state = tempfile::TempDir::new().expect("temp dir");
        assert!(check_web_auth_posture("0.0.0.0", true, false, state.path()).is_ok());
        // Every loopback spelling accepted without a token has a corresponding
        // structurally valid listener address (covered in config tests).
        for host in ["127.0.0.1", "localhost", "::1", "[::1]"] {
            assert!(
                check_web_auth_posture(host, false, false, state.path()).is_ok(),
                "{host}"
            );
        }
        assert!(
            !state.path().join(NEW_WEB_TOKEN_FILE).exists(),
            "an accepted start saves no token"
        );
    }

    #[test]
    fn web_auth_posture_offers_the_same_token_across_refused_restarts() {
        let state = tempfile::TempDir::new().expect("temp dir");
        let nested = state.path().join("not-yet-created");
        let first = check_web_auth_posture("0.0.0.0", false, false, &nested).expect_err("refused");
        let file = nested.join(NEW_WEB_TOKEN_FILE);
        let saved = std::fs::read_to_string(&file).expect("token file");
        let second = check_web_auth_posture("0.0.0.0", false, false, &nested).expect_err("refused");
        assert_eq!(first, second);
        assert_eq!(std::fs::read_to_string(&file).expect("token file"), saved);

        // An empty or foreign file is replaced with a fresh token.
        std::fs::write(&file, "").expect("blank it");
        check_web_auth_posture("0.0.0.0", false, false, &nested).expect_err("refused");
        assert!(
            std::fs::read_to_string(&file)
                .expect("token file")
                .starts_with("\nHATCHDOOR_WEB_BEARER_TOKEN="),
            "a leading newline keeps `>> .env` from joining two lines"
        );
    }

    #[test]
    fn web_auth_posture_explains_a_token_it_could_not_save() {
        let state = tempfile::TempDir::new().expect("temp dir");
        // A file where the state directory should be makes saving impossible.
        let blocked = state.path().join("blocked");
        std::fs::write(&blocked, "").expect("file");
        let error = check_web_auth_posture("0.0.0.0", false, false, &blocked.join("state"))
            .expect_err("refused");
        assert!(error.contains("Could not save a new token"), "{error}");
        assert!(error.contains("openssl rand -hex 32"), "{error}");
        assert!(!error.contains("HATCHDOOR_WEB_BEARER_TOKEN="), "{error}");
    }

    #[test]
    fn web_auth_posture_allows_public_bind_in_demo_mode() {
        let state = tempfile::TempDir::new().expect("temp dir");
        assert!(check_web_auth_posture("0.0.0.0", false, true, state.path()).is_ok());
        assert!(check_web_auth_posture("::", false, true, state.path()).is_ok());
    }

    #[test]
    fn demo_mode_posture_rejects_external_write_surfaces() {
        assert!(check_demo_mode_posture(true, false).is_ok());
        assert!(check_demo_mode_posture(false, true).is_ok());

        let mcp_error = check_demo_mode_posture(true, true).expect_err("mcp rejected");
        assert!(mcp_error.contains("HATCHDOOR_MCP_ENABLED"));
    }

    #[test]
    fn demo_mode_registry_posture_rejects_an_enabled_two_way_vault() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Two-Way Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::ManagedGit {
                        repository_url: "https://example.com/vault.git".to_string(),
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::TwoWay,
                        poll_interval_secs: 3600,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add two-way Vault");

        // Outside demo mode, a two-way registry Vault is unremarkable.
        assert!(check_demo_mode_registry_posture(false, &snapshot).is_ok());

        let error = check_demo_mode_registry_posture(true, &snapshot)
            .expect_err("enabled registry TwoWay Vault rejected in demo mode");
        assert!(error.contains("two-way Git mode"));
    }

    #[test]
    fn demo_mode_registry_posture_rejects_an_enabled_existing_git_two_way_vault() {
        // `ExistingGit` and `ManagedGit` share one match arm in
        // `check_demo_mode_registry_posture`; cover `ExistingGit` separately
        // so a future divergence between the two arms is caught. Unlike
        // `ManagedGit`, the registry requires `repository_path` to already be
        // a real Git working checkout (see
        // `vault_scoped_pull_only_vault_disables_mutation` for the same
        // fixture pattern).
        let directory = tempfile::tempdir().expect("temporary state directory");
        let repository_path = directory.path().join("existing-two-way-repo");
        std::fs::create_dir_all(&repository_path).expect("create repo directory");
        git2::Repository::init(&repository_path).expect("init git repo");
        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Existing Git Two-Way Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::ExistingGit {
                        repository_path,
                        repository_url: Some(
                            "https://example.com/existing-two-way.git".to_string(),
                        ),
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::TwoWay,
                        poll_interval_secs:
                            crate::vault_registry::DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add existing-git two-way Vault");

        let error = check_demo_mode_registry_posture(true, &snapshot)
            .expect_err("enabled registry ExistingGit TwoWay Vault rejected in demo mode");
        assert!(error.contains("two-way Git mode"));
    }

    #[test]
    fn demo_mode_registry_posture_allows_pull_only_local_history_and_disabled_two_way() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        // `ManagedGit` requires `pull_only` or `two_way` mode (a purely local
        // history makes no sense for a Vault whose only source is a remote);
        // `LocalHistory` is only reachable through `ExistingGit`, which needs
        // a real Git working checkout to pass registry validation.
        let local_history_repository_path = directory.path().join("local-history-repo");
        std::fs::create_dir_all(&local_history_repository_path)
            .expect("create local-history repo directory");
        git2::Repository::init(&local_history_repository_path).expect("init git repo");
        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Pull-Only Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::ManagedGit {
                        repository_url: "https://example.com/pull-only.git".to_string(),
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::PullOnly,
                        poll_interval_secs: 3600,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add pull-only Vault");
        let snapshot = registry
            .add(
                snapshot.revision(),
                crate::vault_registry::NewVaultDefinition {
                    name: "Local History Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::ExistingGit {
                        repository_path: local_history_repository_path,
                        repository_url: None,
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::LocalHistory,
                        poll_interval_secs:
                            crate::vault_registry::DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add local-history Vault");
        let snapshot = registry
            .add(
                snapshot.revision(),
                crate::vault_registry::NewVaultDefinition {
                    name: "Disabled Two-Way Vault".to_string(),
                    enabled: false,
                    source: crate::vault_registry::VaultSource::ManagedGit {
                        repository_url: "https://example.com/disabled-two-way.git".to_string(),
                        branch: None,
                        vault_subdirectory: None,
                        mode: crate::vault_registry::VaultGitMode::TwoWay,
                        poll_interval_secs: 3600,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add disabled two-way Vault");

        assert!(check_demo_mode_registry_posture(true, &snapshot).is_ok());
    }

    #[test]
    fn demo_mode_uses_nomic_when_gemma_terms_have_not_been_accepted() {
        assert_eq!(
            initial_model_for_startup(true, SelectedModel::TermsRequired),
            SelectedModel::Nomic
        );
        assert_eq!(
            initial_model_for_startup(true, SelectedModel::Gemma),
            SelectedModel::Gemma
        );
        assert_eq!(
            initial_model_for_startup(false, SelectedModel::TermsRequired),
            SelectedModel::TermsRequired
        );
    }

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use std::time::Duration;

    use tempfile::TempDir;
    use tokio_stream::StreamExt;
    use tower::ServiceExt;

    use crate::cache::SqliteCache;
    use crate::embed::{Embedder, StubEmbedder};

    use crate::config::log_capture::CapturedLogs;

    #[test]
    fn a_model_load_logs_its_start_its_progress_and_its_duration() {
        let logs = CapturedLogs::default();
        let loaded =
            tracing::dispatcher::with_default(&logs.dispatch(tracing::Level::INFO), || {
                log_model_load(SelectedModel::Gemma, Duration::from_millis(20), || {
                    std::thread::sleep(Duration::from_millis(150));
                    Ok(7)
                })
            });
        assert_eq!(loaded, Ok(7));

        let lines = logs.lines();
        assert!(lines.iter().all(|line| line.contains("INFO")), "{lines:?}");
        assert!(
            lines[0].contains("Search model downloaded, loading it")
                && lines[0].contains("EmbeddingGemma 300M Q4"),
            "{lines:?}"
        );
        assert!(
            lines[1..lines.len() - 1]
                .iter()
                .any(|line| line.contains("Search model is still loading")
                    && line.contains("elapsed")),
            "{lines:?}"
        );
        let last = lines.last().expect("a loaded line");
        assert!(
            last.contains("Search model loaded") && last.contains("elapsed"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_failed_model_load_is_not_logged_as_loaded() {
        let logs = CapturedLogs::default();
        let loaded: Result<(), String> =
            tracing::dispatcher::with_default(&logs.dispatch(tracing::Level::INFO), || {
                log_model_load(SelectedModel::Nomic, Duration::from_secs(60), || {
                    Err("no such file".to_string())
                })
            });
        assert_eq!(loaded, Err("no such file".to_string()));

        let lines = logs.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("Search model downloaded, loading it"),
            "{lines:?}"
        );
    }

    #[tokio::test]
    async fn cache_recovery_requeues_every_active_vault_and_preserves_markdown() {
        let (_, tmp, mut state, mut worker) = app_for_tests_with_worker(None, false);
        state.startup_sqlite =
            Arc::new(SqliteCache::open(tmp.path().join("cache.sqlite3"), 384).unwrap());
        let app = build_router(state.clone(), None);
        let mut ids = Vec::new();
        for (revision, name) in ["First", "Second"].into_iter().enumerate() {
            let root = tmp.path().join(name);
            let id = create_vault_with_files(
                &app,
                name,
                &root,
                &[("Home.md", "# Home\nword\n")],
                revision as u64,
            )
            .await;
            ids.push(id.parse::<crate::vault_registry::VaultId>().unwrap());
        }
        drain_queued_turns(&mut worker).await;
        let recovery = tokio::spawn(crate::vault_executor::recover_corrupt_cache(state.clone()));
        // The cache tests exercise physical damage. This test exercises the
        // runtime's reaction to that same coalesced corruption signal.
        state
            .startup_sqlite
            .report_corruption("database corruption");
        let mut rebuilt = Vec::new();
        for _ in 0..2 {
            let outcome = tokio::time::timeout(
                Duration::from_secs(10),
                worker.run_next(|request| {
                    let state = state.clone();
                    async move {
                        crate::vault_executor::dispatch_vault_index_turn(
                            &state.vaults,
                            state.startup_sqlite,
                            state.embedder,
                            request,
                        )
                        .await
                    }
                }),
            )
            .await
            .expect("every active Vault gets a turn")
            .unwrap();
            outcome.result.expect("rebuild succeeds");
            rebuilt.push(outcome.request.vault_id());
        }
        ids.sort();
        rebuilt.sort();
        assert_eq!(rebuilt, ids);
        for id in ids {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{id}/search?q=word&mode=keyword"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                json_body(response).await["data"]["results"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
        }
        for name in ["First", "Second"] {
            assert_eq!(
                std::fs::read_to_string(tmp.path().join(name).join("Home.md")).unwrap(),
                "# Home\nword\n"
            );
        }
        state.shutdown.trigger();
        tokio::time::timeout(Duration::from_secs(2), recovery)
            .await
            .unwrap()
            .unwrap();
    }

    fn app_for_tests() -> (Router, TempDir) {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        (app, tmp)
    }

    fn app_for_tests_with_web_auth(
        web_bearer_token: Option<Arc<str>>,
    ) -> (Router, TempDir, AppState) {
        app_for_tests_with_web_auth_and_demo_mode(web_bearer_token, false)
    }

    fn app_for_tests_with_web_auth_and_demo_mode(
        web_bearer_token: Option<Arc<str>>,
        demo_mode: bool,
    ) -> (Router, TempDir, AppState) {
        let (router, tmp, state, _worker) = app_for_tests_with_worker(web_bearer_token, demo_mode);
        (router, tmp, state)
    }

    /// The same fixture, keeping the coordinator's worker. Nothing else in a
    /// test process consumes the queue, so a test that wants to observe which
    /// turns a route *newly* requested has to drain the ones Vault creation
    /// already queued first.
    fn app_for_tests_with_worker(
        web_bearer_token: Option<Arc<str>>,
        demo_mode: bool,
    ) -> (
        Router,
        TempDir,
        AppState,
        crate::vault_work::VaultWorkWorker,
    ) {
        // Keep the fixture outside Cargo's TMPDIR: the project build directory
        // may sit inside Hatchdoor's own Git checkout, which a Git-backed
        // Vault created by one of these tests would count as an enclosing
        // existing repository.
        //
        // The state itself registers no Vault. Each test that needs one
        // creates it over the real `/api/v1/vaults` route with
        // `create_vault_with_files`, which registers it, activates it, and
        // publishes its indexed snapshot the way a deployment does.
        let tmp = TempDir::new_in("/tmp").expect("temp dir");
        let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
        let sqlite = Arc::new(SqliteCache::in_memory(384).expect("in-memory cache"));
        let (mcp_tools_changed, _) = tokio::sync::broadcast::channel(16);
        let (vault_work, vault_worker) = crate::vault_work::VaultWorkCoordinator::new();
        let managed_git = std::sync::Arc::new(
            crate::git::ManagedGitScheduler::without_durable_state(vault_work.clone()),
        );
        let state = AppState {
            vault_registry: VaultRegistryStore::new(tmp.path().join("state/vaults.json")),
            vaults: VaultCollectionRuntime::new(),
            vault_work,
            managed_git,
            commit_cooldown: Arc::new(crate::git::CommitCooldown::new()),
            startup_sqlite: sqlite,
            mcp_tools_changed,
            embedder,
            runtime_embedder: Arc::new(RuntimeEmbedder::new()),
            model_setup: Arc::new(ModelSetup::new(tmp.path().join("models"))),
            model_setup_started: Arc::new(AtomicBool::new(true)),
            web_auth_enabled: web_bearer_token.is_some(),
            demo_mode,
            demo_analytics: None,
            runtime_config: crate::runtime_config::RuntimeConfig::for_tests(),
            startup: StartupTracker::ready(),
            clock: Default::default(),
            transfer_links: Default::default(),
            vault_mount_root: tmp.path().join("mount"),
            instance_versions: Default::default(),
            agent_connections: Default::default(),
            usage_report: Default::default(),
            shutdown: Default::default(),
        };

        (
            build_router(state.clone(), web_bearer_token),
            tmp,
            state,
            vault_worker,
        )
    }

    /// Run every turn already sitting in the coordinator's queue to completion,
    /// so a later assertion sees only what the route under test requested.
    async fn drain_queued_turns(worker: &mut crate::vault_work::VaultWorkWorker) {
        while tokio::time::timeout(
            Duration::from_millis(50),
            worker.run_next(|_| async move { Ok::<(), crate::vault_work::VaultWorkError>(()) }),
        )
        .await
        .is_ok()
        {}
    }

    fn app_for_tests_with_state() -> (Router, TempDir, AppState) {
        app_for_tests_with_web_auth(None)
    }

    fn app_for_tests_with_web_and_mcp_auth(
        web_bearer_token: Option<Arc<str>>,
        mcp_bearer_token: Option<String>,
    ) -> (Router, TempDir) {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            web_bearer_token,
            mcp_bearer_token,
            true,
        );
        (app, tmp)
    }

    fn app_for_tests_with_web_and_mcp_auth_and_write_mode(
        web_bearer_token: Option<Arc<str>>,
        mcp_bearer_token: Option<String>,
        mcp_write_enabled: bool,
    ) -> (Router, TempDir, AppState) {
        // Registers no Vault of its own; see `app_for_tests_with_worker`.
        let tmp = TempDir::new().expect("temp dir");
        let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
        let sqlite = Arc::new(SqliteCache::in_memory(384).expect("in-memory cache"));
        let (mcp_tools_changed, _) = tokio::sync::broadcast::channel(16);
        let runtime_config = crate::runtime_config::RuntimeConfig::for_tests();
        if let Some(mcp_bearer_token) = mcp_bearer_token {
            runtime_config
                .save([
                    ("HATCHDOOR_MCP_ENABLED".to_string(), "true".to_string()),
                    (
                        "HATCHDOOR_MCP_WRITE_ENABLED".to_string(),
                        mcp_write_enabled.to_string(),
                    ),
                    ("HATCHDOOR_MCP_BEARER_TOKEN".to_string(), mcp_bearer_token),
                ])
                .expect("save MCP token");
        }
        let (vault_work, _vault_worker) = crate::vault_work::VaultWorkCoordinator::new();
        let managed_git = std::sync::Arc::new(
            crate::git::ManagedGitScheduler::without_durable_state(vault_work.clone()),
        );
        let state = AppState {
            vault_registry: VaultRegistryStore::new(tmp.path().join("state/vaults.json")),
            vaults: VaultCollectionRuntime::new(),
            vault_work,
            managed_git,
            commit_cooldown: Arc::new(crate::git::CommitCooldown::new()),
            startup_sqlite: sqlite,
            mcp_tools_changed,
            embedder,
            runtime_embedder: Arc::new(RuntimeEmbedder::new()),
            model_setup: Arc::new(ModelSetup::new(tmp.path().join("models"))),
            model_setup_started: Arc::new(AtomicBool::new(true)),
            web_auth_enabled: web_bearer_token.is_some(),
            demo_mode: false,
            demo_analytics: None,
            runtime_config,
            startup: StartupTracker::ready(),
            clock: Default::default(),
            transfer_links: Default::default(),
            vault_mount_root: Default::default(),
            instance_versions: Default::default(),
            agent_connections: Default::default(),
            usage_report: Default::default(),
            shutdown: Default::default(),
        };

        (build_router(state.clone(), web_bearer_token), tmp, state)
    }

    fn attachment_upload_request(
        vault_id: &str,
        target_relative_path: &str,
        token: Option<&str>,
    ) -> Request<Body> {
        let boundary = "hatchdoor-test-boundary";
        let body = format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
             {target_relative_path}\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"pasted.png\"\r\n\
             Content-Type: image/png\r\n\r\n"
        )
        .into_bytes()
        .into_iter()
        .chain(b"png-bytes".iter().copied())
        .chain(format!("\r\n--{boundary}--\r\n").into_bytes())
        .collect::<Vec<_>>();

        let mut builder = Request::builder()
            .uri(format!("/api/v1/vaults/{vault_id}/attachments"))
            .method("POST")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            );
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        builder.body(Body::from(body)).expect("request")
    }

    fn tokenless_request(method: &str, uri: &str, headers: &[(&str, &str)]) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::empty()).expect("request")
    }

    #[tokio::test]
    async fn tokenless_instance_refuses_a_host_that_is_not_this_machine() {
        // #629 G1-01: a DNS-rebinding page sends its own name as Host.
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        for host in [
            "rebind.attacker.example:42824",
            "rebind.attacker.example",
            "127.0.0.1.attacker.example",
            "192.168.1.20:42824",
        ] {
            let response = app
                .clone()
                .oneshot(tokenless_request(
                    "GET",
                    "/api/v1/vaults",
                    &[("host", host)],
                ))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host}");
        }
        // A Host that is not text is refused, never skipped.
        let mut request = tokenless_request("GET", "/api/v1/vaults", &[]);
        request.headers_mut().insert(
            header::HOST,
            axum::http::HeaderValue::from_bytes(b"\xffevil").expect("opaque header"),
        );
        let response = app.clone().oneshot(request).await.expect("response");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        for host in [
            "127.0.0.1:42824",
            "localhost:5173",
            "LOCALHOST",
            "[::1]:42824",
            "127.0.0.1",
        ] {
            let response = app
                .clone()
                .oneshot(tokenless_request(
                    "GET",
                    "/api/v1/vaults",
                    &[("host", host)],
                ))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{host}");
        }
    }

    #[tokio::test]
    async fn tokenless_instance_accepts_its_public_url_host() {
        let (app, _tmp, state) = app_for_tests_with_web_auth(None);
        state
            .runtime_config
            .save([(
                "HATCHDOOR_PUBLIC_URL".to_string(),
                "https://Notes.example.com/hatchdoor".to_string(),
            )])
            .expect("save public URL");
        let response = app
            .clone()
            .oneshot(tokenless_request(
                "GET",
                "/api/v1/vaults",
                &[("host", "notes.example.com")],
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .oneshot(tokenless_request(
                "GET",
                "/api/v1/vaults",
                &[("host", "other.example.com")],
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn tokenless_instance_refuses_a_cross_site_upload_and_writes_nothing() {
        // #629 G1-01: a cross-site multipart form needs no rebinding at all.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let root = tmp.path().join("attachments");
        let vault_id = create_vault_with_files(&app, "Attachments", &root, &[], 0).await;

        for (name, value) in [
            ("origin", "https://evil.example"),
            ("origin", "null"),
            ("sec-fetch-site", "cross-site"),
        ] {
            let mut request = attachment_upload_request(&vault_id, "evil.png", None);
            request.headers_mut().insert(
                axum::http::HeaderName::from_static(name),
                axum::http::HeaderValue::from_static(value),
            );
            request.headers_mut().insert(
                header::HOST,
                axum::http::HeaderValue::from_static("127.0.0.1:42824"),
            );
            let response = app.clone().oneshot(request).await.expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{name}: {value}");
        }
        assert!(!root.join("evil.png").exists(), "nothing is written");

        // The same upload from the app's own page, or from curl, still works.
        for origin in [
            Some("http://127.0.0.1:42824"),
            Some("http://localhost:5173"),
            None,
        ] {
            let mut request = attachment_upload_request(&vault_id, "ok.png", None);
            request.headers_mut().insert(
                header::HOST,
                axum::http::HeaderValue::from_static("127.0.0.1:42824"),
            );
            if let Some(origin) = origin {
                request.headers_mut().insert(
                    header::ORIGIN,
                    axum::http::HeaderValue::from_str(origin).expect("origin"),
                );
                request.headers_mut().insert(
                    axum::http::HeaderName::from_static("sec-fetch-site"),
                    axum::http::HeaderValue::from_static("same-origin"),
                );
            }
            let response = app.clone().oneshot(request).await.expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{origin:?}");
            std::fs::remove_file(root.join("ok.png")).expect("uploaded");
        }
    }

    #[tokio::test]
    async fn tokenless_instance_refuses_a_cross_site_model_setup_post() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        for path in [
            "/api/model/accept-gemma",
            "/api/model/decline-gemma",
            "/api/model/retry",
        ] {
            let response = app
                .clone()
                .oneshot(tokenless_request(
                    "POST",
                    path,
                    &[
                        ("host", "127.0.0.1:42824"),
                        ("origin", "https://evil.example"),
                    ],
                ))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }

    #[tokio::test]
    async fn a_configured_web_token_or_demo_mode_skips_the_host_check() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let response = app
            .oneshot(tokenless_request(
                "GET",
                "/api/v1/vaults",
                &[
                    ("host", "notes.example.com"),
                    ("authorization", "Bearer web-secret"),
                ],
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);

        let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let response = app
            .oneshot(tokenless_request(
                "GET",
                "/api/v1/vaults",
                &[("host", "demo.example.com")],
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_web_api_accepts_the_bearer_scheme_in_any_case() {
        // #629 G1-03: RFC 7235 makes the scheme name case-insensitive.
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        for (header, expected) in [
            ("Bearer web-secret", StatusCode::OK),
            ("bearer web-secret", StatusCode::OK),
            ("BEARER web-secret", StatusCode::OK),
            ("Bearer  web-secret", StatusCode::OK),
            ("Bearer\tweb-secret", StatusCode::OK),
            ("bearer wrong-secret", StatusCode::UNAUTHORIZED),
            ("Basic web-secret", StatusCode::UNAUTHORIZED),
            ("Bearerweb-secret", StatusCode::UNAUTHORIZED),
        ] {
            let response = app
                .clone()
                .oneshot(tokenless_request(
                    "GET",
                    "/api/v1/vaults",
                    &[("authorization", header)],
                ))
                .await
                .expect("response");
            assert_eq!(response.status(), expected, "{header:?}");
            if expected == StatusCode::UNAUTHORIZED {
                assert_eq!(response.headers()["x-hatchdoor-auth"], "required");
                assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
            } else {
                assert!(!response.headers().contains_key("x-hatchdoor-auth"));
            }
        }
    }

    #[tokio::test]
    async fn attachment_route_accepts_either_web_or_mcp_token() {
        let (app, tmp) = app_for_tests_with_web_and_mcp_auth(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
        );
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Attachments",
            &tmp.path().join("attachments"),
            &[],
            0,
            Some("web-secret"),
        )
        .await;

        let no_token = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/no-token.png",
                None,
            ))
            .await
            .expect("response");
        assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);

        let wrong_token = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/wrong-token.png",
                Some("not-a-real-token"),
            ))
            .await
            .expect("response");
        assert_eq!(wrong_token.status(), StatusCode::UNAUTHORIZED);

        let with_web_token = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/via-web-token.png",
                Some("web-secret"),
            ))
            .await
            .expect("response");
        assert_eq!(with_web_token.status(), StatusCode::OK);

        let with_mcp_token = app
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/via-mcp-token.png",
                Some("mcp-secret"),
            ))
            .await
            .expect("response");
        assert_eq!(with_mcp_token.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn attachment_route_forbids_read_only_mcp_token_without_creating_file() {
        // Supersedes the earlier #60 expectation that a read-only MCP token
        // keeps working here: audit finding X-F01 made an MCP disable (or a
        // write-mode disable) an immediate revocation of that credential's
        // upload capability. The gate lives in `auth.rs`.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Attachments",
            &tmp.path().join("attachments"),
            &[],
            0,
            Some("web-secret"),
        )
        .await;

        let response = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/via-mcp-token.png",
                Some("mcp-secret"),
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(
            !tmp.path()
                .join("attachments/Attachments/via-mcp-token.png")
                .exists()
        );

        let web_response = app
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/via-web-token.png",
                Some("web-secret"),
            ))
            .await
            .expect("response");
        assert_eq!(web_response.status(), StatusCode::OK);
        assert!(
            tmp.path()
                .join("attachments/Attachments/via-web-token.png")
                .exists()
        );
    }

    #[tokio::test]
    async fn attachment_route_open_when_no_token_configured() {
        let (app, tmp) = app_for_tests_with_web_and_mcp_auth(None, None);
        let vault_id =
            create_vault_with_files(&app, "Attachments", &tmp.path().join("attachments"), &[], 0)
                .await;

        let response = app
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/open.png",
                None,
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    /// #327: a deployment with no web token serves the upload route openly,
    /// and a live MCP bearer token must not change that. Before the fix the
    /// gate counted the MCP token as "a credential is configured" and 401'd
    /// the browser's paste-to-upload, which has no MCP token to send.
    #[tokio::test]
    async fn attachment_route_stays_open_with_an_mcp_token_but_no_web_token() {
        for write_enabled in [true, false] {
            let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
                None,
                Some("mcp-secret".to_string()),
                write_enabled,
            );
            let vault_id = create_vault_with_files(
                &app,
                "Attachments",
                &tmp.path().join("attachments"),
                &[],
                0,
            )
            .await;

            let response = app
                .oneshot(attachment_upload_request(
                    &vault_id,
                    "Attachments/browser-paste.png",
                    None,
                ))
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "MCP writes {write_enabled}: an unauthenticated browser upload stays open"
            );
            assert!(
                tmp.path()
                    .join("attachments/Attachments/browser-paste.png")
                    .exists()
            );
        }
    }

    #[tokio::test]
    async fn mcp_settings_apply_atomically_and_rotate_attachment_authorization() {
        // A web token is configured: with none, the attachment route is open
        // whatever the MCP settings say (#327), and there would be no MCP
        // authorization to rotate.
        let (app, tmp, state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let vault_root = tmp.path().join("mcp-attachments");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Mcp",
            &vault_root,
            &[],
            0,
            Some("web-secret"),
        )
        .await;

        let invalid = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_ENABLED":"true"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            state
                .runtime_snapshot()
                .setting("HATCHDOOR_MCP_ENABLED")
                .expect("setting")
                .value,
            "false"
        );

        let enabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_ENABLED":"true","HATCHDOOR_MCP_WRITE_ENABLED":"true","HATCHDOOR_MCP_BEARER_TOKEN":"first-token"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(enabled.status(), StatusCode::OK);

        let mcp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("host", "localhost")
                    .header("accept", "application/json, text/event-stream")
                    .header("authorization", "Bearer first-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(mcp.status(), StatusCode::OK);

        let forbidden_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("host", "localhost")
                    .header("authorization", "Bearer first-token")
                    .header("origin", "https://evil.example")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(forbidden_origin.status(), StatusCode::FORBIDDEN);

        let rejected = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/rejected.png",
                None,
            ))
            .await
            .expect("response");
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);

        let first_token = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/first-token.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(first_token.status(), StatusCode::OK);

        let read_only = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_WRITE_ENABLED":"false"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(read_only.status(), StatusCode::OK);

        // The same live MCP token loses its attachment-write capability on the
        // first request after write mode is disabled.
        let read_only_attachment = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/read-only.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(read_only_attachment.status(), StatusCode::FORBIDDEN);
        assert!(!vault_root.join("Attachments/read-only.png").exists());

        let writes_enabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_WRITE_ENABLED":"true"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(writes_enabled.status(), StatusCode::OK);

        let enabled_attachment = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/writes-enabled.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(enabled_attachment.status(), StatusCode::OK);
        assert!(vault_root.join("Attachments/writes-enabled.png").exists());

        let limits = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MAX_ATTACHMENT_BYTES":"1","HATCHDOOR_MCP_MAX_BASE64_BYTES":"1"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(limits.status(), StatusCode::OK);

        let limited_attachment = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/limited.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(limited_attachment.status(), StatusCode::BAD_REQUEST);

        let limited_session = initialize_mcp_session(&app, "first-token").await;
        let limited_base64 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("host", "localhost")
                    .header("mcp-session-id", limited_session)
                    .header("accept", "application/json, text/event-stream")
                    .header("authorization", "Bearer first-token")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"import_attachment","arguments":{{"vault_id":"{vault_id}","target_relative_path":"Attachments/limited.png","content":"cG5nLWJ5dGVz"}}}}}}"#,
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(limited_base64.status(), StatusCode::OK);
        let limited_base64 = axum::body::to_bytes(limited_base64.into_body(), usize::MAX)
            .await
            .expect("body");
        assert!(String::from_utf8_lossy(&limited_base64).contains("1-byte"));

        let disabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_ENABLED":"false"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::OK);

        // Disabling MCP revokes its bearer token for the attachment route even
        // when the configured token remains in the live settings snapshot.
        // Authentication runs before the one-byte limit set above, so this is
        // `401`, not `400`.
        let disabled_attachment = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/disabled.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(disabled_attachment.status(), StatusCode::UNAUTHORIZED);

        let rotated = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_ENABLED":"true","HATCHDOOR_MCP_BEARER_TOKEN":"second-token","HATCHDOOR_MAX_ATTACHMENT_BYTES":"10485760"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(rotated.status(), StatusCode::OK);

        let old_token = app
            .clone()
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/old-token.png",
                Some("first-token"),
            ))
            .await
            .expect("response");
        assert_eq!(old_token.status(), StatusCode::UNAUTHORIZED);

        let new_token = app
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/new-token.png",
                Some("second-token"),
            ))
            .await
            .expect("response");
        assert_eq!(new_token.status(), StatusCode::OK);
    }

    /// Dedicated regression for the v2.5.0 security invariant across the
    /// ADR-17 boundary swap (#172): the multipart attachment endpoint accepts
    /// an MCP bearer token **only** while MCP *and* MCP write mode are both
    /// live-enabled in the current runtime snapshot — and it re-checks the
    /// snapshot on every request, not once at startup.
    #[tokio::test]
    async fn attachment_route_accepts_the_mcp_token_only_while_mcp_and_writes_are_live() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Attachments",
            &tmp.path().join("attachments"),
            &[],
            0,
            Some("web-secret"),
        )
        .await;
        let upload = |name: &'static str| {
            let app = app.clone();
            let request = attachment_upload_request(
                &vault_id,
                &format!("Attachments/{name}"),
                Some("mcp-secret"),
            );
            async move { app.oneshot(request).await.expect("response") }
        };
        let save = |updates: &[(&str, &str)]| {
            state
                .runtime_config
                .save(updates.iter().map(|(k, v)| (k.to_string(), v.to_string())))
        };

        // MCP fully disabled: the MCP credential matches nothing and is 401.
        save(&[
            ("HATCHDOOR_MCP_ENABLED", "false"),
            ("HATCHDOOR_MCP_WRITE_ENABLED", "false"),
        ])
        .expect("save disabled");
        assert_eq!(
            upload("mcp-disabled.png").await.status(),
            StatusCode::UNAUTHORIZED
        );

        // MCP enabled but write mode off: recognized, but revoked → 403.
        save(&[
            ("HATCHDOOR_MCP_ENABLED", "true"),
            ("HATCHDOOR_MCP_WRITE_ENABLED", "false"),
        ])
        .expect("save read-only");
        assert_eq!(
            upload("read-only.png").await.status(),
            StatusCode::FORBIDDEN
        );
        assert!(
            !tmp.path()
                .join("attachments/Attachments/read-only.png")
                .exists()
        );

        // Both live: accepted on the very next request against the same router.
        save(&[("HATCHDOOR_MCP_WRITE_ENABLED", "true")]).expect("save writes");
        assert_eq!(upload("both-live.png").await.status(), StatusCode::OK);
        assert!(
            tmp.path()
                .join("attachments/Attachments/both-live.png")
                .exists()
        );

        // And revocation is immediate again — no restart, no re-mount.
        save(&[("HATCHDOOR_MCP_ENABLED", "false")]).expect("save re-disable");
        assert_eq!(
            upload("re-disabled.png").await.status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn asset_route_accepts_a_read_only_mcp_token_and_the_web_token_in_either_position() {
        // #176: `get_attachment`'s default response is a download_url pointing
        // at this route, so the MCP credential must be able to fetch it —
        // including in read-only mode, since the same bytes are already
        // reachable through that tool's base64 encoding. The web token keeps
        // both positions because the browser reaches assets through `<img>`
        // tags that cannot set headers.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let vault_root = tmp.path().join("assets-auth");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Assets",
            &vault_root,
            &[("Home.md", "# Home\n\n![[diagram.png]]\n")],
            0,
            Some("web-secret"),
        )
        .await;
        std::fs::write(vault_root.join("diagram.png"), b"not-really-a-png")
            .expect("write attachment");

        let fetch = |header: Option<&'static str>, query: &'static str| {
            let app = app.clone();
            let uri = format!("/api/v1/vaults/{vault_id}/assets/diagram.png{query}");
            async move {
                let mut request = Request::builder().uri(uri);
                if let Some(token) = header {
                    request = request.header("authorization", format!("Bearer {token}"));
                }
                app.oneshot(request.body(Body::empty()).expect("request"))
                    .await
                    .expect("response")
            }
        };

        assert_eq!(fetch(None, "").await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            fetch(Some("not-a-real-token"), "").await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(fetch(Some("web-secret"), "").await.status(), StatusCode::OK);
        assert_eq!(
            fetch(None, "?access_token=web-secret").await.status(),
            StatusCode::OK,
            "the web token must still work in the query position for <img> tags"
        );

        // The point of the change: write mode is off, and the MCP token still
        // reads.
        let with_mcp_token = fetch(Some("mcp-secret"), "").await;
        assert_eq!(with_mcp_token.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(with_mcp_token.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(bytes.as_ref(), b"not-really-a-png");

        // The MCP token is header-only here, so it never lands in a trace span.
        assert_eq!(
            fetch(None, "?access_token=mcp-secret").await.status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn asset_route_holds_the_mcp_token_to_its_own_base64_byte_ceiling() {
        // The MCP credential's ceiling for attachment bytes is
        // HATCHDOOR_MCP_MAX_BASE64_BYTES, enforced by get_attachment's base64
        // encoding. The download_url that same tool advertises points here, at a
        // route whose own bound is far larger, so without this clamp the URL
        // would be a way around the setting. The web token is unaffected.
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MCP_MAX_BASE64_BYTES".to_string(),
                "8".to_string(),
            )])
            .expect("save a small base64 ceiling");

        let vault_root = tmp.path().join("assets-ceiling");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Assets",
            &vault_root,
            &[("Home.md", "# Home\n")],
            0,
            Some("web-secret"),
        )
        .await;
        std::fs::write(vault_root.join("small.png"), b"12345678").expect("write small");
        std::fs::write(vault_root.join("big.png"), b"0123456789abcdef").expect("write big");

        let fetch = |name: &'static str, token: &'static str| {
            let app = app.clone();
            let uri = format!("/api/v1/vaults/{vault_id}/assets/{name}");
            async move {
                app.oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response")
            }
        };

        assert_eq!(
            fetch("small.png", "mcp-secret").await.status(),
            StatusCode::OK
        );

        let refused = fetch("big.png", "mcp-secret").await;
        assert_eq!(
            refused.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "an attachment over the MCP ceiling must not be served to the MCP token"
        );
        assert_eq!(json_body(refused).await["code"], "asset_too_large");

        assert_eq!(
            fetch("big.png", "web-secret").await.status(),
            StatusCode::OK,
            "the web token keeps the route's own larger bound"
        );
    }

    #[tokio::test]
    async fn asset_route_spends_the_mcp_tool_quota_and_answers_429_when_it_runs_out() {
        // Without this the download_url would be an unmetered second channel:
        // a credential rate-limited on /mcp could pull attachment bytes here
        // without limit. The limiter instance is shared with the transport.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let vault_root = tmp.path().join("assets-quota");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Assets",
            &vault_root,
            &[("Home.md", "# Home\n")],
            0,
            Some("web-secret"),
        )
        .await;
        std::fs::write(vault_root.join("diagram.png"), b"bytes").expect("write attachment");

        let fetch = |token: &'static str| {
            let app = app.clone();
            let uri = format!("/api/v1/vaults/{vault_id}/assets/diagram.png");
            async move {
                app.oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response")
            }
        };

        for _ in 0..crate::mcp::limits::TOOL_CALLS_PER_MINUTE {
            assert_eq!(fetch("mcp-secret").await.status(), StatusCode::OK);
        }

        let throttled = fetch("mcp-secret").await;
        assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(
            throttled.headers().contains_key("retry-after"),
            "a throttled asset read must say when to come back"
        );

        assert_eq!(
            fetch("web-secret").await.status(),
            StatusCode::OK,
            "the web token is not on the MCP quota"
        );
    }

    #[tokio::test]
    async fn asset_route_stays_open_with_no_web_token_even_once_mcp_is_enabled() {
        // Enabling MCP in Settings must not start demanding a credential the
        // browser has never had: a deployment with no web token configured
        // served assets openly before, and still does.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            None,
            Some("mcp-secret".to_string()),
            false,
        );
        let vault_root = tmp.path().join("assets-open");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Assets",
            &vault_root,
            &[("Home.md", "# Home\n")],
            0,
            None,
        )
        .await;
        std::fs::write(vault_root.join("diagram.png"), b"bytes").expect("write attachment");

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/assets/diagram.png"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn asset_route_stops_accepting_the_mcp_token_the_moment_mcp_is_disabled() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let vault_root = tmp.path().join("assets-revocation");
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Assets",
            &vault_root,
            &[("Home.md", "# Home\n")],
            0,
            Some("web-secret"),
        )
        .await;
        std::fs::write(vault_root.join("diagram.png"), b"bytes").expect("write attachment");

        let fetch = || {
            let app = app.clone();
            let uri = format!("/api/v1/vaults/{vault_id}/assets/diagram.png");
            async move {
                app.oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("authorization", "Bearer mcp-secret")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response")
            }
        };

        assert_eq!(fetch().await.status(), StatusCode::OK);

        state
            .runtime_config
            .save([("HATCHDOOR_MCP_ENABLED".to_string(), "false".to_string())])
            .expect("save disabled");
        assert_eq!(
            fetch().await.status(),
            StatusCode::UNAUTHORIZED,
            "disabling MCP must revoke the credential on the very next request"
        );
    }

    // -----------------------------------------------------------------------
    // Transfer links (ADR-27)
    // -----------------------------------------------------------------------

    /// One MCP tool call over the real router, answered as its JSON-RPC
    /// message. The `host` header is what a link built from the arriving
    /// request uses as its address.
    pub(super) async fn mcp_tool_call(
        app: &Router,
        token: &str,
        name: &str,
        arguments: serde_json::Value,
    ) -> serde_json::Value {
        mcp_tool_call_with_headers(app, token, name, arguments, &[]).await
    }

    /// `mcp_tool_call` with extra request headers, such as the forwarded
    /// headers a reverse proxy adds (ADR-34).
    async fn mcp_tool_call_with_headers(
        app: &Router,
        token: &str,
        name: &str,
        arguments: serde_json::Value,
        headers: &[(&str, &str)],
    ) -> serde_json::Value {
        let session = initialize_mcp_session(app, token).await;
        let mut request = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header("host", "localhost")
            .header("mcp-session-id", session)
            .header("accept", "application/json, text/event-stream")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json");
        for (header, value) in headers {
            request = request.header(*header, *value);
        }
        let response = app
            .clone()
            .oneshot(
                request
                    .body(Body::from(
                        serde_json::json!({
                            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                            "params": {"name": name, "arguments": arguments}
                        })
                        .to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf-8 body");
        let json = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
            .find(|data| !data.is_empty())
            .unwrap_or(text.trim());
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{error}: {text}"))
    }

    /// The path and query of a link built on `http://localhost`, which is what
    /// `oneshot` takes.
    fn link_target(url: &str) -> String {
        url.strip_prefix("http://localhost")
            .unwrap_or(url)
            .to_string()
    }

    fn fetch_link(app: &Router, target: String) -> impl std::future::Future<Output = Response> {
        let app = app.clone();
        async move {
            app.oneshot(
                Request::builder()
                    .uri(link_target(&target))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response")
        }
    }

    /// A multipart upload with no credential, the shape an agent sends to an
    /// upload link: `file`, plus `target_relative_path` when given.
    fn upload_link_request(target: String, named: Option<&str>, bytes: &[u8]) -> Request<Body> {
        let boundary = "hatchdoor-link-boundary";
        let mut body = Vec::new();
        if let Some(named) = named {
            body.extend(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n{named}\r\n"
                )
                .into_bytes(),
            );
        }
        body.extend(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"upload.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .into_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
        Request::builder()
            .uri(link_target(&target))
            .method("POST")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .expect("request")
    }

    async fn transfer_vault(
        app: &Router,
        tmp: &TempDir,
        name: &str,
        revision: u64,
    ) -> (String, std::path::PathBuf) {
        let vault_root = tmp.path().join(name);
        let vault_id = create_vault_with_files_using_token(
            app,
            name,
            &vault_root,
            &[("Home.md", "# Home\n")],
            revision,
            Some("web-secret"),
        )
        .await;
        (vault_id, vault_root)
    }

    fn parsed_vault_id(raw: &str) -> crate::vault_registry::VaultId {
        raw.parse().expect("vault id")
    }

    #[tokio::test]
    async fn a_download_link_from_get_attachment_alone_fetches_the_file_byte_for_byte() {
        // The #310 failure: a 1.5 MB manual in the Vault that an agent holding
        // no token and no server address could not get out.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Manuals", 0).await;
        let manual: Vec<u8> = (0..1_514_342_u32)
            .map(|index| (index.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        std::fs::create_dir_all(vault_root.join("personal/home")).expect("dir");
        std::fs::write(
            vault_root.join("personal/home/AEG User Manual (FR).pdf"),
            &manual,
        )
        .expect("manual");

        let answer = mcp_tool_call(
            &app,
            "mcp-secret",
            "get_attachment",
            serde_json::json!({
                "vault_id": vault_id,
                "relative_path": "personal/home/AEG User Manual (FR).pdf"
            }),
        )
        .await;
        let content = &answer["result"]["structuredContent"]["content"];
        let url = content["download_url"].as_str().expect("download_url");
        assert!(url.starts_with("http://localhost/api/v1/vaults/"), "{url}");

        let response = fetch_link(&app, link_target(url)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(bytes.len(), manual.len());
        assert!(bytes.as_ref() == manual.as_slice(), "byte for byte");
    }

    /// A `./` spelling the tools accept mints links with no `.` segment, which
    /// a client such as curl would remove before sending (#586), and an upload
    /// form that repeats the original spelling still names the link's target.
    #[tokio::test]
    async fn a_dot_slash_path_mints_links_a_client_can_redeem() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Dotted", 0).await;
        std::fs::create_dir_all(vault_root.join("Media")).expect("dir");
        std::fs::write(vault_root.join("Media/a shot.png"), b"png bytes").expect("png");

        let answer = mcp_tool_call(
            &app,
            "mcp-secret",
            "get_attachment",
            serde_json::json!({"vault_id": vault_id, "relative_path": "./Media/a shot.png"}),
        )
        .await;
        let url = answer["result"]["structuredContent"]["content"]["download_url"]
            .as_str()
            .unwrap_or_else(|| panic!("download_url in {answer:#}"));
        assert!(
            url.contains("/transfers/Media/a%20shot.png?"),
            "no dot segment: {url}"
        );
        let response = fetch_link(&app, link_target(url)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(bytes.as_ref(), b"png bytes");

        let answer = mint_upload_link(&app, &vault_id, "./Inbox/scan.pdf", false, None).await;
        let url = minted_url(&answer);
        assert!(
            url.contains("/transfers/Inbox/scan.pdf?"),
            "no dot segment: {url}"
        );
        let uploaded = app
            .clone()
            .oneshot(upload_link_request(url, Some("./Inbox/scan.pdf"), b"pdf"))
            .await
            .expect("response");
        assert_eq!(uploaded.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(vault_root.join("Inbox/scan.pdf")).expect("written"),
            b"pdf"
        );
    }

    /// Behind a TLS-terminating proxy the link carries the scheme and host the
    /// proxy reports (ADR-34), and it still redeems: the signature covers the
    /// path and query, not the origin, so the test sends it back to the router
    /// as the proxy would after stripping TLS.
    #[tokio::test]
    async fn links_minted_behind_a_proxy_use_its_forwarded_origin_and_still_redeem() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Proxied", 0).await;
        std::fs::write(vault_root.join("manual.pdf"), b"%PDF-1.7 bytes").expect("pdf");

        let answer = mcp_tool_call_with_headers(
            &app,
            "mcp-secret",
            "get_attachment",
            serde_json::json!({"vault_id": vault_id, "relative_path": "manual.pdf"}),
            &[("x-forwarded-proto", "https")],
        )
        .await;
        let url = answer["result"]["structuredContent"]["content"]["download_url"]
            .as_str()
            .expect("download_url");
        let target = url
            .strip_prefix("https://localhost")
            .unwrap_or_else(|| panic!("https on the arriving host: {url}"));
        let response = fetch_link(&app, target.to_string()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(bytes.as_ref(), b"%PDF-1.7 bytes");

        let answer = mcp_tool_call_with_headers(
            &app,
            "mcp-secret",
            "create_upload_link",
            serde_json::json!({"vault_id": vault_id, "target_relative_path": "Inbox/first.pdf"}),
            &[("x-forwarded-proto", "https")],
        )
        .await;
        let url = answer["result"]["structuredContent"]["upload_url"]
            .as_str()
            .expect("upload_url");
        assert!(url.starts_with("https://localhost/api/v1/vaults/"), "{url}");

        // Unusable forwarded values never fail the call; they fall back.
        let answer = mcp_tool_call_with_headers(
            &app,
            "mcp-secret",
            "get_attachment",
            serde_json::json!({"vault_id": vault_id, "relative_path": "manual.pdf"}),
            &[
                ("forwarded", "proto=ftp;host=\"user@evil\";;\""),
                ("x-forwarded-host", "bad host/x"),
            ],
        )
        .await;
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        let url = answer["result"]["structuredContent"]["content"]["download_url"]
            .as_str()
            .expect("download_url");
        assert!(url.starts_with("http://localhost/api/v1/vaults/"), "{url}");

        let answer = mcp_tool_call_with_headers(
            &app,
            "mcp-secret",
            "create_upload_link",
            serde_json::json!({"vault_id": vault_id, "target_relative_path": "Inbox/scan.pdf"}),
            &[
                (
                    "forwarded",
                    "for=1.2.3.4;proto=https;host=notes.example.com",
                ),
                ("x-forwarded-proto", "http"),
            ],
        )
        .await;
        let url = answer["result"]["structuredContent"]["upload_url"]
            .as_str()
            .expect("upload_url");
        let target = url
            .strip_prefix("https://notes.example.com")
            .unwrap_or_else(|| panic!("Forwarded wins: {url}"));
        let uploaded = app
            .clone()
            .oneshot(upload_link_request(target.to_string(), None, b"scan"))
            .await
            .expect("response");
        assert_eq!(uploaded.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(vault_root.join("Inbox/scan.pdf")).expect("written"),
            b"scan"
        );
    }

    /// A configured public address wins over anything a proxy forwards.
    #[tokio::test]
    async fn the_public_address_wins_over_forwarded_headers() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Pinned", 0).await;
        std::fs::write(vault_root.join("clip.png"), b"png").expect("png");
        state
            .runtime_config
            .save([(
                "HATCHDOOR_PUBLIC_URL".to_string(),
                "https://pinned.example.com".to_string(),
            )])
            .expect("public address");

        let answer = mcp_tool_call_with_headers(
            &app,
            "mcp-secret",
            "get_attachment",
            serde_json::json!({"vault_id": vault_id, "relative_path": "clip.png"}),
            &[
                ("forwarded", "proto=http;host=forwarded.example.com"),
                ("x-forwarded-host", "other.example.com"),
            ],
        )
        .await;
        let url = answer["result"]["structuredContent"]["content"]["download_url"]
            .as_str()
            .expect("download_url");
        assert!(
            url.starts_with("https://pinned.example.com/api/v1/vaults/"),
            "{url}"
        );
    }

    #[tokio::test]
    async fn a_download_link_is_refused_for_any_other_path_or_vault_and_once_revoked() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "First", 0).await;
        let (other_id, other_root) = transfer_vault(&app, &tmp, "Second", 1).await;
        std::fs::write(vault_root.join("a.png"), b"a").expect("a");
        std::fs::write(vault_root.join("b.png"), b"b").expect("b");
        std::fs::write(other_root.join("a.png"), b"other").expect("other a");

        let link = state.transfer_links.mint_download(
            &state
                .transfer_links
                .key(&state.runtime_config, "mcp-secret"),
            "http://localhost",
            parsed_vault_id(&vault_id),
            "a.png",
        );
        let query = link.url.split_once('?').expect("query").1.to_string();
        assert_eq!(
            fetch_link(&app, link.url.clone()).await.status(),
            StatusCode::OK
        );

        for target in [
            format!("/api/v1/vaults/{vault_id}/transfers/b.png?{query}"),
            format!("/api/v1/vaults/{other_id}/transfers/a.png?{query}"),
            format!("/api/v1/vaults/{vault_id}/transfers/a.png"),
        ] {
            let refused = fetch_link(&app, target.clone()).await;
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{target}");
            assert_eq!(json_body(refused).await["code"], "transfer_link_invalid");
        }

        // MCP disabled refuses every link, and enabling it again restores it.
        let save = |key: &str, value: &str| {
            state
                .runtime_config
                .save([(key.to_string(), value.to_string())])
                .expect("save")
        };
        save("HATCHDOOR_MCP_ENABLED", "false");
        let disabled = fetch_link(&app, link.url.clone()).await;
        assert_eq!(disabled.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(disabled).await["code"], "mcp_disabled");
        save("HATCHDOOR_MCP_ENABLED", "true");
        assert_eq!(
            fetch_link(&app, link.url.clone()).await.status(),
            StatusCode::OK
        );

        // A token change strands it for good, even changed back.
        save("HATCHDOOR_MCP_BEARER_TOKEN", "rotated-secret");
        save("HATCHDOOR_MCP_BEARER_TOKEN", "mcp-secret");
        let stranded = fetch_link(&app, link.url.clone()).await;
        assert_eq!(stranded.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(stranded).await["code"], "transfer_link_invalid");
    }

    #[tokio::test]
    async fn a_download_link_keeps_the_mcp_byte_ceiling_and_spends_the_tool_quota() {
        // A cheaper transport, not a larger allowance: the same ceiling and
        // the same budget as an MCP-admitted read of the asset route.
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MCP_MAX_BASE64_BYTES".to_string(),
                "8".to_string(),
            )])
            .expect("small ceiling");
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Ceiling", 0).await;
        std::fs::write(vault_root.join("small.png"), b"12345678").expect("small");
        std::fs::write(vault_root.join("big.png"), b"0123456789abcdef").expect("big");
        let mint = |path: &str| {
            state
                .transfer_links
                .mint_download(
                    &state
                        .transfer_links
                        .key(&state.runtime_config, "mcp-secret"),
                    "http://localhost",
                    parsed_vault_id(&vault_id),
                    path,
                )
                .url
        };

        let refused = fetch_link(&app, mint("big.png")).await;
        assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(json_body(refused).await["code"], "asset_too_large");

        // The refusal above spent one call of the budget, like any tool call.
        let small = mint("small.png");
        for _ in 1..crate::mcp::limits::TOOL_CALLS_PER_MINUTE {
            assert_eq!(
                fetch_link(&app, small.clone()).await.status(),
                StatusCode::OK
            );
        }
        let throttled = fetch_link(&app, small.clone()).await;
        assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(throttled.headers().contains_key("retry-after"));

        // The bearer route shares that one budget rather than having its own.
        let bearer = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/assets/small.png"))
                    .header("authorization", "Bearer mcp-secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(bearer.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn a_download_link_reaches_nothing_get_attachment_would_refuse() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            false,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Contained", 0).await;
        std::fs::write(tmp.path().join("outside.png"), b"secret").expect("outside");
        std::fs::create_dir_all(vault_root.join(".obsidian")).expect("config dir");
        std::fs::write(vault_root.join(".obsidian/shot.png"), b"noise").expect("noise");
        std::fs::write(vault_root.join("data.csv"), b"a,b").expect("unservable");

        // The link answers exactly as get_attachment does: refused with the
        // same code for escaping the Vault, a missing file, a note, and a type
        // Hatchdoor does not serve, and served alike where get_attachment
        // serves.
        for path in [
            "../outside.png",
            "missing.png",
            ".obsidian/shot.png",
            "Home.md",
            "data.csv",
        ] {
            let answer = mcp_tool_call(
                &app,
                "mcp-secret",
                "get_attachment",
                serde_json::json!({"vault_id": vault_id, "relative_path": path}),
            )
            .await;
            let refused_by_tool = answer["result"]["isError"] == true;

            let link = state.transfer_links.mint_download(
                &state
                    .transfer_links
                    .key(&state.runtime_config, "mcp-secret"),
                "http://localhost",
                parsed_vault_id(&vault_id),
                path,
            );
            let fetched = fetch_link(&app, link.url).await;
            assert_eq!(fetched.status().is_success(), !refused_by_tool, "{path}");
            if refused_by_tool {
                assert_eq!(
                    json_body(fetched).await["code"],
                    answer["result"]["structuredContent"]["code"],
                    "{path}"
                );
            }
        }
    }

    #[tokio::test]
    async fn an_upload_link_from_create_upload_link_alone_writes_its_target_once() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Uploads", 0).await;
        // At the size limit exactly (10 MiB by default).
        let payload = vec![7_u8; crate::mcp::config::DEFAULT_MAX_ATTACHMENT_BYTES as usize];

        let answer = mcp_tool_call(
            &app,
            "mcp-secret",
            "create_upload_link",
            serde_json::json!({"vault_id": vault_id, "target_relative_path": "Inbox/scan.pdf"}),
        )
        .await;
        let result = &answer["result"]["structuredContent"];
        assert_eq!(result["method"], "POST");
        assert_eq!(
            result["max_bytes"],
            crate::mcp::config::DEFAULT_MAX_ATTACHMENT_BYTES
        );
        let url = link_target(result["upload_url"].as_str().expect("upload_url"));

        let uploaded = app
            .clone()
            .oneshot(upload_link_request(url.clone(), None, &payload))
            .await
            .expect("response");
        assert_eq!(uploaded.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(vault_root.join("Inbox/scan.pdf")).expect("written"),
            payload
        );

        let again = app
            .clone()
            .oneshot(upload_link_request(url, None, b"second"))
            .await
            .expect("response");
        assert_eq!(again.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(again).await["code"], "transfer_link_spent");
    }

    #[tokio::test]
    async fn an_upload_link_is_refused_for_another_target_and_while_writes_are_off() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Targets", 0).await;
        let mint = |target: &str| {
            state
                .transfer_links
                .mint_upload(
                    &state
                        .transfer_links
                        .key(&state.runtime_config, "mcp-secret"),
                    "http://localhost",
                    parsed_vault_id(&vault_id),
                    target,
                    false,
                    crate::transfer_link::UploadRequest::default(),
                )
                .url
        };

        // Another target, either by the path or by the form's own field.
        let link = mint("in/a.png");
        let (_, query) = link.split_once('?').expect("query");
        let elsewhere = app
            .clone()
            .oneshot(upload_link_request(
                format!("/api/v1/vaults/{vault_id}/transfers/in/b.png?{query}"),
                None,
                b"x",
            ))
            .await
            .expect("response");
        assert_eq!(elsewhere.status(), StatusCode::FORBIDDEN);
        let named = app
            .clone()
            .oneshot(upload_link_request(
                mint("in/c.png"),
                Some("in/d.png"),
                b"x",
            ))
            .await
            .expect("response");
        assert_eq!(named.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(named).await["code"], "transfer_link_invalid");
        assert!(!vault_root.join("in/b.png").exists());
        assert!(!vault_root.join("in/d.png").exists());

        // Write mode off refuses the upload and the minting.
        let pending = mint("in/e.png");
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MCP_WRITE_ENABLED".to_string(),
                "false".to_string(),
            )])
            .expect("writes off");
        let off = app
            .clone()
            .oneshot(upload_link_request(pending, None, b"x"))
            .await
            .expect("response");
        assert_eq!(off.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(off).await["code"], "mcp_write_disabled");
        let minting = mcp_tool_call(
            &app,
            "mcp-secret",
            "create_upload_link",
            serde_json::json!({"vault_id": vault_id, "target_relative_path": "in/f.png"}),
        )
        .await;
        assert!(
            minting["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("HATCHDOOR_MCP_WRITE_ENABLED")),
            "{minting:#}"
        );
        assert!(!vault_root.join("in/e.png").exists());

        // MCP off refuses every link, uploads included.
        let pending = mint("in/g.png");
        state
            .runtime_config
            .save([
                (
                    "HATCHDOOR_MCP_WRITE_ENABLED".to_string(),
                    "true".to_string(),
                ),
                ("HATCHDOOR_MCP_ENABLED".to_string(), "false".to_string()),
            ])
            .expect("MCP off");
        let disabled = app
            .clone()
            .oneshot(upload_link_request(pending, None, b"x"))
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(disabled).await["code"], "mcp_disabled");
        assert!(!vault_root.join("in/g.png").exists());
    }

    #[tokio::test]
    async fn an_existing_target_is_refused_when_minted_and_again_when_redeemed() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Existing", 0).await;
        std::fs::write(vault_root.join("taken.png"), b"old").expect("taken");
        let create = |target: &'static str, overwrite: bool| {
            let app = app.clone();
            let vault_id = vault_id.clone();
            async move {
                mcp_tool_call(
                    &app,
                    "mcp-secret",
                    "create_upload_link",
                    serde_json::json!({
                        "vault_id": vault_id,
                        "target_relative_path": target,
                        "overwrite": overwrite
                    }),
                )
                .await
            }
        };

        let refused = create("taken.png", false).await;
        assert_eq!(refused["result"]["isError"], true, "{refused:#}");
        assert_eq!(
            refused["result"]["structuredContent"]["code"],
            "write_conflict"
        );

        let bad_extension = create("script.exe", false).await;
        assert_eq!(
            bad_extension["result"]["isError"], true,
            "{bad_extension:#}"
        );

        // Free when minted, taken by the time the file arrives.
        let answer = create("race.png", false).await;
        let url = link_target(
            answer["result"]["structuredContent"]["upload_url"]
                .as_str()
                .expect("upload_url"),
        );
        std::fs::write(vault_root.join("race.png"), b"first").expect("race");
        let conflict = app
            .clone()
            .oneshot(upload_link_request(url, None, b"second"))
            .await
            .expect("response");
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        assert_eq!(
            std::fs::read(vault_root.join("race.png")).expect("kept"),
            b"first"
        );

        // Replacing, when the link allows it.
        let answer = create("taken.png", true).await;
        let url = link_target(
            answer["result"]["structuredContent"]["upload_url"]
                .as_str()
                .expect("upload_url"),
        );
        let replaced = app
            .clone()
            .oneshot(upload_link_request(url, Some("taken.png"), b"new"))
            .await
            .expect("response");
        assert_eq!(replaced.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(vault_root.join("taken.png")).expect("new"),
            b"new"
        );
    }

    #[tokio::test]
    async fn an_upload_link_keeps_the_attachment_size_limit() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MAX_ATTACHMENT_BYTES".to_string(),
                "4".to_string(),
            )])
            .expect("small limit");
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Limit", 0).await;
        let link = state.transfer_links.mint_upload(
            &state
                .transfer_links
                .key(&state.runtime_config, "mcp-secret"),
            "http://localhost",
            parsed_vault_id(&vault_id),
            "big.png",
            false,
            crate::transfer_link::UploadRequest::default(),
        );
        let refused = app
            .clone()
            .oneshot(upload_link_request(link.url, None, b"12345"))
            .await
            .expect("response");
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(!vault_root.join("big.png").exists());
    }

    /// ADR-49: a write through the web API is recorded with the `web` origin.
    #[tokio::test]
    async fn a_write_through_the_web_api_has_the_web_origin() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let vault_id =
            create_vault_with_files(&app, "Notes", &tmp.path().join("notes"), &[], 0).await;
        let created = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"relative_path":"Idea.md","content":"idea"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert!(created.status().is_success(), "{}", created.status());

        let origins: Vec<_> = state
            .vaults
            .runtime(parsed_vault_id(&vault_id))
            .expect("Vault runtime")
            .write_ledger()
            .take()
            .into_iter()
            .map(|record| record.origin)
            .collect();
        assert_eq!(origins, vec![crate::git::WriteOrigin::web()]);
    }

    /// ADR-49: an upload through a link is the write of the client that asked
    /// for the link, exactly as if that client had written over MCP.
    #[tokio::test]
    async fn an_upload_through_a_link_has_the_origin_of_the_client_that_asked_for_it() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Origin", 0).await;
        let ledger = state
            .vaults
            .runtime(parsed_vault_id(&vault_id))
            .expect("Vault runtime")
            .write_ledger();
        ledger.take();

        // `mcp_tool_call` initializes as a client named "t".
        for target in ["scan.png", "Imports/Report.md"] {
            let answer = mint_upload_link(&app, &vault_id, target, false, None).await;
            let uploaded = post_upload(&app, minted_url(&answer), b"# report\n").await;
            assert!(uploaded.status().is_success(), "{target}");
            assert!(vault_root.join(target).exists());
        }

        let origins: Vec<_> = ledger
            .take()
            .into_iter()
            .map(|record| record.origin)
            .collect();
        let asking_client = crate::git::WriteOrigin::mcp(Some("t"));
        assert_eq!(origins, vec![asking_client.clone(), asking_client]);
    }

    /// #598: a `commit_summary` given to `create_upload_link` is the summary
    /// of the write the upload makes, for an attachment and a note alike,
    /// and reaches the body of the commit built from that write. A blank one
    /// adds no line, as on every other write tool.
    #[tokio::test]
    async fn an_upload_through_a_link_writes_under_the_summary_it_was_minted_with() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Summaries", 0).await;
        let ledger = state
            .vaults
            .runtime(parsed_vault_id(&vault_id))
            .expect("Vault runtime")
            .write_ledger();
        ledger.take();

        // Every kind of link: attachment create and overwrite, note create
        // and replace.
        let report_hash = crate::cache::parse::content_hash("# report\n");
        for (target, overwrite, expected_content_hash, summary) in [
            ("scan.png", false, None, "file the scan"),
            ("scan.png", true, None, "rescan"),
            ("Imports/Report.md", false, None, "import the report"),
            (
                "Imports/Report.md",
                true,
                Some(report_hash.as_str()),
                "reimport",
            ),
            ("blank.png", false, None, "  "),
        ] {
            let mut arguments = serde_json::json!({
                "vault_id": vault_id,
                "target_relative_path": target,
                "overwrite": overwrite,
                "commit_summary": summary
            });
            if let Some(hash) = expected_content_hash {
                arguments["expected_content_hash"] = serde_json::json!(hash);
            }
            let answer = mcp_tool_call(&app, "mcp-secret", "create_upload_link", arguments).await;
            let uploaded = post_upload(&app, minted_url(&answer), b"# report\n").await;
            assert!(uploaded.status().is_success(), "{target}");
            assert!(vault_root.join(target).exists());
        }

        let records = ledger.take();
        let summaries: Vec<_> = records
            .iter()
            .map(|record| record.summary.as_deref())
            .collect();
        assert_eq!(
            summaries,
            vec![
                Some("file the scan"),
                Some("rescan"),
                Some("import the report"),
                Some("reimport"),
                None
            ]
        );
        let message = crate::git::build_commit_message(&records, false);
        let body_lines: Vec<_> = message
            .lines()
            .filter(|line| line.starts_with("- "))
            .collect();
        assert_eq!(
            body_lines,
            vec![
                "- file the scan",
                "- rescan",
                "- import the report",
                "- reimport"
            ],
            "{message}"
        );
        assert_eq!(
            message.lines().last(),
            Some("Hatchdoor-Origin: mcp/t"),
            "{message}"
        );
    }

    /// `create_upload_link` called over MCP for one target, with optional
    /// `overwrite` and `expected_content_hash`.
    async fn mint_upload_link(
        app: &Router,
        vault_id: &str,
        target: &str,
        overwrite: bool,
        expected_content_hash: Option<&str>,
    ) -> serde_json::Value {
        let mut arguments = serde_json::json!({
            "vault_id": vault_id,
            "target_relative_path": target,
            "overwrite": overwrite
        });
        if let Some(hash) = expected_content_hash {
            arguments["expected_content_hash"] = serde_json::json!(hash);
        }
        mcp_tool_call(app, "mcp-secret", "create_upload_link", arguments).await
    }

    fn minted_url(answer: &serde_json::Value) -> String {
        link_target(
            answer["result"]["structuredContent"]["upload_url"]
                .as_str()
                .unwrap_or_else(|| panic!("upload_url in {answer:#}")),
        )
    }

    async fn post_upload(app: &Router, url: String, bytes: &[u8]) -> Response {
        app.clone()
            .oneshot(upload_link_request(url, None, bytes))
            .await
            .expect("response")
    }

    #[tokio::test]
    async fn a_note_upload_link_imports_a_markdown_file_whole() {
        // The #303 failure: a 599-line file that arrived 594 lines long.
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Imports", 0).await;
        let report: String = (1..=599)
            .map(|line| format!("- gap item {line}\n"))
            .collect::<String>()
            .replacen("- gap item 1\n", "# Report\n", 1);

        let answer = mint_upload_link(&app, &vault_id, "Imports/Report.md", false, None).await;
        let minted = &answer["result"]["structuredContent"];
        assert_eq!(minted["upload_kind"], "note", "{answer:#}");
        assert_eq!(minted["expected_content_hash"], serde_json::Value::Null);

        let uploaded = post_upload(&app, minted_url(&answer), report.as_bytes()).await;
        assert_eq!(uploaded.status(), StatusCode::OK);
        let written = json_body(uploaded).await;
        assert_eq!(written["slug"], "report", "{written:#}");
        assert_eq!(written["relative_path"], "Imports/Report");
        assert_eq!(
            written["content_hash"],
            crate::cache::parse::content_hash(&report)
        );
        assert_eq!(written["quality_warnings"], serde_json::json!([]));
        let on_disk = std::fs::read_to_string(vault_root.join("Imports/Report.md")).expect("note");
        assert_eq!(on_disk.lines().count(), 599);
        assert_eq!(on_disk, report);

        // Normalised as create_note normalises, and said so.
        let answer = mint_upload_link(&app, &vault_id, "Imports/Crlf.md", false, None).await;
        let uploaded =
            post_upload(&app, minted_url(&answer), b"# Crlf\r\nline one\r\nline two").await;
        assert_eq!(uploaded.status(), StatusCode::OK);
        let written = json_body(uploaded).await;
        assert_eq!(
            written["quality_warnings"],
            serde_json::json!([
                "normalized CRLF/CR line endings to LF",
                "added final newline"
            ])
        );
        assert_eq!(
            std::fs::read_to_string(vault_root.join("Imports/Crlf.md")).expect("note"),
            "# Crlf\nline one\nline two\n"
        );

        // An upper-case extension is still a note, written as named (#637).
        let answer = mint_upload_link(&app, &vault_id, "Imports/Upper.MD", false, None).await;
        assert_eq!(answer["result"]["structuredContent"]["upload_kind"], "note");
        let uploaded = post_upload(&app, minted_url(&answer), b"# Upper\n").await;
        assert_eq!(uploaded.status(), StatusCode::OK);
        assert_eq!(json_body(uploaded).await["relative_path"], "Imports/Upper");
        assert!(vault_root.join("Imports/Upper.MD").exists());
        assert!(!vault_root.join("Imports/Upper.MD.md").exists());
    }

    #[tokio::test]
    async fn a_note_upload_refuses_what_create_note_refuses_and_writes_nothing() {
        let (app, tmp, state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Refusals", 0).await;

        for (target, bytes) in [
            ("bad-utf8.md", &b"# Bad \xff\xfe text\n"[..]),
            ("nul.md", &b"# Nul\n\0\n"[..]),
        ] {
            let answer = mint_upload_link(&app, &vault_id, target, false, None).await;
            let refused = post_upload(&app, minted_url(&answer), bytes).await;
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{target}");
            assert_eq!(json_body(refused).await["code"], "invalid_write_input");
            assert!(!vault_root.join(target).exists(), "{target}");
        }

        // Noise is refused before a link exists.
        let noise = mint_upload_link(&app, &vault_id, ".obsidian/workspace.md", false, None).await;
        assert!(
            noise["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("noise-exclusion")),
            "{noise:#}"
        );
        assert!(!vault_root.join(".obsidian/workspace.md").exists());

        // Over the attachment limit, which is the only upload limit.
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MAX_ATTACHMENT_BYTES".to_string(),
                "8".to_string(),
            )])
            .expect("small limit");
        let answer = mint_upload_link(&app, &vault_id, "big.md", false, None).await;
        assert_eq!(answer["result"]["structuredContent"]["max_bytes"], 8);
        let refused = post_upload(&app, minted_url(&answer), b"# Too big for it\n").await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(!vault_root.join("big.md").exists());
    }

    #[tokio::test]
    async fn a_creating_note_link_never_replaces_a_note() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Creating", 0).await;

        let refused = mint_upload_link(&app, &vault_id, "Home.md", false, None).await;
        assert_eq!(refused["result"]["isError"], true, "{refused:#}");
        assert_eq!(
            refused["result"]["structuredContent"]["code"],
            "write_conflict"
        );

        let answer = mint_upload_link(&app, &vault_id, "Race.md", false, None).await;
        std::fs::write(vault_root.join("Race.md"), "# Theirs\n").expect("race");
        let conflict = post_upload(&app, minted_url(&answer), b"# Mine\n").await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(conflict).await["code"], "write_conflict");
        assert_eq!(
            std::fs::read_to_string(vault_root.join("Race.md")).expect("kept"),
            "# Theirs\n"
        );
    }

    #[tokio::test]
    async fn a_replacing_note_link_writes_only_under_the_current_hash() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Replacing", 0).await;
        let home = vault_root.join("Home.md");
        let current = crate::cache::parse::content_hash("# Home\n");

        // Refused at once: no hash, a stale hash, a missing note, a hash on a
        // creating link, and a hash on an attachment.
        let invalid_params = |answer: &serde_json::Value| {
            assert_eq!(answer["error"]["code"], -32602, "{answer:#}");
        };
        invalid_params(&mint_upload_link(&app, &vault_id, "Home.md", true, None).await);
        invalid_params(&mint_upload_link(&app, &vault_id, "Home.md", false, Some(&current)).await);
        invalid_params(&mint_upload_link(&app, &vault_id, "scan.png", true, Some(&current)).await);
        invalid_params(&mint_upload_link(&app, &vault_id, "scan.png", false, Some(" ")).await);
        let stale = mint_upload_link(&app, &vault_id, "Home.md", true, Some("stale")).await;
        assert_eq!(
            stale["result"]["structuredContent"]["code"], "write_conflict",
            "{stale:#}"
        );
        let missing = mint_upload_link(&app, &vault_id, "Gone.md", true, Some(&current)).await;
        assert_eq!(
            missing["result"]["structuredContent"]["code"], "note_not_found",
            "{missing:#}"
        );

        // The current hash replaces the note, and the answer chains.
        let answer = mint_upload_link(&app, &vault_id, "Home.md", true, Some(&current)).await;
        let minted = &answer["result"]["structuredContent"];
        assert_eq!(minted["upload_kind"], "note");
        assert_eq!(minted["expected_content_hash"], current);
        let replaced = post_upload(&app, minted_url(&answer), b"# Home\n\nImported.\n").await;
        assert_eq!(replaced.status(), StatusCode::OK);
        let written = json_body(replaced).await;
        assert_eq!(written["slug"], "home");
        let next = written["content_hash"].as_str().expect("hash").to_string();
        assert_eq!(
            next,
            crate::cache::parse::content_hash("# Home\n\nImported.\n")
        );

        // An edit between minting and redemption survives the upload.
        let answer = mint_upload_link(&app, &vault_id, "Home.md", true, Some(&next)).await;
        std::fs::write(&home, "# Home\n\nEdited meanwhile.\n").expect("edit");
        let conflict = post_upload(&app, minted_url(&answer), b"# Home\n\nClobber.\n").await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(conflict).await["code"], "write_conflict");
        assert_eq!(
            std::fs::read_to_string(&home).expect("kept"),
            "# Home\n\nEdited meanwhile.\n"
        );
    }

    #[tokio::test]
    async fn a_replacing_note_link_with_a_changed_hash_or_rule_is_invalid() {
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from("web-secret")),
            Some("mcp-secret".to_string()),
            true,
        );
        let (vault_id, vault_root) = transfer_vault(&app, &tmp, "Tamper", 0).await;
        let current = crate::cache::parse::content_hash("# Home\n");
        let url =
            minted_url(&mint_upload_link(&app, &vault_id, "Home.md", true, Some(&current)).await);
        let (_, query) = url.split_once('?').expect("query");
        let hash_param = query
            .split('&')
            .find(|pair| pair.starts_with("expected_content_hash="))
            .expect("hash param");
        for tampered in [
            url.replace(hash_param, "expected_content_hash=b3RoZXI"),
            url.replace("overwrite=true", "overwrite=false"),
        ] {
            let refused = post_upload(&app, tampered, b"# Swapped\n").await;
            assert_eq!(refused.status(), StatusCode::FORBIDDEN);
            assert_eq!(json_body(refused).await["code"], "transfer_link_invalid");
        }
        assert_eq!(
            std::fs::read_to_string(vault_root.join("Home.md")).expect("kept"),
            "# Home\n"
        );
    }

    /// The request span's `uri` field is the only place a request URL is
    /// logged, so a link's credential stays out of the logs if it stays out of
    /// that field. Checked on the span's own formatter rather than through a
    /// scoped subscriber, whose callsite cache makes a captured-log test flaky
    /// when tests run in parallel.
    #[test]
    fn a_link_signature_never_reaches_the_request_trace() {
        let state = RuntimeConfig::for_tests();
        let links = crate::transfer_link::TransferLinks::new();
        let vault_id: crate::vault_registry::VaultId = "00000000-0000-4000-8000-000000000001"
            .parse()
            .expect("vault id");
        for url in [
            links
                .mint_download(&links.key(&state, "t"), "http://h", vault_id, "a.png")
                .url,
            links
                .mint_upload(
                    &links.key(&state, "t"),
                    "http://h",
                    vault_id,
                    "b.png",
                    false,
                    crate::transfer_link::UploadRequest::default(),
                )
                .url,
        ] {
            let signature = url.split("signature=").nth(1).expect("signature");
            let traced = traced_uri(&url.parse().expect("uri"));
            assert!(traced.contains("signature=REDACTED"), "{traced}");
            assert!(!traced.contains(signature), "{traced}");
            assert!(
                traced.contains("expires="),
                "other parameters survive: {traced}"
            );
        }
    }

    #[tokio::test]
    async fn mcp_token_candidate_is_not_persisted_and_reveal_requires_equal_capability() {
        let (app, _tmp, state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));

        let candidate = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings/mcp-token/generate")
                    .method("POST")
                    .header("authorization", "Bearer web-secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(candidate.status(), StatusCode::OK);
        assert_eq!(candidate.headers()["cache-control"], "no-store");
        let candidate = axum::body::to_bytes(candidate.into_body(), usize::MAX)
            .await
            .expect("body");
        let candidate: serde_json::Value = serde_json::from_slice(&candidate).expect("json");
        assert_eq!(candidate["value"].as_str().map(str::len), Some(43));
        assert_eq!(
            state
                .runtime_snapshot()
                .setting("HATCHDOOR_MCP_BEARER_TOKEN")
                .expect("setting")
                .value,
            ""
        );

        let saved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .method("PATCH")
                    .header("authorization", "Bearer web-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_ENABLED":"true","HATCHDOOR_MCP_BEARER_TOKEN":"web-secret"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(saved.status(), StatusCode::OK);

        let reveal = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings/mcp-token/reveal")
                    .method("POST")
                    .header("authorization", "Bearer web-secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(reveal.status(), StatusCode::OK);
        assert_eq!(reveal.headers()["cache-control"], "no-store");

        let rotated = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .method("PATCH")
                    .header("authorization", "Bearer web-secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_MCP_BEARER_TOKEN":"mcp-secret"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(rotated.status(), StatusCode::OK);

        let hidden = app
            .oneshot(
                Request::builder()
                    .uri("/api/settings/mcp-token/reveal")
                    .method("POST")
                    .header("authorization", "Bearer web-secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    }

    /// Perform the legacy initialize handshake against the real `/mcp`
    /// transport and return the issued session ID.
    async fn initialize_mcp_session(app: &Router, token: &str) -> String {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("host", "localhost")
                    .header("accept", "application/json, text/event-stream")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
            .expect("initialize issues Mcp-Session-Id")
    }

    #[tokio::test]
    async fn mcp_route_accepts_an_authenticated_write_request_above_axums_default_limit() {
        // Axum's default request-body limit is 2 MiB. A valid write-enabled MCP
        // session may need more than that for base64 attachment data, so this
        // must reach normal JSON-RPC dispatch rather than only an auth failure.
        let (_unused_app, _tmp, state) = app_for_tests_with_state();
        state
            .runtime_config
            .save([
                ("HATCHDOOR_MCP_ENABLED".to_string(), "true".to_string()),
                (
                    "HATCHDOOR_MCP_WRITE_ENABLED".to_string(),
                    "true".to_string(),
                ),
                (
                    "HATCHDOOR_MCP_BEARER_TOKEN".to_string(),
                    "mcp-secret".to_string(),
                ),
                (
                    "HATCHDOOR_MCP_MAX_BASE64_BYTES".to_string(),
                    (2 * 1024 * 1024).to_string(),
                ),
            ])
            .expect("configure write-enabled MCP");
        let app = build_router(state, None);
        let session_id = initialize_mcp_session(&app, "mcp-secret").await;
        let body = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"padding":"{}"}}}}"#,
            "x".repeat(2 * 1024 * 1024 + 1)
        );
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("host", "localhost")
                    .header("mcp-session-id", session_id)
                    .header("accept", "application/json, text/event-stream")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer mcp-secret")
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn mcp_route_rejects_an_authenticated_read_only_body_over_its_live_limit() {
        let (_unused_app, _tmp, state) = app_for_tests_with_state();
        state
            .runtime_config
            .save([
                ("HATCHDOOR_MCP_ENABLED".to_string(), "true".to_string()),
                (
                    "HATCHDOOR_MCP_WRITE_ENABLED".to_string(),
                    "false".to_string(),
                ),
                (
                    "HATCHDOOR_MCP_BEARER_TOKEN".to_string(),
                    "mcp-secret".to_string(),
                ),
            ])
            .expect("configure read-only MCP");
        let app = build_router(state, None);
        let body = vec![b' '; crate::mcp::config::MAX_ORDINARY_MCP_REQUEST_BYTES as usize + 1];
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer mcp-secret")
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let payload = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        assert!(String::from_utf8_lossy(&payload).contains("MCP request exceeds"));
    }

    #[tokio::test]
    async fn mcp_route_rejects_unauthorized_requests_before_polling_the_body() {
        use std::convert::Infallible;
        use tokio_stream::StreamExt;

        let (app, _tmp) = app_for_tests();
        let panic_if_polled = tokio_stream::once(Ok::<_, Infallible>(axum::body::Bytes::new()))
            .then(|_| async {
                panic!("unauthorized MCP request body must not be collected");
                #[allow(unreachable_code)]
                Ok::<_, Infallible>(axum::body::Bytes::new())
            });
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .method("POST")
                    .body(Body::from_stream(panic_if_polled))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    /// ADR-38: the public manual routes answer without a token on an
    /// instance that has one, and serve the bundled manual and nothing else:
    /// no Vault name or path, no setting, no token.
    #[tokio::test]
    async fn public_manual_routes_answer_without_a_token_and_reveal_nothing_of_the_instance() {
        let web_token = "docs-route-web-token";
        let mcp_token = "docs-route-mcp-token";
        let (app, tmp, _state) = app_for_tests_with_web_and_mcp_auth_and_write_mode(
            Some(Arc::from(web_token)),
            Some(mcp_token.to_string()),
            true,
        );
        let vault_root = tmp.path().join("zanzibar-private-notes");
        create_vault_with_files_using_token(
            &app,
            "Zanzibar Private Notes",
            &vault_root,
            &[("Qwyzzle.md", "# Qwyzzle\n\nThe git launch plan.\n")],
            0,
            Some(web_token),
        )
        .await;

        let secrets = [
            "Zanzibar".to_string(),
            vault_root.to_string_lossy().into_owned(),
            tmp.path().to_string_lossy().into_owned(),
            web_token.to_string(),
            mcp_token.to_string(),
            "Qwyzzle".to_string(),
        ];
        for uri in [
            "/llms.txt",
            "/docs/index.md",
            "/docs/deploy.md",
            "/docs/home.md",
            "/docs/concepts/the-security-model.md",
            "/docs/search?q=git",
            "/docs/search?q=zanzibar%20qwyzzle",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            let body = String::from_utf8_lossy(&body);
            for secret in &secrets {
                assert!(!body.contains(secret.as_str()), "{uri} reveals {secret}");
            }
        }

        // The Vault routes beside them still want the token.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn public_manual_routes_answer_in_demo_mode() {
        for web_token in [None, Some(Arc::from("demo-web-token"))] {
            let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(web_token, true);
            for uri in [
                "/llms.txt",
                "/docs/index.md",
                "/docs/deploy.md",
                "/docs/search?q=git",
            ] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri(uri)
                            .body(Body::empty())
                            .expect("request"),
                    )
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::OK, "{uri}");
            }
        }
    }

    #[tokio::test]
    async fn router_health_route_returns_ok() {
        let (app, _tmp) = app_for_tests();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(&body[..], b"ok");
    }

    /// Both framing headers, and exactly `expected_policy` as the one CSP.
    fn assert_framing_refused(response: &Response, uri: &str, expected_policy: &str) {
        assert_eq!(
            response.headers().get(header::X_FRAME_OPTIONS),
            Some(&HeaderValue::from_static("DENY")),
            "{uri}"
        );
        let policies: Vec<_> = response
            .headers()
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .collect();
        assert_eq!(policies.len(), 1, "{uri}: {policies:?}");
        assert_eq!(policies[0], expected_policy, "{uri}");
    }

    /// #702: no other site may show Hatchdoor in a frame, so a hidden frame
    /// cannot trick a click (clickjacking). Every kind of response says so:
    /// the app's page, a note address, the API, a built asset, the health
    /// check, the manual and MCP.
    #[tokio::test]
    async fn every_response_refuses_to_be_shown_in_another_sites_frame() {
        let (app, _tmp) = app_for_tests();
        for uri in [
            "/",
            "/v/00000000-0000-4000-8000-000000000000/n/home",
            "/api/v1/vaults",
            "/assets/index.js",
            "/health",
            "/docs/index.md",
            "/llms.txt",
            "/mcp",
            "/nope",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            // No directive besides frame-ancestors.
            assert_framing_refused(&response, uri, FRAME_ANCESTORS_NONE);
        }
    }

    async fn demo_analytics_answer(state: AppState) -> Response {
        build_router(state, None)
            .oneshot(
                Request::builder()
                    .uri("/api/v1/demo/analytics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response")
    }

    /// ADR-55: a demo given its Umami script names it to the app, fresh on
    /// every page load, and the policy every response carries is unchanged.
    #[tokio::test]
    async fn a_counting_demo_names_its_umami_script_to_the_app() {
        let (_app, _tmp, mut state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        state.demo_analytics = Some(crate::config::DemoAnalytics {
            script: "https://counter.example.com/script.js".to_string(),
            website_id: "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b".to_string(),
        });
        let response = demo_analytics_answer(state).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL),
            Some(&HeaderValue::from_static("no-store"))
        );
        assert_framing_refused(&response, "/api/v1/demo/analytics", FRAME_ANCESTORS_NONE);
        assert_eq!(
            json_body(response).await,
            serde_json::json!({
                "umami": {
                    "script": "https://counter.example.com/script.js",
                    "website_id": "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b",
                }
            })
        );
    }

    #[tokio::test]
    async fn a_demo_without_a_counter_says_so() {
        let (_app, _tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let response = demo_analytics_answer(state).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            json_body(response).await,
            serde_json::json!({ "umami": null })
        );
    }

    /// Outside demo mode the address does not exist, even with a counter
    /// somehow on the state, and the policy is the one every response carries.
    #[tokio::test]
    async fn outside_demo_mode_there_is_no_analytics_address() {
        let (_app, _tmp, mut state) = app_for_tests_with_web_auth(None);
        state.demo_analytics = Some(crate::config::DemoAnalytics {
            script: "https://counter.example.com/script.js".to_string(),
            website_id: "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b".to_string(),
        });
        let response = demo_analytics_answer(state).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_framing_refused(&response, "/api/v1/demo/analytics", FRAME_ANCESTORS_NONE);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert!(
            !String::from_utf8_lossy(&body).contains("counter.example.com"),
            "the address leaked outside demo mode"
        );
    }

    /// #702: an SVG asset already carries `sandbox`, which must survive next to
    /// the framing rule rather than be replaced by it.
    #[tokio::test]
    async fn a_response_with_its_own_policy_keeps_it_and_gains_frame_ancestors() {
        let (app, tmp) = app_for_tests();
        let root = tmp.path().join("svg-vault");
        let vault_id =
            create_vault_with_files(&app, "Svg", &root, &[("diagram.svg", "<svg/>")], 0).await;
        let uri = format!("/api/v1/vaults/{vault_id}/assets/diagram.svg");
        let response = app
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_framing_refused(&response, &uri, &format!("sandbox; {FRAME_ANCESTORS_NONE}"));
    }

    #[tokio::test]
    async fn unavailable_vault_keeps_liveness_status_and_spa_available() {
        let (_app, _tmp, mut state) = app_for_tests_with_state();
        state.startup = StartupTracker::new(VaultRuntime::new(VaultSource::Local {
            vault_path: "/data/vault".into(),
        }));
        state
            .startup
            .runtime()
            .set_unavailable("vault_unreadable", "Vault could not be read.");
        let app = build_router(state, None);

        for path in ["/health", "/api/startup-status"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }

        let spa = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let spa_status = spa.status();
        let spa_body = to_bytes(spa.into_body(), usize::MAX)
            .await
            .expect("SPA body");
        assert!(
            spa_status == StatusCode::OK
                || (spa_status == StatusCode::SERVICE_UNAVAILABLE
                    && std::str::from_utf8(&spa_body)
                        .expect("SPA html")
                        .contains("Frontend not built")),
            "SPA route must reach the SPA handler rather than vault readiness middleware"
        );

        // `/api/vault-status` was retired in #183; `/api/startup-status` is
        // the remaining unauthenticated probe, and it still reports the
        // unavailable Vault as a failed start without disclosing its
        // filesystem path.
        let status = app
            .oneshot(
                Request::builder()
                    .uri("/api/startup-status")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let payload: serde_json::Value = serde_json::from_slice(
            &to_bytes(status.into_body(), usize::MAX)
                .await
                .expect("status body"),
        )
        .expect("status json");
        assert_eq!(payload["state"], "failed");
        assert!(!payload.to_string().contains("/data/vault"));
    }

    #[tokio::test]
    async fn vault_scoped_pull_only_vault_disables_mutation() {
        // The gate itself is asserted at the mutation core
        // (`vault_mutation.rs`), for every primitive and for the capability
        // probe. This is the route's mapping proof: that
        // `capability_unavailable` reaches the client as a `409`, and that the
        // capabilities route turns the same posture into its own warning.
        //
        // A Pull-only Vault's `capabilities.mutate` is false regardless of local
        // content (issue #62): no real Git remote traffic is needed to prove
        // the gate, but the registry still requires
        // `repository_path` to be a real Git working checkout to accept an
        // `existing_git` source at all.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let repository_path = tmp.path().join("pull-only-repo");
        std::fs::create_dir_all(&repository_path).expect("create repo directory");
        git2::Repository::init(&repository_path).expect("init git repo");
        std::fs::write(repository_path.join("Home.md"), "# Home\n").expect("write note");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "expected_registry_revision": 0,
                            "name": "PullOnly",
                            "enabled": true,
                            "source": {
                                "type": "existing_git",
                                "repository_path": repository_path.to_string_lossy(),
                                "repository_url": "https://example.test/vault.git",
                                "branch": null,
                                "vault_subdirectory": null,
                                "mode": "pull_only",
                            },
                            "exclude_patterns": [],
                        })
                        .to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(created.status(), StatusCode::CREATED);
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let capabilities = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(capabilities.status(), StatusCode::OK);
        let payload = json_body(capabilities).await;
        assert_eq!(payload["enabled"], false);
        assert!(
            payload["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|warning| warning
                    .as_str()
                    .unwrap_or("")
                    .contains("do not allow mutation"))
        );

        let mutation = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"relative_path":"Blocked.md","content":"no"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(mutation.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(mutation).await["code"], "capability_unavailable");
        assert!(!repository_path.join("Blocked.md").exists());
    }

    #[tokio::test]
    async fn indexing_startup_keeps_shell_live_but_blocks_vault_surfaces() {
        let (_ready_app, _tmp, state) = app_for_tests_with_state();
        state
            .startup
            .set_indexing(crate::startup::IndexingProgressSnapshot {
                notes_completed: 12,
                notes_total: 40,
                chunks_completed: 18,
                chunks_total: 70,
                tokens_completed: 4_000,
                tokens_total: 20_000,
                elapsed_seconds: 20,
            });
        let app = build_router(state, None);

        for path in ["/health", "/api/startup-status"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }

        let readiness = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(readiness.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn startup_status_exposes_human_progress_and_eta() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        state
            .startup
            .set_indexing(crate::startup::IndexingProgressSnapshot {
                notes_completed: 12,
                notes_total: 40,
                chunks_completed: 18,
                chunks_total: 70,
                tokens_completed: 4_000,
                tokens_total: 20_000,
                elapsed_seconds: 20,
            });
        let response = build_router(state, None)
            .oneshot(
                Request::builder()
                    .uri("/api/startup-status")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let payload: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(payload["state"], "indexing");
        assert_eq!(payload["notes_completed"], 12);
        assert_eq!(payload["notes_total"], 40);
        assert_eq!(payload["percent"], 20);
        assert_eq!(payload["eta_seconds"], 80);
    }

    #[tokio::test]
    async fn ready_endpoint_changes_only_after_startup_completes() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        state.startup.set_scanning();
        let app = build_router(state.clone(), None);
        let before = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(before.status(), StatusCode::SERVICE_UNAVAILABLE);

        state.startup.set_ready();
        let after = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn ready_probe_answered_not_ready_logs_no_error_or_warning() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        state.startup.set_scanning();
        let app = build_router(state, None);
        let logs = CapturedLogs::default();
        let response = {
            // Debug, so the capture also holds the line every answered request
            // logs: an empty capture would prove nothing about the levels above.
            let _dispatch = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::DEBUG));
            app.oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        };

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"not ready");
        let lines = logs.lines();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("finished processing request") && line.contains("503")),
            "{lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("ERROR") || line.contains("WARN")),
            "{lines:?}"
        );
    }

    #[tokio::test]
    async fn ready_probe_exemption_leaves_other_server_errors_logged_as_errors() {
        // The same status the readiness probe answers with, from a route that
        // is not the probe: a Vault whose directory has gone missing.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("materializing");
        let vault_id = create_vault_with_files(&app, "Materializing", &vault_root, &[], 0).await;
        std::fs::remove_dir_all(&vault_root).expect("remove vault directory");
        let logs = CapturedLogs::default();
        let response = {
            let _dispatch = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
            app.oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/assets/diagram.png"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        };

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let lines = logs.lines();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("ERROR") && line.contains("503")),
            "{lines:?}"
        );
    }

    async fn ready_status(state: &AppState) -> StatusCode {
        build_router(state.clone(), None)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    async fn startup_state(state: &AppState) -> String {
        let response = build_router(state.clone(), None)
            .oneshot(
                Request::builder()
                    .uri("/api/startup-status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let payload: serde_json::Value = serde_json::from_slice(&body).expect("json");
        payload["state"].as_str().expect("state").to_string()
    }

    /// A stalled download fails setup with a message naming the stall, and
    /// releases the claim so `POST /api/model/retry` is taken with no
    /// restart (#642).
    #[tokio::test]
    async fn a_stalled_download_fails_setup_and_retry_is_accepted() {
        let (app, _tmp, state) = app_for_tests_with_state();
        state.model_setup.decline_gemma().expect("select Nomic");
        // A download in flight holds the setup claim.
        state.model_setup_started.store(true, Ordering::Release);
        state
            .startup
            .set_downloading(crate::model_setup::NOMIC_MODEL_ID, None, None);
        // While the claim is held, a retry is refused: the #642 dead end.
        let refused = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/model/retry")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(refused.status(), StatusCode::CONFLICT);

        record_model_setup_failure(
            &state,
            &SetupFailure::Download(crate::model_setup::FetchFailure::Stalled(
                crate::model_setup::DOWNLOAD_STALL_AFTER,
            )),
        );

        let status = state.startup.status();
        assert_eq!(status.state, "failed");
        assert!(
            status
                .message
                .as_deref()
                .is_some_and(|m| m.contains("stalled")),
            "{:?}",
            status.message
        );
        assert!(!state.model_setup_started.load(Ordering::Acquire));
        let retried = app
            .oneshot(
                Request::builder()
                    .uri("/api/model/retry")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(retried.status(), StatusCode::ACCEPTED);
    }

    /// A fresh install has no Vaults (ADR-40), so no Index turn follows model
    /// setup. `/ready` turns 200 when the model has loaded (#453).
    #[tokio::test]
    async fn ready_endpoint_turns_ready_after_model_setup_with_no_vaults() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        state.startup.set_terms_required();
        assert_eq!(ready_status(&state).await, StatusCode::SERVICE_UNAVAILABLE);
        state
            .startup
            .set_downloading("EmbeddingGemma 300M Q4", None, None);
        assert_eq!(ready_status(&state).await, StatusCode::SERVICE_UNAVAILABLE);

        finish_model_setup(&state);

        assert_eq!(ready_status(&state).await, StatusCode::OK);
        assert_eq!(startup_state(&state).await, "ready");
        assert!(
            !state.model_setup_started.load(Ordering::Acquire),
            "the model-setup claim is released, as it is when a Vault's first index settles"
        );
    }

    /// The first Vault added after readiness does not take the instance back
    /// out of it: `/ready` stays 200 while that Vault indexes (#453, #326).
    #[tokio::test]
    async fn ready_endpoint_stays_ready_when_the_first_vault_is_added() {
        let (app, tmp, state, mut worker) = app_for_tests_with_worker(None, false);
        state.startup.set_downloading("search model", None, None);
        finish_model_setup(&state);
        assert_eq!(ready_status(&state).await, StatusCode::OK);

        let vault_id = create_vault_with_files(
            &app,
            "First",
            &tmp.path().join("first"),
            &[("One.md", "# One\n\nfirst note")],
            0,
        )
        .await;
        assert_eq!(state.vaults.active_vault_ids().len(), 1);
        assert_eq!(
            ready_status(&state).await,
            StatusCode::OK,
            "{vault_id} has not indexed yet, and the instance is still ready"
        );

        // Its first Index turn, run the way the dispatch loop runs it.
        let executor = VaultWorkExecutor::from_state(&state);
        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            worker.run_next(|request| executor.run(request)),
        )
        .await
        .expect("the new Vault's Index turn is queued")
        .expect("Index turn");
        executor.publish_outcome(&outcome);
        outcome.result.expect("Index turn succeeds");

        assert_eq!(ready_status(&state).await, StatusCode::OK);
        assert_eq!(startup_state(&state).await, "ready");
    }

    /// A registry that needs operator recovery activates no Vault and can
    /// serve nothing: `/ready` keeps answering 503 after the model loads, so
    /// a waiting script does not carry on (#453).
    #[tokio::test]
    async fn ready_endpoint_stays_not_ready_while_the_registry_needs_recovery() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        let registry_path = state.vault_registry.path().to_path_buf();
        std::fs::create_dir_all(registry_path.parent().expect("state directory"))
            .expect("create state directory");
        std::fs::write(&registry_path, "not a registry").expect("write a corrupt registry");
        assert!(matches!(
            state.vault_registry.load().expect("load registry"),
            VaultRegistryState::Recovery(_)
        ));
        state.startup.set_downloading("search model", None, None);

        finish_model_setup(&state);

        assert_eq!(ready_status(&state).await, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(startup_state(&state).await, "scanning");
    }

    /// Once the collection has settled, a later Index turn's progress is one
    /// Vault's upkeep: `/ready` keeps answering 200 through it (#326).
    #[tokio::test]
    async fn ready_endpoint_stays_ready_through_a_routine_reindex() {
        let (_app, _tmp, state) = app_for_tests_with_state();
        let vault_id = crate::vault_registry::VaultId::generate().expect("vault id");
        state.startup.set_ready();
        state.startup.report_indexing_progress(
            vault_id,
            crate::startup::IndexingProgressSnapshot {
                notes_completed: 1,
                notes_total: 2,
                chunks_completed: 1,
                chunks_total: 2,
                tokens_completed: 10,
                tokens_total: 20,
                elapsed_seconds: 1,
            },
            vec![crate::startup::IndexingParticipant {
                vault_id,
                settled: false,
            }],
        );
        let readiness = build_router(state, None)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(readiness.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn vault_scoped_resolve_batch_marks_archived_notes() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("archiving");
        let vault_id = create_vault_with_files(
            &app,
            "Archiving",
            &vault_root,
            &[
                ("Home.md", "# Home\n"),
                ("90-archive/Old Setup.md", "# Old Setup\n"),
            ],
            0,
        )
        .await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/resolve-batch"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"targets":["Home","90-archive/Old Setup"]}"#))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        let results = payload["results"].as_array().expect("results array");

        let home = results
            .iter()
            .find(|r| r["target"] == "Home")
            .expect("home result");
        assert_eq!(home["archived"], false, "Home should not be archived");

        let archived = results
            .iter()
            .find(|r| r["target"] == "90-archive/Old Setup")
            .expect("archived result");
        assert_eq!(
            archived["archived"], true,
            "90-archive note should be archived"
        );
    }

    #[tokio::test]
    async fn vault_scoped_resolve_batch_resolves_obsidian_style_asset_targets() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("obsidian");
        let vault_id = create_vault_with_files(
            &app,
            "Obsidian",
            &vault_root,
            &[
                ("97_Notes/Some note.md", "![[Some document.pdf]]\n"),
                ("98_Attachments/Some document.pdf", "%PDF-1.4\n"),
            ],
            0,
        )
        .await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/resolve-batch"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"targets":[],"asset_targets":["Some document.pdf","Absent.png"],"note_path":"97_Notes/Some note"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        let results = payload["asset_results"]
            .as_array()
            .expect("asset results array");

        let found = results
            .iter()
            .find(|result| result["target"] == "Some document.pdf")
            .expect("pdf result");
        assert_eq!(found["path"], "98_Attachments/Some document.pdf");

        let absent = results
            .iter()
            .find(|result| result["target"] == "Absent.png")
            .expect("absent result");
        assert!(
            absent["path"].is_null(),
            "an unresolvable asset stays null so the client can render it missing"
        );
    }

    #[tokio::test]
    async fn vault_scoped_resolve_batch_resolves_markdown_note_links_by_path() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("markdown");
        let vault_id = create_vault_with_files(
            &app,
            "Markdown",
            &vault_root,
            &[
                (
                    "00-inbox/Home.md",
                    "[x](../20-projects/Beacon%20Launch.md)\n",
                ),
                ("20-projects/Beacon Launch.md", "# Beacon\n"),
                ("a/Plan.md", "a\n"),
                ("b/Plan.md", "b\n"),
            ],
            0,
        )
        .await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/resolve-batch"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"targets":[],"note_link_targets":["../20-projects/Beacon%20Launch.md","../b/Plan.md","Nope.md"],"note_path":"00-inbox/Home"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        assert_eq!(payload["results"], serde_json::json!([]));
        let results = payload["note_link_results"]
            .as_array()
            .expect("note link results array");
        assert_eq!(results.len(), 3);
        assert_eq!(results[0]["slug"], "beacon-launch");
        assert_eq!(results[0]["archived"], false);
        assert_eq!(
            results[1]["slug"], "plan-2",
            "a path names its own folder's note, never the first namesake"
        );
        assert!(results[2]["slug"].is_null());
    }

    #[tokio::test]
    async fn vault_scoped_resolve_batch_oversized_json_body_reports_413_not_400() {
        // Finding 3 (#101): `vault_scoped_resolve_batch_handler` imports the
        // shared `json_rejection_response` from `vaults.rs`, which used to
        // flatten every JSON rejection to 400, losing a length-limit
        // rejection's real 413.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id =
            create_vault_with_files(&app, "Notes", &tmp.path().join("notes"), &[], 0).await;
        let big_targets: Vec<String> = std::iter::repeat_n("x".repeat(64), 60_000).collect();
        let body = serde_json::json!({ "targets": big_targets }).to_string();
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/resolve-batch"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn web_token_guards_api_routes_but_not_health_or_spa() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret-token")));
        let guarded_route = "/api/v1/vaults/00000000-0000-4000-8000-000000000000/notes/home";

        let no_token = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(guarded_route)
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);

        let model_setup_without_token = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/model/retry")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(model_setup_without_token.status(), StatusCode::UNAUTHORIZED);

        // Authorized but the Vault does not exist: proves the token gate was
        // satisfied rather than short-circuiting before the handler ran.
        let with_header = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(guarded_route)
                    .method("GET")
                    .header("authorization", "Bearer secret-token")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(with_header.status(), StatusCode::NOT_FOUND);

        let with_query = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("{guarded_route}?access_token=secret-token"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        // #703: an ordinary JSON read takes the header only.
        assert_eq!(with_query.status(), StatusCode::UNAUTHORIZED);

        let health = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(health.status(), StatusCode::OK);

        let root = app
            .oneshot(
                Request::builder()
                    .uri("/")
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_ne!(root.status(), StatusCode::UNAUTHORIZED);
    }

    /// #703: the web token rides in `?access_token=` only on the routes the
    /// browser reaches without a header (`QUERY_TOKEN_ROUTES`); everywhere else
    /// a query-only token gets `401`, and the header works on every route.
    #[tokio::test]
    async fn the_query_token_works_on_the_header_less_routes_only() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret-token")));
        let vault = "00000000-0000-4000-8000-000000000000";
        let send = |method: &'static str, uri: String, header: bool| {
            let app = app.clone();
            async move {
                let mut request = Request::builder().method(method).uri(uri);
                if header {
                    request = request.header("authorization", "Bearer secret-token");
                }
                app.oneshot(request.body(Body::empty()).expect("request"))
                    .await
                    .expect("response")
                    .status()
            }
        };

        let allowed = [
            format!("/api/v1/vaults/{vault}/assets/diagram.png"),
            format!("/api/v1/vaults/{vault}/notes/home/download"),
            "/api/v1/vaults/events".to_string(),
        ];
        let refused = [
            ("POST", format!("/api/v1/vaults/{vault}/notes")),
            ("PUT", format!("/api/v1/vaults/{vault}/notes/home")),
            ("POST", "/api/settings/web-token/reveal".to_string()),
            ("GET", format!("/api/v1/vaults/{vault}/notes/home")),
            ("GET", "/api/settings".to_string()),
        ];

        for uri in &allowed {
            let status = send("GET", format!("{uri}?access_token=secret-token"), false).await;
            assert_ne!(status, StatusCode::UNAUTHORIZED, "query token on GET {uri}");
            // The token is still checked there.
            let wrong = send("GET", format!("{uri}?access_token=wrong"), false).await;
            assert_eq!(
                wrong,
                StatusCode::UNAUTHORIZED,
                "wrong query token on GET {uri}"
            );
        }
        for (method, uri) in &refused {
            let status = send(method, format!("{uri}?access_token=secret-token"), false).await;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "query token on {method} {uri}"
            );
        }
        for (method, uri) in allowed
            .iter()
            .map(|uri| ("GET", uri.clone()))
            .chain(refused.iter().cloned())
        {
            let status = send(method, uri.clone(), true).await;
            assert_ne!(
                status,
                StatusCode::UNAUTHORIZED,
                "header token on {method} {uri}"
            );
        }
    }

    #[tokio::test]
    async fn post_start_model_choice_is_rejected_without_persisting_a_new_selection() {
        let (app, _tmp, state) = app_for_tests_with_state();
        assert_eq!(state.model_setup.selected(), SelectedModel::TermsRequired);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/model/accept-gemma")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            state.model_setup.selected(),
            SelectedModel::TermsRequired,
            "a rejected post-start request must not persist a model the runtime did not adopt"
        );
    }

    #[tokio::test]
    async fn settings_routes_require_web_auth_and_are_absent_in_demo_mode() {
        let (protected, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let unauthenticated = protected
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
        let authenticated = protected
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("authorization", "Bearer web-secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(authenticated.status(), StatusCode::OK);

        // #183 retired the two instance-wide consoles and the three routes
        // that fed them. They are gone from the router, so a credential that
        // opens `/api/settings` still finds nothing at any of them, and the
        // unauthenticated probe surface no longer includes `/api/vault-status`.
        for path in ["/api/index-status", "/api/git-status", "/api/vault-status"] {
            let retired = protected
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("authorization", "Bearer web-secret")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(retired.status(), StatusCode::NOT_FOUND, "{path}");
        }
        // `/api/startup-status` is the probe that remains, and it is still
        // reachable without a credential.
        let startup_status = protected
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/startup-status")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(startup_status.status(), StatusCode::OK);
        assert_eq!(startup_status.headers()["cache-control"], "no-store");

        let (demo, _tmp, _) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        for path in [
            "/api/settings",
            "/api/index-status",
            "/api/git-status",
            "/api/vault-status",
        ] {
            let absent = demo
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(absent.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }

    /// The reindex consequence is still the server's to demand, and the new
    /// values are still durable before any rebuilding starts. What changed
    /// (#181) is what a confirmed save then does: it requests one Index turn
    /// per active Vault through the shared work coordinator instead of the
    /// legacy instance-wide rebuild, which #185 deleted outright. Asserted
    /// here over the real route with a registered Vault; the queueing rules
    /// themselves (one turn per *active* Vault, none for a disabled one) are
    /// proven in `handlers::settings::tests`.
    #[tokio::test]
    async fn reindex_settings_require_confirmation_and_persist_over_the_collection_lane() {
        let (app, tmp, state, mut worker) = app_for_tests_with_worker(None, false);
        let vault_id = create_vault_with_files(
            &app,
            "Reindexed",
            &tmp.path().join("reindexed"),
            &[("Home.md", "# Home\n")],
            0,
        )
        .await;
        let vault_id: crate::vault_registry::VaultId = vault_id.parse().expect("Vault id");
        // Activation queues this Vault's first Index turn; run it out, so the
        // assertion below can only be satisfied by the settings save itself.
        drain_queued_turns(&mut worker).await;
        assert!(
            !state
                .vault_work
                .has_work(vault_id, crate::vault_work::VaultWorkKind::Index),
            "precondition: no Index turn is pending before the save"
        );

        let missing_confirmation = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_EMBED_LAYERS":"false"}}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(missing_confirmation.status(), StatusCode::CONFLICT);
        let missing_confirmation_body =
            axum::body::to_bytes(missing_confirmation.into_body(), usize::MAX)
                .await
                .expect("body");
        let missing_confirmation_json: serde_json::Value =
            serde_json::from_slice(&missing_confirmation_body).expect("json");
        assert_eq!(
            missing_confirmation_json["confirmation_required"],
            "reindex"
        );

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"HATCHDOOR_EMBED_LAYERS":"false"},"confirm":["reindex"]}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            state
                .runtime_snapshot()
                .setting("HATCHDOOR_EMBED_LAYERS")
                .expect("setting")
                .value,
            "false"
        );
        assert!(
            state
                .vault_work
                .has_work(vault_id, crate::vault_work::VaultWorkKind::Index),
            "a confirmed indexing save must request an Index turn for the active Vault"
        );
    }

    /// Nothing reads a retired setting, and before #644 a saved value the old
    /// startup checks refused made the next start exit. A save of one is now
    /// refused with a field error naming it as retired: nothing is stored, no
    /// reindex is queued, and no repository is created.
    #[tokio::test]
    async fn saving_a_retired_setting_is_refused_and_stores_nothing() {
        let (app, tmp, state, mut worker) = app_for_tests_with_worker(None, false);
        let vault_root = tmp.path().join("retired");
        let vault_id =
            create_vault_with_files(&app, "Retired", &vault_root, &[("Home.md", "# Home\n")], 0)
                .await;
        let vault_id: crate::vault_registry::VaultId = vault_id.parse().expect("Vault id");
        drain_queued_turns(&mut worker).await;

        for (key, body) in [
            (
                "HATCHDOOR_GIT_SYNC_ENABLED",
                r#"{"updates":{"HATCHDOOR_GIT_SYNC_ENABLED":"remote"}}"#,
            ),
            (
                "HATCHDOOR_EXCLUDE",
                r#"{"updates":{"HATCHDOOR_EXCLUDE":"drafts/, notes/[z-a]"},"confirm":["reindex"]}"#,
            ),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/settings")
                        .method("PATCH")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{key}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
            assert_eq!(json["fields"][0]["key"], key);
            assert!(
                json["fields"][0]["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("retired")),
                "{json}"
            );
            assert_eq!(
                state
                    .runtime_snapshot()
                    .setting(key)
                    .expect("still listed")
                    .source,
                crate::runtime_config::SettingSource::Default,
                "{key}: nothing is stored"
            );
        }
        assert!(
            !state
                .vault_work
                .has_work(vault_id, crate::vault_work::VaultWorkKind::Index),
            "a refused save queues no reindex"
        );
        assert!(!vault_root.join(".git").exists());
    }

    #[tokio::test]
    async fn vault_scoped_write_capabilities_route_reports_enabled() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id =
            create_vault_with_files(&app, "Writable", &tmp.path().join("writable"), &[], 0).await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        assert_eq!(payload["vault_id"], vault_id);
        assert_eq!(payload["enabled"], true);
        assert_eq!(
            payload.get("atomic_swap_warning_index"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            payload["atomic_compare_and_swap"], true,
            "an ordinary filesystem commits a save in one step (#345)"
        );
        assert!(
            payload["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|warning| warning.as_str().unwrap_or("").contains("unauthenticated"))
        );
        assert!(
            payload["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .all(|warning| !warning
                    .as_str()
                    .unwrap_or("")
                    .contains("cannot swap two files")),
            "and says nothing about a weakness it does not have"
        );
    }

    /// The route is where a browser learns that this Vault saves with weaker
    /// protection than usual, so both halves of that answer, the field and
    /// the sentence, are part of the contract (#345).
    #[tokio::test]
    async fn vault_scoped_write_capabilities_route_reports_a_degraded_filesystem() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("degraded");
        let vault_id = create_vault_with_files(&app, "Degraded", &vault_root, &[], 0).await;
        crate::rename_flags::force_unsupported_for_tests(&vault_root);

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        assert_eq!(
            payload["enabled"], true,
            "the Vault is still writable, just not atomically"
        );
        assert_eq!(payload["atomic_compare_and_swap"], false);
        assert_eq!(payload["atomic_swap_warning_index"], 1);
        assert!(
            payload["warnings"][1]
                .as_str()
                .unwrap_or("")
                .contains("cannot swap two files in one step")
        );
    }

    #[tokio::test]
    async fn vault_scoped_write_capabilities_requires_web_token() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret-token")));
        let vault_id = create_vault_with_files_using_token(
            &app,
            "Writable",
            &tmp.path().join("writable"),
            &[],
            0,
            Some("secret-token"),
        )
        .await;

        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .method("GET")
                    .header("authorization", "Bearer secret-token")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(authorized.status(), StatusCode::OK);

        let payload = json_body(authorized).await;
        assert_eq!(payload["enabled"], true);
        assert!(payload["warnings"].as_array().expect("warnings").is_empty());
    }

    #[tokio::test]
    async fn demo_mode_hides_model_selection_endpoints() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/model/retry")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn vault_scoped_write_capabilities_reports_disabled_for_read_only_vault() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("read-only");
        let vault_id = create_vault_with_files(&app, "ReadOnly", &vault_root, &[], 0).await;
        let original_permissions = std::fs::metadata(&vault_root)
            .expect("vault metadata")
            .permissions();
        let mut read_only_permissions = original_permissions.clone();
        read_only_permissions.set_readonly(true);
        std::fs::set_permissions(&vault_root, read_only_permissions).expect("make vault read-only");

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/write-capabilities"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        std::fs::set_permissions(&vault_root, original_permissions)
            .expect("restore vault permissions");

        assert_eq!(response.status(), StatusCode::OK);
        let payload = json_body(response).await;
        assert_eq!(payload["enabled"], false);
        assert_eq!(
            payload.get("atomic_swap_warning_index"),
            Some(&serde_json::Value::Null)
        );
        assert_ne!(
            payload["atomic_compare_and_swap"], false,
            "a read-only Vault has its own reason to report and must never be \
             blamed on its filesystem (#345)"
        );
        assert!(
            payload["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|warning| warning.as_str().unwrap_or("").contains("not writable"))
        );
        assert!(
            payload["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .all(|warning| !warning
                    .as_str()
                    .unwrap_or("")
                    .contains("writes are enabled"))
        );
    }

    #[tokio::test]
    async fn vault_scoped_uploads_attachment_into_vault() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("attachments");
        let vault_id = create_vault_with_files(&app, "Attachments", &vault_root, &[], 0).await;
        let boundary = "hatchdoor-test-boundary";
        let body = format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
             Attachments/pasted.png\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"pasted.png\"\r\n\
             Content-Type: image/png\r\n\r\n"
        )
        .into_bytes()
        .into_iter()
        .chain(b"png-bytes".iter().copied())
        .chain(format!("\r\n--{boundary}--\r\n").into_bytes())
        .collect::<Vec<_>>();

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/attachments"))
                    .method("POST")
                    .header(
                        "content-type",
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let json = json_body(response).await;
        assert_eq!(json["vault_id"], vault_id);
        assert_eq!(
            json["attachment"]["relative_path"],
            "Attachments/pasted.png"
        );
        assert_eq!(json["attachment"]["size_bytes"], 9);
        assert_eq!(
            std::fs::read(vault_root.join("Attachments/pasted.png")).expect("file"),
            b"png-bytes"
        );
    }

    #[tokio::test]
    async fn vault_scoped_attachment_accepts_upload_between_2mb_and_configured_max() {
        // The default McpConfig caps attachments at 10 MB. A 3 MB upload is well
        // within that, but exceeds axum's built-in 2 MB body limit — without an
        // explicit DefaultBodyLimit the framework rejects it before the handler
        // (and its real size check) ever runs.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("big-attachments");
        let vault_id = create_vault_with_files(&app, "BigAttachments", &vault_root, &[], 0).await;
        let boundary = "hatchdoor-test-boundary";
        let file_bytes = vec![b'x'; 3 * 1024 * 1024];
        let body = format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
             Attachments/big.png\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"big.png\"\r\n\
             Content-Type: image/png\r\n\r\n"
        )
        .into_bytes()
        .into_iter()
        .chain(file_bytes.iter().copied())
        .chain(format!("\r\n--{boundary}--\r\n").into_bytes())
        .collect::<Vec<_>>();

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/attachments"))
                    .method("POST")
                    .header(
                        "content-type",
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(vault_root.join("Attachments/big.png"))
                .expect("file")
                .len(),
            3 * 1024 * 1024
        );
    }

    #[tokio::test]
    async fn vault_attachment_route_enforces_a_lowered_live_limit_while_reading_the_field() {
        // Regression for the R06 upload bound: the limit must be bound from the
        // live snapshot *before* the field is consumed, so lowering it takes
        // effect immediately rather than after the bytes are already buffered.
        // `attachment_upload_request` sends a 9-byte file.
        let (app, tmp, state) = app_for_tests_with_state();
        let vault_root = tmp.path().join("attachments");
        let vault_id = create_vault_with_files(&app, "Attachments", &vault_root, &[], 0).await;
        state
            .runtime_config
            .save([(
                "HATCHDOOR_MAX_ATTACHMENT_BYTES".to_string(),
                "8".to_string(),
            )])
            .expect("lower live attachment limit");

        let response = app
            .oneshot(attachment_upload_request(
                &vault_id,
                "Attachments/limited.png",
                None,
            ))
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(!vault_root.join("Attachments/limited.png").exists());
    }

    #[tokio::test]
    async fn vault_scoped_note_read_carries_frontmatter_metadata() {
        // The mapping proof that the HTTP read serialises the metadata the
        // read core fills (#521); the three cases are asserted at the core.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id = create_vault_with_files(
            &app,
            "Notes",
            &tmp.path().join("notes"),
            &[
                (
                    "Home.md",
                    "---\ntags: [Project/Active]\naliases: [Base]\ndue: 2026-09-01\n---\n# Home\n",
                ),
                ("Plain.md", "# Plain\n"),
                ("Broken.md", "---\ntags: [unclosed\n---\n# Broken\n"),
            ],
            0,
        )
        .await;
        let read = async |slug: &str| {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{vault_id}/notes/{slug}"))
                        .method("GET")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
            json_body(response).await
        };

        assert_eq!(
            read("home").await["note"]["metadata"],
            serde_json::json!({
                "tags": ["project/active"],
                "aliases": ["Base"],
                "properties": {"due": "2026-09-01"},
            })
        );
        assert_eq!(
            read("plain").await["note"]["metadata"],
            serde_json::json!({"tags": [], "aliases": [], "properties": {}})
        );
        assert_eq!(
            read("broken").await["note"]["metadata"],
            serde_json::Value::Null
        );
    }

    #[tokio::test]
    async fn vault_scoped_update_note_rejects_stale_hash() {
        // The mapping proof for `write_conflict`, which every hash-checked
        // route shares; the concurrency rule itself is asserted at the
        // mutation core (`vault_mutation.rs`).
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id = create_vault_with_files(
            &app,
            "Notes",
            &tmp.path().join("notes"),
            &[("Home.md", "# Home\n")],
            0,
        )
        .await;

        let note_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let hash = json_body(note_response).await["note"]["content_hash"]
            .as_str()
            .expect("hash")
            .to_string();

        let update = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r##"{{"content":"# Home\nupdated\n","expected_content_hash":"{hash}"}}"##
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(update.status(), StatusCode::OK);
        assert_eq!(json_body(update).await["vault_id"], vault_id);

        let stale = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r##"{{"content":"# Home\nstale overwrite\n","expected_content_hash":"{hash}"}}"##
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(stale).await["code"], "write_conflict");
    }

    #[tokio::test]
    async fn vault_scoped_update_note_refuses_a_slug_that_moved_to_another_file() {
        // #627: the wire proof for `expected_relative_path`. `a/Plan` sorts
        // first, so it holds `plan`; a write meant for `z/Plan` sent to that
        // slug is refused rather than landing in `a/Plan`.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let notes = tmp.path().join("notes");
        let vault_id = create_vault_with_files(
            &app,
            "Notes",
            &notes,
            &[("z/Plan.md", "body\n"), ("a/Plan.md", "body\n")],
            0,
        )
        .await;

        let note_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/plan"))
                    .method("GET")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let note = json_body(note_response).await["note"].clone();
        assert_eq!(note["relative_path"], "a/Plan");
        let hash = note["content_hash"].as_str().expect("hash").to_string();

        let moved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/plan"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r##"{{"content":"typed\n","expected_content_hash":"{hash}","expected_relative_path":"z/Plan"}}"##
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(moved.status(), StatusCode::CONFLICT);
        let body = json_body(moved).await;
        assert_eq!(body["code"], "note_moved");
        assert_eq!(body["retryable"], false);
        assert_eq!(
            std::fs::read_to_string(notes.join("a/Plan.md")).expect("read"),
            "body\n"
        );

        let matching = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/plan"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r##"{{"content":"typed\n","expected_content_hash":"{hash}","expected_relative_path":"a/Plan"}}"##
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(matching.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn vault_scoped_update_note_rejects_payload_missing_expected_hash() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id = create_vault_with_files(
            &app,
            "Notes",
            &tmp.path().join("notes"),
            &[("Home.md", "# Home\n")],
            0,
        )
        .await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(r##"{"content":"# Home\nupdated\n"}"##))
                    .expect("request"),
            )
            .await
            .expect("response");

        // Well-formed JSON missing a required field is a 422 (Unprocessable
        // Entity) — the real status axum's Json extractor reports. write_payload
        // preserves it instead of masking every rejection as 400.
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn vault_scoped_create_note_oversized_json_body_reports_413_not_400() {
        // A JSON write body over axum's 2 MB limit is a length-limit rejection
        // (413), not a malformed-body one (400). write_payload must preserve the
        // rejection's real status for clients/proxies that key off status codes.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id =
            create_vault_with_files(&app, "Notes", &tmp.path().join("notes"), &[], 0).await;
        let big = "x".repeat(3 * 1024 * 1024);
        let body = format!(r#"{{"relative_path":"Big.md","content":"{big}"}}"#);
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn create_vault_oversized_json_body_reports_413_not_400() {
        // Finding 3 (#101): `json_rejection_response` (vaults.rs), shared by
        // create/edit-Vault and resolve-batch, used to flatten every JSON
        // rejection to 400, losing a length-limit rejection's real 413 —
        // unlike note-mutation routes' own `write_payload`, proven above.
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        let big = "x".repeat(3 * 1024 * 1024);
        let body = serde_json::json!({
            "expected_registry_revision": 0,
            "name": big,
            "enabled": true,
            "source": {"type": "local", "path": "/tmp/oversized-vault-body-test"},
        })
        .to_string();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn vault_scoped_archive_note_rejects_a_vault_owned_noise_path() {
        // Every write target is checked against the Vault's own exclude
        // patterns, and the refusal itself is asserted once at the mutation
        // core's interface (`vault_mutation.rs`), for every primitive. This
        // is the route's mapping proof: `noise_excluded_write` reaches the
        // client as a `400` with its code intact, and nothing was written.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("noise-archive");
        std::fs::create_dir_all(&vault_root).expect("create vault directory");
        std::fs::write(vault_root.join("Home.md"), "# Home\n").expect("write note");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "expected_registry_revision": 0,
                            "name": "NoiseArchive",
                            "enabled": true,
                            "source": {"type": "local", "path": vault_root.to_string_lossy()},
                            "exclude_patterns": ["90-archive/"],
                        })
                        .to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();
        let hash = crate::cache::parse::content_hash("# Home\n");

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home/archive"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"expected_content_hash":"{hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(response).await["code"], "noise_excluded_write");
        assert!(vault_root.join("Home.md").exists());
        assert!(!vault_root.join("90-archive/Home.md").exists());
    }

    #[tokio::test]
    async fn a_rename_a_non_utf8_backlink_cannot_follow_is_refused_with_its_own_code() {
        // #360: the refusal reaches an HTTP caller as a 409 under its own
        // code, naming the note, rather than as a sanitized internal error.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let root = tmp.path().join("latin1");
        std::fs::create_dir_all(&root).expect("vault directory");
        std::fs::write(root.join("Latin1.md"), b"[[Target]] caf\xe9").expect("latin-1 note");
        let vault_id =
            create_vault_with_files(&app, "Latin1", &root, &[("Target.md", "target")], 0).await;
        let hash = crate::cache::parse::content_hash("target");

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/target/rename"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"new_title":"Renamed","expected_content_hash":"{hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = json_body(response).await;
        assert_eq!(body["code"], "link_rewrite_unsupported", "{body:#}");
        assert_eq!(body["retryable"], false);
        assert!(
            body["message"]
                .as_str()
                .is_some_and(|message| message.contains("'Latin1'")
                    && message.contains("Nothing was written")),
            "{body:#}"
        );
        assert!(root.join("Target.md").exists());
        assert!(!root.join("Renamed.md").exists());
    }

    #[tokio::test]
    async fn vault_scoped_creates_renames_moves_archives_and_deletes_note() {
        // One status-and-envelope mapping pass over all five note routes.
        // What each mutation does to the Vault is asserted at the mutation
        // core (`vault_mutation.rs`); what this proves is that each route
        // reaches it and shapes its outcome into the documented body.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id =
            create_vault_with_files(&app, "Lifecycle", &tmp.path().join("lifecycle"), &[], 0).await;

        let create = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r##"{"relative_path":"Projects/New Note.md","content":"# New Note\n"}"##,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(create.status(), StatusCode::OK);
        let created = json_body(create).await;
        let created_object = created.as_object().expect("object");
        for field in [
            "vault_id",
            "ok",
            "slug",
            "relative_path",
            "content_hash",
            "quality_warnings",
            "rewritten_notes",
            "moved_assets",
            "trashed_path",
            "layer",
        ] {
            assert!(created_object.contains_key(field), "missing field {field}");
        }
        assert_eq!(created["ok"], true);
        assert_eq!(created["vault_id"], vault_id);
        let slug = created["slug"].as_str().expect("slug").to_string();
        let hash = created["content_hash"].as_str().expect("hash").to_string();

        let duplicate_create = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r##"{"relative_path":"Projects/New Note.md","content":"# Duplicate\n"}"##,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(duplicate_create.status(), StatusCode::CONFLICT);

        let rename = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/{slug}/rename"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"new_title":"Renamed Note","expected_content_hash":"{hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(rename.status(), StatusCode::OK);
        let renamed = json_body(rename).await;
        let renamed_slug = renamed["slug"].as_str().expect("renamed slug").to_string();
        let renamed_hash = renamed["content_hash"]
            .as_str()
            .expect("renamed hash")
            .to_string();

        let move_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/notes/{renamed_slug}/move"
                    ))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"target_folder":"Archive","expected_content_hash":"{renamed_hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(move_response.status(), StatusCode::OK);
        let moved = json_body(move_response).await;
        let moved_slug = moved["slug"].as_str().expect("moved slug").to_string();
        let moved_hash = moved["content_hash"]
            .as_str()
            .expect("moved hash")
            .to_string();

        let archive = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/notes/{moved_slug}/archive"
                    ))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"expected_content_hash":"{moved_hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(archive.status(), StatusCode::OK);
        let archived = json_body(archive).await;
        let archived_slug = archived["slug"]
            .as_str()
            .expect("archived slug")
            .to_string();
        let archived_hash = archived["content_hash"]
            .as_str()
            .expect("archived hash")
            .to_string();
        assert_eq!(archived["relative_path"], "90-archive/Renamed Note");
        assert_eq!(archived["layer"], serde_json::Value::Null);

        let delete = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/{archived_slug}"))
                    .method("DELETE")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"expected_content_hash":"{archived_hash}"}}"#
                    )))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(delete.status(), StatusCode::OK);
    }

    fn undo_delete_request(vault_id: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .uri(format!("/api/v1/vaults/{vault_id}/undo-delete"))
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    #[tokio::test]
    async fn vault_scoped_undo_delete_restores_a_deleted_note_and_says_when_it_cannot() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("undo");
        let vault_id = create_vault_with_files(
            &app,
            "Undo",
            &vault_path,
            &[("Notes/Plan.md", "# Plan\n"), ("Home.md", "[[Plan]]\n")],
            0,
        )
        .await;
        let delete = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/plan"))
                    .method("DELETE")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "expected_content_hash": crate::cache::parse::content_hash("# Plan\n"),
                        })
                        .to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(delete.status(), StatusCode::OK);
        let deleted = json_body(delete).await;
        assert_eq!(deleted["rewritten_notes"], 0);
        assert_eq!(deleted["trashed_path"], ".hatchdoor-trash/Notes/Plan");
        let trashed = serde_json::json!({"trashed_path": deleted["trashed_path"]});

        let undo = app
            .clone()
            .oneshot(undo_delete_request(&vault_id, trashed.clone()))
            .await
            .expect("response");
        assert_eq!(undo.status(), StatusCode::OK);
        let undone = json_body(undo).await;
        assert_eq!(undone["ok"], true);
        assert_eq!(undone["slug"], "plan");
        assert_eq!(undone["relative_path"], "Notes/Plan");
        assert_eq!(undone["trashed_path"], serde_json::Value::Null);
        assert_eq!(
            std::fs::read_to_string(vault_path.join("Notes/Plan.md")).expect("restored"),
            "# Plan\n"
        );

        let again = app
            .clone()
            .oneshot(undo_delete_request(&vault_id, trashed))
            .await
            .expect("response");
        assert_eq!(again.status(), StatusCode::CONFLICT);
        let refused = json_body(again).await;
        assert_eq!(refused["code"], "undo_unavailable");
        assert!(
            refused["message"]
                .as_str()
                .is_some_and(|message| message.contains("'.hatchdoor-trash/Notes/Plan.md'")),
            "{refused}"
        );

        let misspelt = app
            .oneshot(undo_delete_request(
                &vault_id,
                serde_json::json!({"path": "Notes/Plan"}),
            ))
            .await
            .expect("response");
        assert_eq!(misspelt.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    // -----------------------------------------------------------------
    // Legacy unscoped application API: every route is retired in #101 with
    // no compatibility shim (issue #62). `refresh`/`diagnostics` are retired
    // with no Vault-scoped replacement (see module docs on
    // `handlers/diagnostics.rs` and this file's `vaults_v1` construction);
    // every other legacy route has a Vault-scoped equivalent proven above or
    // in #98/#99/#100's own tests.
    // -----------------------------------------------------------------

    #[tokio::test]
    async fn legacy_unscoped_api_routes_are_absent() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        let get_routes = [
            "/api/tree",
            "/api/vault-events",
            "/api/recently-modified",
            "/api/note/home",
            "/api/note/home/download",
            "/api/note/home/links",
            "/api/resolve?target=Home",
            "/api/search?q=home",
            "/api/stats",
            "/api/diagnostics",
            "/api/graph",
            "/api/write-capabilities",
            "/vault-assets/diagram.png",
            "/n/home",
        ];
        for path in get_routes {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "GET {path}");
        }

        // A non-GET/HEAD request to any unmatched path falls through to the
        // SPA fallback `ServeDir`, which itself answers `405` (it only serves
        // static files over GET/HEAD) rather than the router's own `404` —
        // still proof no route intercepts these methods to run the retired
        // handler.
        let post_routes = [
            "/api/note",
            "/api/resolve-batch",
            "/api/refresh",
            "/api/attachment",
        ];
        for path in post_routes {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .method("POST")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "POST {path}"
            );
        }

        for method in ["PUT", "PATCH", "DELETE"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/note/home")
                        .method(method)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} /api/note/home"
            );
        }

        let patch_routes = [
            "/api/note/home/rename",
            "/api/note/home/move",
            "/api/note/home/archive",
            "/api/note/home/move-rename",
        ];
        for path in patch_routes {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .method("PATCH")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "PATCH {path}"
            );
        }
    }

    // -----------------------------------------------------------------
    // #98: /api/v1/vaults discovery, management, and events
    // -----------------------------------------------------------------

    fn create_vault_request_body(name: &str, path: &std::path::Path, revision: u64) -> Body {
        Body::from(
            serde_json::json!({
                "expected_registry_revision": revision,
                "name": name,
                "enabled": true,
                "source": {"type": "local", "path": path.to_string_lossy()},
                "exclude_patterns": [],
            })
            .to_string(),
        )
    }

    async fn json_body(response: Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    #[tokio::test]
    async fn vaults_v1_discovery_is_reachable_at_zero_vaults() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["registry_revision"], 0);
        assert_eq!(body["collection_revision"], 0);
        assert_eq!(body["vaults"], serde_json::json!([]));
        assert!(body.get("recovery").is_none());
        assert_eq!(body["demo_mode"], false);
    }

    #[tokio::test]
    async fn vaults_v1_requires_web_token_when_configured() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret")));

        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .header("authorization", "Bearer secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(authorized.status(), StatusCode::OK);

        let refresh = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/refresh")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(refresh.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn vaults_v1_discovery_and_events_reachable_unauthenticated_in_demo_mode() {
        // #109: demo mode publishes the whole enabled Vault collection as
        // public read-only, so discovery (and, by the same posture, the
        // collection event stream) must stay reachable with no token at all
        // — unlike the old #101-era posture where this entire group was
        // absent (404) in demo mode.
        let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(None, true);

        let discovery = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(discovery.status(), StatusCode::OK);
        let body = json_body(discovery).await;
        assert_eq!(body["vaults"], serde_json::json!([]));
        assert_eq!(body["demo_mode"], true);

        let events = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/events")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(events.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn vaults_v1_collection_mutations_refuse_with_demo_read_only_in_demo_mode() {
        // Every collection-management and manual-Git-control route (#109) —
        // Vault-control operations, not content mutations, but still gated
        // the same way — must refuse before touching the registry rather
        // than being absent, so a demo client gets a clear structured reason
        // rather than the ambiguity of a 404.
        let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_id = "00000000-0000-4000-8000-000000000000";

        let create = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body(
                        "Demo",
                        std::path::Path::new("/does-not-matter"),
                        0,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(create.status(), StatusCode::FORBIDDEN);
        let create_body = json_body(create).await;
        assert_eq!(create_body["code"], "demo_read_only");

        for (method, uri) in [
            ("PATCH", format!("/api/v1/vaults/{vault_id}")),
            ("DELETE", format!("/api/v1/vaults/{vault_id}")),
            ("POST", format!("/api/v1/vaults/{vault_id}/enable")),
            ("POST", format!("/api/v1/vaults/{vault_id}/disable")),
            ("POST", format!("/api/v1/vaults/{vault_id}/sync")),
            ("POST", format!("/api/v1/vaults/{vault_id}/retry")),
            ("POST", format!("/api/v1/vaults/{vault_id}/refresh")),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .method(method)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{method} {uri} should refuse in demo mode"
            );
            let body = json_body(response).await;
            assert_eq!(body["code"], "demo_read_only", "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn demo_mode_browses_an_enabled_vault_but_still_refuses_its_mutations() {
        // #109's core scenario: an enabled Vault (added directly to the
        // registry here, since demo mode itself refuses `POST
        // /api/v1/vaults`) is publicly browsable end-to-end — listed by
        // discovery, exact-readable by content — while its content mutations
        // still refuse with `demo_read_only`.
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_path = tmp.path().join("demo-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        std::fs::write(vault_path.join("Home.md"), "# Home\n\ndemo content\n").expect("write note");

        let snapshot = state
            .vault_registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Demo Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: vault_path.clone(),
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add vault to registry");
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let vault_id = snapshot.vault_ids().next().expect("one vault id");

        let discovery = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(discovery.status(), StatusCode::OK);
        let discovery_body = json_body(discovery).await;
        let vaults = discovery_body["vaults"].as_array().expect("vaults array");
        assert_eq!(vaults.len(), 1);
        assert_eq!(vaults[0]["vault_id"], vault_id.to_string());
        assert_eq!(discovery_body["demo_mode"], true);

        let note = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(note.status(), StatusCode::OK);
        let note_body = json_body(note).await;
        assert!(
            note_body["note"]["content"]
                .as_str()
                .unwrap()
                .contains("demo content")
        );

        let mutation = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .method("PUT")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "content": "# Home\n\ntampered\n",
                            "expected_content_hash": "does-not-matter",
                        })
                        .to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(mutation.status(), StatusCode::FORBIDDEN);
        let mutation_body = json_body(mutation).await;
        assert_eq!(mutation_body["code"], "demo_read_only");

        // The mutation truly never ran: the note on disk is unchanged.
        let on_disk = std::fs::read_to_string(vault_path.join("Home.md")).expect("read note");
        assert!(on_disk.contains("demo content"));
        assert!(!on_disk.contains("tampered"));
    }

    /// Register `vaults` directly and reconcile them, for demo-mode tests:
    /// `POST /api/v1/vaults` is refused in demo mode, so the collection cannot
    /// be built through the API the way `create_vault_with_files` does.
    async fn register_vaults_directly(
        state: &AppState,
        vaults: &[(&str, &std::path::Path, bool)],
    ) -> Vec<crate::vault_registry::VaultId> {
        let mut revision = 0;
        let mut ids = Vec::new();
        for (name, path, enabled) in vaults {
            let snapshot = state
                .vault_registry
                .add(
                    revision,
                    crate::vault_registry::NewVaultDefinition {
                        name: (*name).to_string(),
                        enabled: *enabled,
                        source: crate::vault_registry::VaultSource::Local {
                            path: (*path).to_path_buf(),
                        },
                        exclude_patterns: Vec::new(),
                        https_credentials: None,
                        archive_folder: None,
                        commit_identity: None,
                    },
                )
                .expect("add vault to registry");
            revision = snapshot.revision();
            let id = snapshot
                .definitions()
                .find(|definition| definition.name() == *name)
                .expect("added definition")
                .vault_id();
            ids.push(id);
            state
                .vaults
                .reconcile_and_reconstruct(
                    &state.vault_registry,
                    &snapshot,
                    &state.vault_work,
                    &state.managed_git,
                )
                .await;
        }
        ids
    }

    #[tokio::test]
    async fn demo_mode_discovery_withholds_deployment_detail_and_disabled_vaults() {
        // #109's second criterion. Discovery is reachable unauthenticated in
        // demo mode, so the operator's deployment must not travel with it: no
        // absolute path, no exclusion list, no archive folder, no commit
        // author, no runtime error text (whose messages embed paths), and no
        // disabled definition. Everything a visitor browses with stays.
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let published_root = tmp.path().join("published-vault");
        let withheld_root = tmp.path().join("withheld-vault");
        for root in [&published_root, &withheld_root] {
            std::fs::create_dir_all(root).expect("create vault directory");
            std::fs::write(root.join("Home.md"), "# Home\n").expect("write note");
        }
        let ids = register_vaults_directly(
            &state,
            &[
                ("Published", published_root.as_path(), true),
                ("Withheld", withheld_root.as_path(), false),
            ],
        )
        .await;

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;

        let vaults = body["vaults"].as_array().expect("vaults array");
        assert_eq!(vaults.len(), 1, "only the enabled Vault is published");
        assert_eq!(vaults[0]["vault_id"], ids[0].to_string());
        assert_eq!(vaults[0]["name"], "Published");

        // Withheld: everything that describes the deployment.
        assert!(vaults[0].get("source").is_none(), "source must be absent");
        assert_eq!(
            vaults[0]["exclude_patterns"]
                .as_array()
                .expect("exclude_patterns array")
                .len(),
            0
        );
        for absent in [
            "archive_folder",
            "commit_identity",
            "activation_error",
            "search_error",
            "git_error",
            "watcher_error",
            "recovery_branch",
        ] {
            assert!(
                vaults[0].get(absent).is_none(),
                "{absent} must be absent in demo mode"
            );
        }

        // Kept: identity, the four independent statuses, and capabilities, so
        // honest participation reporting still works.
        for present in [
            "activation",
            "local_content",
            "search",
            "git",
            "watcher",
            "capabilities",
            "credential_configured",
        ] {
            assert!(
                vaults[0].get(present).is_some(),
                "{present} must survive the public projection"
            );
        }

        // No path from either Vault appears anywhere in the payload, including
        // the disabled one's name.
        let serialized = body.to_string();
        for leaked in [
            published_root.to_string_lossy().to_string(),
            withheld_root.to_string_lossy().to_string(),
            "Withheld".to_string(),
        ] {
            assert!(
                !serialized.contains(&leaked),
                "demo discovery leaked {leaked}: {serialized}"
            );
        }

        // The authenticated projection is unchanged: an ordinary instance still
        // states the source its Settings page edits, and still lists a disabled
        // definition.
        let (ordinary_app, ordinary_tmp, ordinary_state) =
            app_for_tests_with_web_auth_and_demo_mode(None, false);
        let ordinary_root = ordinary_tmp.path().join("ordinary-vault");
        let disabled_root = ordinary_tmp.path().join("disabled-vault");
        for root in [&ordinary_root, &disabled_root] {
            std::fs::create_dir_all(root).expect("create vault directory");
            std::fs::write(root.join("Home.md"), "# Home\n").expect("write note");
        }
        register_vaults_directly(
            &ordinary_state,
            &[
                ("Ordinary", ordinary_root.as_path(), true),
                ("Disabled", disabled_root.as_path(), false),
            ],
        )
        .await;
        let ordinary = ordinary_app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let ordinary_body = json_body(ordinary).await;
        let ordinary_vaults = ordinary_body["vaults"].as_array().expect("vaults array");
        assert_eq!(
            ordinary_vaults.len(),
            2,
            "disabled definitions still listed"
        );
        // Discovery orders by immutable Vault ID, not insertion, so find the
        // Vault by name rather than assuming a position.
        let ordinary_entry = ordinary_vaults
            .iter()
            .find(|vault| vault["name"] == "Ordinary")
            .expect("the enabled Vault is listed");
        assert_eq!(ordinary_entry["source"]["type"], "local");
        assert_eq!(
            ordinary_entry["source"]["path"],
            ordinary_root.to_string_lossy().to_string()
        );
    }

    #[tokio::test]
    async fn demo_mode_withholds_demoted_notes_from_every_read_surface() {
        // #109's seventh criterion. A demo has no operator and no layer
        // toggle, so a demoted Note is not reachable by fetch, links, resolve,
        // download, or any layer selector, and its existence cannot be
        // inferred from the tree, graph, recent list, or statistics.
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_root = tmp.path().join("layered-vault");
        std::fs::create_dir_all(vault_root.join("sources")).expect("create layer directory");
        std::fs::write(
            vault_root.join("Home.md"),
            "# Home\n\nbasalt weathering\n\n[[Clipping]]\n",
        )
        .expect("write default note");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(
            vault_root.join("sources/Clipping.md"),
            "# Clipping\n\nbasalt weathering clipped article\n",
        )
        .expect("write demoted note");

        let vault_id = register_vaults_directly(&state, &[("Layered", vault_root.as_path(), true)])
            .await[0]
            .to_string();
        publish_vault_snapshot(&state, &vault_id, &vault_root);

        let get = async |uri: String| {
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response")
        };

        // Fetched, linked, downloaded: not found, exactly as a Note that does
        // not exist, so nothing distinguishes withheld from absent.
        for uri in [
            format!("/api/v1/vaults/{vault_id}/notes/clipping"),
            format!("/api/v1/vaults/{vault_id}/notes/clipping/links"),
            format!("/api/v1/vaults/{vault_id}/notes/clipping/download"),
            format!("/api/v1/vaults/{vault_id}/notes/clipping/saved-queries"),
        ] {
            let response = get(uri.clone()).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }

        // Resolved: the wikilink from the default Note does not resolve.
        let resolved = get(format!("/api/v1/vaults/{vault_id}/resolve?target=Clipping")).await;
        assert_eq!(resolved.status(), StatusCode::OK);
        assert!(json_body(resolved).await["slug"].is_null());

        // The default Note is still fully readable, and its outgoing link to
        // the demoted Note is dropped rather than dangling.
        let home = get(format!("/api/v1/vaults/{vault_id}/notes/home")).await;
        assert_eq!(home.status(), StatusCode::OK);
        let links = get(format!("/api/v1/vaults/{vault_id}/notes/home/links")).await;
        assert_eq!(links.status(), StatusCode::OK);
        let links_body = json_body(links).await;
        assert!(
            !links_body.to_string().contains("clipping"),
            "a link to a demoted Note names it: {links_body}"
        );

        // Searched, including through the layer selector.
        for query in ["", "&layers=all", "&layers=sources", "&layers=default"] {
            let uri = format!(
                "/api/v1/vaults/{vault_id}/search?q=basalt%20weathering&mode=keyword{query}"
            );
            let response = get(uri.clone()).await;
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = json_body(response).await;
            assert!(
                !body.to_string().contains("clipping"),
                "search leaked the demoted Note for '{query}': {body}"
            );
        }

        // Inferred from a collection projection.
        for surface in ["tree", "graph", "recent", "stats"] {
            let uri = format!("/api/v1/vaults/{vault_id}/{surface}");
            let response = get(uri.clone()).await;
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = json_body(response).await;
            assert!(
                !body.to_string().to_lowercase().contains("clipping"),
                "{surface} leaked the demoted Note: {body}"
            );
        }
        let stats = get(format!("/api/v1/vaults/{vault_id}/stats")).await;
        let stats_body = json_body(stats).await;
        assert_eq!(
            stats_body["data"][0]["note_count"], 1,
            "a demoted Note is not counted on a demo"
        );
        let recent = get(format!("/api/v1/vaults/{vault_id}/recent")).await;
        assert_eq!(
            json_body(recent).await["total"],
            1,
            "nor does the recent list's total give it away (#850)"
        );
    }

    #[tokio::test]
    async fn demo_mode_serves_only_assets_on_its_readable_surface() {
        let (demo, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_root = tmp.path().join("layered-assets");
        std::fs::create_dir_all(vault_root.join("sources")).expect("create layer directory");
        std::fs::write(vault_root.join("Home.md"), "# Home\n\n![[visible.png]]\n")
            .expect("write visible note");
        std::fs::write(vault_root.join("visible.png"), b"visible").expect("write visible asset");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(
            vault_root.join("sources/Clipping.md"),
            "# Clipping\n\n![[hidden.png]]\n",
        )
        .expect("write demoted note");
        std::fs::write(vault_root.join("sources/hidden.png"), b"hidden")
            .expect("write hidden asset");

        let vault_id = register_vaults_directly(&state, &[("Layered", vault_root.as_path(), true)])
            .await[0]
            .to_string();

        for (path, expected) in [
            ("visible.png", StatusCode::OK),
            ("sources/hidden.png", StatusCode::NOT_FOUND),
        ] {
            let response = demo
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{vault_id}/assets/{path}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), expected, "{path}");
        }
    }

    #[tokio::test]
    async fn demo_mode_asset_surface_excludes_noise_and_honours_nested_layer_markers() {
        let (demo, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_root = tmp.path().join("complete-asset-surface");
        for directory in ["sources/nested", ".trash", "private"] {
            std::fs::create_dir_all(vault_root.join(directory)).expect("create asset directory");
        }
        std::fs::write(vault_root.join("Home.md"), "# Home\n").expect("write visible note");
        std::fs::write(vault_root.join("asset-only.png"), b"public asset")
            .expect("write public asset without note");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write demoting marker");
        std::fs::write(
            vault_root.join("sources/asset-only.png"),
            b"hidden layer asset",
        )
        .expect("write hidden asset without note");
        std::fs::write(
            vault_root.join("sources/nested/.hatchdoor-layer"),
            "default",
        )
        .expect("write nested default reinclude marker");
        std::fs::write(
            vault_root.join("sources/nested/reincluded.png"),
            b"reinclude asset",
        )
        .expect("write reincluded asset without note");
        std::fs::write(vault_root.join(".trash/noise.png"), b"noise asset")
            .expect("write built-in noise asset");
        std::fs::write(vault_root.join("private/excluded.png"), b"excluded asset")
            .expect("write configured excluded asset");

        let snapshot = state
            .vault_registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Complete surface".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: vault_root.clone(),
                    },
                    exclude_patterns: vec!["private/".to_string()],
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add vault to registry");
        let vault_id = snapshot
            .definitions()
            .find(|definition| definition.name() == "Complete surface")
            .expect("added vault")
            .vault_id()
            .to_string();
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;

        for (path, expected) in [
            ("asset-only.png", StatusCode::OK),
            ("sources/asset-only.png", StatusCode::NOT_FOUND),
            ("sources/nested/reincluded.png", StatusCode::OK),
            (".trash/noise.png", StatusCode::NOT_FOUND),
            ("private/excluded.png", StatusCode::NOT_FOUND),
        ] {
            let response = demo
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{vault_id}/assets/{path}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), expected, "{path}");
        }
    }

    #[tokio::test]
    async fn demo_mode_note_download_bundles_only_assets_on_its_readable_surface() {
        // #342: the download route must refuse exactly what the asset route
        // refuses, so a demo zip never carries bytes `/assets/...` answers 404.
        let (demo, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_root = tmp.path().join("download-surface");
        for directory in ["sources", "private"] {
            std::fs::create_dir_all(vault_root.join(directory)).expect("create asset directory");
        }
        let hidden_only = "# Home\n\n![[sources/hidden.png]]\n![](private/excluded.png)\n\
                           ![[hidden.png]]\n![](/sources/hidden.png)\n![[excluded.png]]\n";
        std::fs::write(vault_root.join("Home.md"), hidden_only).expect("write hidden-only note");
        std::fs::write(
            vault_root.join("Mixed.md"),
            "# Mixed\n\n![[visible.png]]\n![[sources/hidden.png]]\n",
        )
        .expect("write mixed note");
        std::fs::write(vault_root.join("visible.png"), b"visible").expect("write visible asset");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(vault_root.join("sources/hidden.png"), b"hidden")
            .expect("write demoted asset");
        std::fs::write(vault_root.join("private/excluded.png"), b"excluded")
            .expect("write excluded asset");

        let snapshot = state
            .vault_registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Download surface".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: vault_root.clone(),
                    },
                    exclude_patterns: vec!["private/".to_string()],
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add vault to registry");
        let vault_id = snapshot
            .definitions()
            .find(|definition| definition.name() == "Download surface")
            .expect("added vault")
            .vault_id()
            .to_string();
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let download = |slug: &str| {
            demo.clone().oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/{slug}/download"))
                    .body(Body::empty())
                    .expect("request"),
            )
        };

        let hidden = download("home").await.expect("response");
        assert_eq!(hidden.status(), StatusCode::OK);
        assert_eq!(
            hidden.headers()["content-type"],
            "text/markdown; charset=utf-8",
            "a note whose every asset is refused downloads as plain Markdown"
        );
        let markdown = to_bytes(hidden.into_body(), usize::MAX)
            .await
            .expect("markdown body");
        assert_eq!(
            std::str::from_utf8(&markdown).expect("utf-8 markdown"),
            hidden_only,
            "a refused asset's link is left as written, like a missing one"
        );

        let mixed = download("mixed").await.expect("response");
        assert_eq!(mixed.status(), StatusCode::OK);
        assert_eq!(mixed.headers()["content-type"], "application/zip");
        let zip_bytes = to_bytes(mixed.into_body(), usize::MAX)
            .await
            .expect("zip body");
        let mut archive =
            zip::ZipArchive::new(std::io::Cursor::new(zip_bytes.to_vec())).expect("read zip");
        let mut names = archive
            .file_names()
            .map(|name| name.expect("entry name").into_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["Mixed-assets/visible.png", "Mixed.md"]);
        let mut markdown = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("Mixed.md").expect("markdown entry"),
            &mut markdown,
        )
        .expect("read markdown entry");
        assert!(markdown.contains("](Mixed-assets/visible.png)"));
        assert!(markdown.contains("![[sources/hidden.png]]"));
    }

    #[tokio::test]
    async fn ordinary_mode_note_download_still_bundles_assets_under_demoted_layers() {
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, false);
        let vault_root = tmp.path().join("ordinary-download");
        std::fs::create_dir_all(vault_root.join("sources")).expect("create layer directory");
        std::fs::write(
            vault_root.join("Home.md"),
            "# Home\n\n![[sources/hidden.png]]\n",
        )
        .expect("write note");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(vault_root.join("sources/hidden.png"), b"operator asset")
            .expect("write demoted asset");

        let vault_id = register_vaults_directly(&state, &[("Layered", vault_root.as_path(), true)])
            .await[0]
            .to_string();
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home/download"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/zip");
    }

    #[tokio::test]
    async fn ordinary_mode_retains_access_to_assets_under_demoted_layers() {
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, false);
        let vault_root = tmp.path().join("ordinary-layered-assets");
        std::fs::create_dir_all(vault_root.join("sources")).expect("create layer directory");
        std::fs::create_dir_all(vault_root.join(".trash")).expect("create noise directory");
        std::fs::write(vault_root.join("Home.md"), "# Home\n").expect("write visible note");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(vault_root.join("sources/hidden.png"), b"operator asset")
            .expect("write demoted asset");
        std::fs::write(vault_root.join(".trash/noise.png"), b"operator noise asset")
            .expect("write noise asset");

        let vault_id = register_vaults_directly(&state, &[("Layered", vault_root.as_path(), true)])
            .await[0]
            .to_string();
        for path in ["sources/hidden.png", ".trash/noise.png"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{vault_id}/assets/{path}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn an_ordinary_instance_still_reaches_demoted_notes() {
        // The other half of the #109 clamp: an authenticated operator's
        // instance keeps the established layer semantics, where demoting
        // removes a Note from the default *search* surface only.
        let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, false);
        let vault_root = tmp.path().join("layered-vault");
        std::fs::create_dir_all(vault_root.join("sources")).expect("create layer directory");
        std::fs::write(vault_root.join("Home.md"), "# Home\n\nbasalt weathering\n")
            .expect("write default note");
        std::fs::write(vault_root.join("sources/.hatchdoor-layer"), "sources")
            .expect("write layer marker");
        std::fs::write(
            vault_root.join("sources/Clipping.md"),
            "# Clipping\n\nbasalt weathering clipped article\n",
        )
        .expect("write demoted note");

        let vault_id = register_vaults_directly(&state, &[("Layered", vault_root.as_path(), true)])
            .await[0]
            .to_string();
        publish_vault_snapshot(&state, &vault_id, &vault_root);

        let note = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/clipping"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(note.status(), StatusCode::OK);

        let tree = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/tree"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let tree_body = json_body(tree).await;
        assert!(
            tree_body.to_string().contains("clipping"),
            "an ordinary instance still browses a demoted Note: {tree_body}"
        );
    }

    #[tokio::test]
    async fn demo_mode_with_web_token_configured_reads_stay_open_and_mutations_stay_403_not_401() {
        // #109 finding 2: a `HATCHDOOR_WEB_BEARER_TOKEN` configured alongside
        // demo mode must not turn public demo reads into `401`, and must not
        // let the token gate intercept a mutation before
        // `reject_demo_mutation` can answer with the required `403
        // demo_read_only` — regardless of whether a request presents no
        // token, the wrong token, or the configured one.
        let (app, tmp, state) =
            app_for_tests_with_web_auth_and_demo_mode(Some(Arc::from("secret")), true);
        let vault_path = tmp.path().join("demo-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        std::fs::write(vault_path.join("Home.md"), "# Home\n\ndemo content\n").expect("write note");

        let snapshot = state
            .vault_registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Demo Vault".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: vault_path.clone(),
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add vault to registry");
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let vault_id = snapshot.vault_ids().next().expect("one vault id");

        // Reads: discovery, one-or-all, and exact content, all reachable with
        // no token presented at all.
        for uri in [
            "/api/v1/vaults".to_string(),
            "/api/v1/vaults/all/tree".to_string(),
            format!("/api/v1/vaults/{vault_id}/notes/home"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri.clone())
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
        }

        // Content mutations: unauthenticated, wrong-token, and
        // correctly-authenticated requests must all still get the stable
        // `403 demo_read_only` refusal, never a `401` from the token gate
        // running ahead of it.
        for token in [None, Some("wrong-token"), Some("secret")] {
            let mut builder = Request::builder()
                .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                .method("PUT")
                .header("content-type", "application/json");
            if let Some(token) = token {
                builder = builder.header("authorization", format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(
                    builder
                        .body(Body::from(
                            serde_json::json!({
                                "content": "# Home\n\ntampered\n",
                                "expected_content_hash": "does-not-matter",
                            })
                            .to_string(),
                        ))
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "token={token:?}");
            let body = json_body(response).await;
            assert_eq!(body["code"], "demo_read_only", "token={token:?}");
        }
        let undo = app
            .clone()
            .oneshot(undo_delete_request(
                &vault_id.to_string(),
                serde_json::json!({"trashed_path": ".hatchdoor-trash/Home"}),
            ))
            .await
            .expect("response");
        assert_eq!(undo.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_body(undo).await["code"], "demo_read_only");

        // The Vault-control collection mutation (unrelated to any one Vault)
        // must refuse the same way.
        let collection_mutation = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body(
                        "Second",
                        &tmp.path().join("second"),
                        snapshot.revision(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(collection_mutation.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            json_body(collection_mutation).await["code"],
            "demo_read_only"
        );

        // The attachment upload route follows the same rule as the other
        // content mutations above, including when it presents a wrong token.
        let vault_id = vault_id.to_string();
        for token in [None, Some("wrong-token"), Some("secret")] {
            let response = app
                .clone()
                .oneshot(attachment_upload_request(
                    &vault_id,
                    "Attachments/demo.png",
                    token,
                ))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "token={token:?}");
            assert_eq!(
                json_body(response).await["code"],
                "demo_read_only",
                "token={token:?}"
            );
        }
    }

    #[tokio::test]
    async fn vaults_v1_create_lists_the_new_vault_with_optimistic_concurrency() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("second-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");

        // A stale expected revision is rejected with a structured, retryable
        // conflict rather than silently succeeding.
        let stale = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Second", &vault_path, 41))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let stale_body = json_body(stale).await;
        assert_eq!(stale_body["code"], "registry_revision_conflict");
        assert_eq!(stale_body["retryable"], true);

        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Second", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(created.status(), StatusCode::CREATED);
        let created_body = json_body(created).await;
        assert_eq!(created_body["registry_revision"], 1);
        let vault = &created_body["vault"];
        assert_eq!(vault["name"], "Second");
        assert_eq!(vault["credential_configured"], false);
        assert_eq!(vault["capabilities"]["browse"], true);
        let vault_id = vault["vault_id"].as_str().expect("vault id").to_string();

        let duplicate = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Second", &vault_path, 1))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(duplicate.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(duplicate).await["code"], "duplicate_vault_name");

        let discovery = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let discovery_body = json_body(discovery).await;
        assert_eq!(discovery_body["registry_revision"], 1);
        let vaults = discovery_body["vaults"].as_array().expect("vaults array");
        assert_eq!(vaults.len(), 1);
        assert_eq!(vaults[0]["vault_id"], vault_id);
        assert_eq!(discovery_body["demo_mode"], false);
    }

    #[tokio::test]
    async fn vaults_v1_enable_disable_disconnect_lifecycle() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("lifecycle-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Lifecycle", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let created_body = json_body(created).await;
        let vault_id = created_body["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let disabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/disable?expected_registry_revision=1"
                    ))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::OK);
        let disabled_body = json_body(disabled).await;
        assert_eq!(disabled_body["vault"]["enabled"], false);
        assert_eq!(disabled_body["vault"]["capabilities"]["browse"], false);

        let enabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/enable?expected_registry_revision=2"
                    ))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(enabled.status(), StatusCode::OK);
        assert_eq!(json_body(enabled).await["vault"]["enabled"], true);

        let disconnected = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}?expected_registry_revision=3"
                    ))
                    .method("DELETE")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disconnected.status(), StatusCode::OK);
        let disconnected_body = json_body(disconnected).await;
        assert!(disconnected_body.get("vault").is_none() || disconnected_body["vault"].is_null());
        assert_eq!(disconnected_body["registry_revision"], 4);
        assert!(
            vault_path.exists(),
            "disconnect must not delete Vault files"
        );

        let discovery = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(json_body(discovery).await["vaults"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn vaults_v1_disable_waits_for_an_active_foreground_mutation() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("lifecycle-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Lifecycle", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();
        let parsed_vault_id = vault_id.parse().expect("canonical vault id");
        let mutation = state
            .vaults
            .runtime(parsed_vault_id)
            .expect("enabled runtime")
            .acquire_mutation()
            .await
            .expect("foreground mutation acquires its Vault lock");

        let disabled = app.clone().oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/vaults/{vault_id}/disable?expected_registry_revision=1"
                ))
                .method("POST")
                .body(Body::empty())
                .expect("request"),
        );
        tokio::pin!(disabled);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(25), &mut disabled)
                .await
                .is_err(),
            "the disable response waits for the foreground mutation"
        );

        drop(mutation);
        assert_eq!(disabled.await.expect("response").status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn vaults_v1_edit_identity_change_requires_disabled_then_confirmation() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first_path = tmp.path().join("identity-first");
        let second_path = tmp.path().join("identity-second");
        std::fs::create_dir_all(&first_path).expect("first vault directory");
        std::fs::create_dir_all(&second_path).expect("second vault directory");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Identity", &first_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let edit_body = |revision: u64, confirm: bool| {
            Body::from(
                serde_json::json!({
                    "expected_registry_revision": revision,
                    "name": "Identity",
                    "source": {"type": "local", "path": second_path.to_string_lossy()},
                    "exclude_patterns": [],
                    "confirm_identity_change": confirm,
                })
                .to_string(),
            )
        };

        // Still enabled: an identity-bearing change is refused outright, even
        // with confirmation, until the Vault is disabled first.
        let while_enabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(edit_body(1, true))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(while_enabled.status(), StatusCode::CONFLICT);
        assert_eq!(
            json_body(while_enabled).await["code"],
            "identity_change_requires_disabled"
        );

        let disabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/disable?expected_registry_revision=1"
                    ))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::OK);

        let unconfirmed = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(edit_body(2, false))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unconfirmed.status(), StatusCode::CONFLICT);
        assert_eq!(
            json_body(unconfirmed).await["code"],
            "identity_change_requires_confirmation"
        );

        let confirmed = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}"))
                    .method("PATCH")
                    .header("content-type", "application/json")
                    .body(edit_body(2, true))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(confirmed.status(), StatusCode::OK);
        let confirmed_body = json_body(confirmed).await;
        assert_eq!(
            confirmed_body["vault"]["source"]["path"],
            second_path.to_string_lossy().as_ref()
        );
    }

    #[tokio::test]
    async fn vaults_v1_sync_and_retry_require_a_managed_git_source() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("local-only");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("LocalOnly", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let sync = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/sync"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(sync.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(sync).await["code"], "capability_unavailable");

        let missing = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/retry")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(missing).await["code"], "vault_not_found");
    }

    #[tokio::test]
    async fn vaults_v1_refresh_enqueues_one_enabled_vault_without_inline_indexing() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("refreshable");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        std::fs::write(vault_path.join("Home.md"), "# Home\n").expect("write note");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("Refreshable", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let refresh = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/refresh"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(refresh.status(), StatusCode::ACCEPTED);
        let refresh_body = json_body(refresh).await;
        assert_eq!(refresh_body["vault_id"], vault_id);
        assert_eq!(refresh_body["schedule"], "coalesced");
        assert_eq!(
            state.vaults.snapshot().vaults[&vault_id.parse().expect("vault id")].search,
            crate::vault_runtime::VaultSearchStatus::Unavailable,
            "the response returns before the queued Index turn builds a snapshot"
        );

        let all = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/refresh")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(all.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(all).await["code"], "invalid_vault_id");
    }

    #[tokio::test]
    async fn vaults_v1_refresh_reports_capability_and_coordinator_unavailability() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let unavailable_path = tmp.path().join("unavailable");
        std::fs::create_dir_all(&unavailable_path).expect("create vault directory");
        let unavailable_snapshot = state
            .vault_registry
            .add(
                0,
                crate::vault_registry::NewVaultDefinition {
                    name: "Unavailable".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: unavailable_path.clone(),
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add unavailable vault");
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &unavailable_snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let unavailable_id = unavailable_snapshot.vault_ids().next().expect("vault id");
        // The folder goes away after activation; refresh looks again (#641).
        std::fs::remove_dir_all(&unavailable_path).expect("remove the Vault directory");

        let unavailable = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{unavailable_id}/refresh"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unavailable.status(), StatusCode::CONFLICT);
        assert_eq!(
            json_body(unavailable).await["code"],
            "capability_unavailable"
        );

        let disabled_snapshot = state
            .vault_registry
            .disable(1, unavailable_id)
            .expect("disable unavailable vault");
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &disabled_snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let disabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{unavailable_id}/refresh"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(disabled).await["code"], "vault_disabled");

        let available_path = tmp.path().join("available");
        std::fs::create_dir_all(&available_path).expect("create vault directory");
        std::fs::write(available_path.join("Home.md"), "# Home\n").expect("write note");
        let available_snapshot = state
            .vault_registry
            .add(
                2,
                crate::vault_registry::NewVaultDefinition {
                    name: "Available".to_string(),
                    enabled: true,
                    source: crate::vault_registry::VaultSource::Local {
                        path: available_path,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add available vault");
        state
            .vaults
            .reconcile_and_reconstruct(
                &state.vault_registry,
                &available_snapshot,
                &state.vault_work,
                &state.managed_git,
            )
            .await;
        let available_id = available_snapshot
            .definitions()
            .find(|definition| definition.name() == "Available")
            .expect("available definition")
            .vault_id();
        state.vault_work.drain_vault(available_id);

        let rejected = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{available_id}/refresh"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(json_body(rejected).await["code"], "vault_unavailable");
    }

    #[tokio::test]
    async fn vaults_v1_malformed_vault_id_is_a_structured_bad_request() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/not-a-uuid/sync")
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(response).await["code"], "invalid_vault_id");
    }

    #[tokio::test]
    async fn vaults_v1_enable_without_a_revision_query_is_a_structured_bad_request() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("no-query-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("NoQuery", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        // No `?expected_registry_revision=...` query string at all: the
        // structured error shape must survive extractor rejection, not just
        // handler-body validation.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/disable"))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = json_body(response).await;
        assert_eq!(body["code"], "invalid_request_query");
        assert_eq!(body["retryable"], false);
    }

    #[tokio::test]
    async fn vaults_v1_discovery_reports_registry_recovery_without_crashing() {
        let (app, _tmp, state) = app_for_tests_with_web_auth(None);
        std::fs::create_dir_all(state.vault_registry.path().parent().unwrap())
            .expect("registry directory");
        std::fs::write(state.vault_registry.path(), b"not valid json").expect("corrupt registry");

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert!(body["registry_revision"].is_null());
        assert_eq!(body["vaults"], serde_json::json!([]));
        assert_eq!(body["recovery"]["code"], "vault_registry_recovery_required");
        assert_eq!(body["recovery"]["kind"], "corrupt");
        assert_eq!(body["demo_mode"], false);
    }

    #[tokio::test]
    async fn vaults_v1_discovery_reports_registry_recovery_and_demo_mode_together() {
        // #133: #122's registry-recovery screens are reached on a demo too,
        // so the recovery arm must carry the demo posture rather than
        // sending the browser back to guessing at exactly the moment it has
        // least to go on.
        let (app, _tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        std::fs::create_dir_all(state.vault_registry.path().parent().unwrap())
            .expect("registry directory");
        std::fs::write(state.vault_registry.path(), b"not valid json").expect("corrupt registry");

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["recovery"]["code"], "vault_registry_recovery_required");
        assert_eq!(body["demo_mode"], true);
    }

    /// #427 removed the legacy import's recovery: discovery no longer carries
    /// its field, and the confirmed Start with no Vaults route is gone.
    #[tokio::test]
    async fn vaults_v1_discovery_has_no_legacy_migration_recovery() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let body = json_body(response).await;
        assert!(body.get("legacy_migration_recovery").is_none(), "{body}");

        let removed = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/start-with-no-vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"confirm":true}"#))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert!(
            matches!(
                removed.status(),
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{}",
            removed.status()
        );
    }

    #[tokio::test]
    async fn vaults_v1_discovery_reports_demo_mode_posture_at_many_enabled_vaults() {
        // #133: the demo indicator is instance-wide and constant regardless
        // of how many Vaults the collection holds, on both an ordinary
        // instance and a demo one.
        for demo_mode in [false, true] {
            let (app, tmp, state) = app_for_tests_with_web_auth_and_demo_mode(None, demo_mode);
            let mut expected_revision = 0;
            for name in ["Alpha", "Beta"] {
                let vault_path = tmp.path().join(name);
                std::fs::create_dir_all(&vault_path).expect("create vault directory");
                let snapshot = state
                    .vault_registry
                    .add(
                        expected_revision,
                        crate::vault_registry::NewVaultDefinition {
                            name: name.to_string(),
                            enabled: true,
                            source: crate::vault_registry::VaultSource::Local {
                                path: vault_path.clone(),
                            },
                            exclude_patterns: Vec::new(),
                            https_credentials: None,
                            archive_folder: None,
                            commit_identity: None,
                        },
                    )
                    .expect("add vault to registry");
                expected_revision = snapshot.revision();
                state
                    .vaults
                    .reconcile_and_reconstruct(
                        &state.vault_registry,
                        &snapshot,
                        &state.vault_work,
                        &state.managed_git,
                    )
                    .await;
            }

            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/vaults")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
            let body = json_body(response).await;
            assert_eq!(
                body["vaults"].as_array().expect("vaults array").len(),
                2,
                "demo_mode={demo_mode}"
            );
            assert_eq!(body["demo_mode"], demo_mode, "demo_mode={demo_mode}");
        }
    }

    #[tokio::test]
    async fn vaults_v1_events_route_is_not_shadowed_by_the_vault_id_wildcard() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/events")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
    }

    #[tokio::test]
    async fn vaults_v1_events_stream_reports_the_affected_vault_and_category() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_path = tmp.path().join("event-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");

        let events_request = Request::builder()
            .uri("/api/v1/vaults/events")
            .body(Body::empty())
            .expect("request");
        let events_response = app.clone().oneshot(events_request).await.expect("response");
        let mut stream = events_response.into_body().into_data_stream();
        // The stream immediately yields the current (empty-collection) value.
        let _initial = tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .expect("initial SSE event")
            .expect("stream item")
            .expect("body chunk");

        let create_response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body("EventVault", &vault_path, 0))
                    .expect("request"),
            )
            .await
            .expect("response");
        let vault_id = json_body(create_response).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string();

        let chunk = tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .expect("definition-change SSE event")
            .expect("stream item")
            .expect("body chunk");
        let event = std::str::from_utf8(&chunk).expect("utf8 event");
        assert!(event.contains("event: vault-collection-revision"));
        assert!(event.contains(r#""category":"definition""#));
        assert!(event.contains(&vault_id));
    }

    // -----------------------------------------------------------------
    // #99: /api/v1/vaults/{vault_id} exact reads and contained resources
    // -----------------------------------------------------------------

    /// Creates a Vault (with `files` already written to disk) via the same
    /// HTTP surface #98 exercises, and returns its `vault_id`. Local-source
    /// activation completes synchronously within the request (proven by
    /// `vaults_v1_create_lists_the_new_vault_with_optimistic_concurrency`
    /// asserting `capabilities.browse == true` immediately after creation),
    /// so exact reads against the returned ID are immediately valid.
    async fn create_vault_with_files(
        app: &Router,
        name: &str,
        root: &std::path::Path,
        files: &[(&str, &str)],
        revision: u64,
    ) -> String {
        std::fs::create_dir_all(root).expect("create vault directory");
        for (relative_path, contents) in files {
            let path = root.join(relative_path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent dir");
            std::fs::write(path, contents).expect("write note");
        }
        let created = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(create_vault_request_body(name, root, revision))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(created.status(), StatusCode::CREATED);
        json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string()
    }

    /// Like `create_vault_with_files`, for fixtures where `/api/v1/vaults`
    /// itself requires a web bearer token.
    async fn create_vault_with_files_using_token(
        app: &Router,
        name: &str,
        root: &std::path::Path,
        files: &[(&str, &str)],
        revision: u64,
        token: Option<&str>,
    ) -> String {
        std::fs::create_dir_all(root).expect("create vault directory");
        for (relative_path, contents) in files {
            let path = root.join(relative_path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent dir");
            std::fs::write(path, contents).expect("write note");
        }
        let mut builder = Request::builder()
            .uri("/api/v1/vaults")
            .method("POST")
            .header("content-type", "application/json");
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let created = app
            .clone()
            .oneshot(
                builder
                    .body(create_vault_request_body(name, root, revision))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(created.status(), StatusCode::CREATED);
        json_body(created).await["vault"]["vault_id"]
            .as_str()
            .expect("vault id")
            .to_string()
    }

    #[tokio::test]
    async fn vault_scoped_note_and_links_stay_within_the_requested_vault_for_duplicate_slugs() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first = create_vault_with_files(
            &app,
            "First",
            &tmp.path().join("first"),
            &[
                ("Home.md", "# Home\n\nfirst\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
            0,
        )
        .await;
        let second = create_vault_with_files(
            &app,
            "Second",
            &tmp.path().join("second"),
            &[
                ("Home.md", "# Home\n\nsecond\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
            1,
        )
        .await;

        let first_note = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/notes/home"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(first_note.status(), StatusCode::OK);
        let first_body = json_body(first_note).await;
        assert_eq!(first_body["vault_id"], first);
        assert!(
            first_body["note"]["content"]
                .as_str()
                .unwrap()
                .contains("first")
        );

        let second_note = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{second}/notes/home"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(second_note.status(), StatusCode::OK);
        let second_body = json_body(second_note).await;
        assert_eq!(second_body["vault_id"], second);
        assert!(
            second_body["note"]["content"]
                .as_str()
                .unwrap()
                .contains("second")
        );

        let first_links = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/notes/home/links"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(first_links.status(), StatusCode::OK);
        let first_links_body = json_body(first_links).await;
        assert_eq!(first_links_body["vault_id"], first);
        assert_eq!(first_links_body["outgoing"][0]["vault_id"], first);
    }

    #[tokio::test]
    async fn vault_scoped_note_reports_structured_errors_for_unknown_disabled_and_malformed_vaults()
    {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id = create_vault_with_files(
            &app,
            "Lifecycle",
            &tmp.path().join("lifecycle"),
            &[("Home.md", "# Home")],
            0,
        )
        .await;

        let malformed = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/not-a-uuid/notes/home")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(malformed).await["code"], "invalid_vault_id");

        let unknown_id = "00000000-0000-4000-8000-000000000000";
        let unknown = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{unknown_id}/notes/home"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(unknown).await["code"], "vault_not_found");

        let missing_note = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/does-not-exist"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(missing_note.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(missing_note).await["code"], "note_not_found");

        let disabled = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/disable?expected_registry_revision=1"
                    ))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::OK);

        let disabled_read = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/notes/home"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled_read.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(disabled_read).await["code"], "vault_disabled");
    }

    #[tokio::test]
    async fn vault_scoped_saved_queries_evaluate_the_notes_blocks_and_map_not_found() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("saved-queries");
        std::fs::create_dir_all(vault_root.join("subscriptions")).expect("create folder");
        std::fs::write(
            vault_root.join("Dashboard.md"),
            "# Dashboard\n\n<!-- hatchdoor-query: cheap -->\n```base\nfilters: 'price < 10'\nviews:\n  - type: table\n    order: [file.name, price]\n```\n\n```base\nformulas:\n  x: 'price * 2'\n```\n",
        )
        .expect("write dashboard");
        std::fs::write(
            vault_root.join("subscriptions/Newspaper.md"),
            "---\nprice: 8\n---\n# Newspaper\n",
        )
        .expect("write subscription");
        let vault_id = register_vaults_directly(&state, &[("Home", vault_root.as_path(), true)])
            .await[0]
            .to_string();
        publish_vault_snapshot(&state, &vault_id, &vault_root);

        let get = async |uri: String| {
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response")
        };

        let response = get(format!(
            "/api/v1/vaults/{vault_id}/notes/dashboard/saved-queries"
        ))
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["scope"], vault_id);
        assert_eq!(body["data"]["vault_id"], vault_id);
        let queries = body["data"]["queries"].as_array().expect("queries");
        assert_eq!(queries.len(), 2);
        assert_eq!(queries[0]["name"], "cheap");
        assert_eq!(queries[0]["status"], "populated");
        assert_eq!(queries[0]["rows"][0]["slug"], "newspaper");
        assert_eq!(
            queries[0]["rows"][0]["cells"],
            serde_json::json!(["Newspaper.md", 8])
        );
        assert_eq!(queries[1]["status"], "refused");
        assert_eq!(queries[1]["construct"], "formulas");
        assert!(
            queries[1]["message"]
                .as_str()
                .expect("message")
                .contains("formulas")
        );
        assert_eq!(body["data"]["marker_problems"], serde_json::json!([]));

        let missing = get(format!(
            "/api/v1/vaults/{vault_id}/notes/nowhere/saved-queries"
        ))
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(missing).await["code"], "note_not_found");

        // The note read lists the saved queries by name (#277) and still
        // returns the file verbatim, never a computed row.
        let note = json_body(get(format!("/api/v1/vaults/{vault_id}/notes/dashboard")).await).await;
        assert_eq!(
            note["saved_queries"],
            serde_json::json!([{"name": "cheap"}, {"name": null}])
        );
        assert_eq!(
            note["note"]["content"].as_str(),
            Some(
                std::fs::read_to_string(vault_root.join("Dashboard.md"))
                    .expect("read dashboard")
                    .as_str()
            )
        );
    }

    #[tokio::test]
    async fn vault_scoped_resolve_and_resolve_batch_scope_to_one_vault() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first = create_vault_with_files(
            &app,
            "First",
            &tmp.path().join("first"),
            &[
                ("Home.md", "# Home\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
            0,
        )
        .await;

        let resolved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/resolve?target=Shared"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(resolved.status(), StatusCode::OK);
        let resolved_body = json_body(resolved).await;
        assert_eq!(resolved_body["vault_id"], first);
        assert_eq!(resolved_body["slug"], "shared");

        let unresolved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/resolve?target=Missing"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unresolved.status(), StatusCode::OK);
        assert!(json_body(unresolved).await["slug"].is_null());

        let missing_query = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/resolve"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(missing_query.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            json_body(missing_query).await["code"],
            "invalid_request_query"
        );

        let batch = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/resolve-batch"))
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"targets": ["Shared", "Missing"]}).to_string(),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(batch.status(), StatusCode::OK);
        let batch_body = json_body(batch).await;
        assert_eq!(batch_body["vault_id"], first);
        assert_eq!(batch_body["results"][0]["slug"], "shared");
        assert!(batch_body["results"][1]["slug"].is_null());
    }

    #[tokio::test]
    async fn vault_scoped_asset_retains_containment_and_vault_scoped_download_serves_export() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first = create_vault_with_files(
            &app,
            "First",
            &tmp.path().join("first"),
            &[
                ("Home.md", "# Home\n\n![[diagram.png]]"),
                ("diagram.png", "png-bytes"),
                ("secret.txt", "not embeddable"),
            ],
            0,
        )
        .await;

        let asset = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/assets/diagram.png"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(asset.headers()["content-type"], "image/png");
        assert_eq!(asset.headers()["cache-control"], "private, max-age=3600");

        let traversal = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/assets/../../etc/passwd"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(traversal.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(traversal).await["code"], "invalid_asset_path");

        let disallowed_extension = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/assets/secret.txt"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disallowed_extension.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            json_body(disallowed_extension).await["code"],
            "asset_access_denied"
        );

        let download = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/notes/home/download"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(download.status(), StatusCode::OK);
        assert_eq!(download.headers()["content-type"], "application/zip");
        assert_eq!(download.headers()["cache-control"], "no-store");
        assert!(
            download.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .contains("Home.zip")
        );
    }

    #[tokio::test]
    async fn unresolvable_asset_paths_are_caller_errors_and_downloads_keep_unicode_names() {
        // #647: these answered `500 internal_error`, and a note's download
        // name lost every non-ASCII letter.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault = create_vault_with_files(
            &app,
            "Unicode",
            &tmp.path().join("unicode"),
            &[("Ελληνική σημείωση.md", "# Γεια")],
            0,
        )
        .await;
        let get = |uri: String| {
            app.clone().oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
        };

        let nul = get(format!("/api/v1/vaults/{vault}/assets/x%00.png"))
            .await
            .expect("response");
        assert_eq!(nul.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(nul).await["code"], "invalid_asset_path");

        let through_a_file = get(format!(
            "/api/v1/vaults/{vault}/assets/{}/x.png",
            crate::vault_read::encode_relative_path("Ελληνική σημείωση.md")
        ))
        .await
        .expect("response");
        assert_eq!(through_a_file.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(through_a_file).await["code"], "asset_not_found");

        let too_long = get(format!(
            "/api/v1/vaults/{vault}/assets/{}.png",
            "a".repeat(300)
        ))
        .await
        .expect("response");
        assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);

        let download = get(format!(
            "/api/v1/vaults/{vault}/notes/{}/download",
            crate::vault_read::encode_relative_path("ελληνική-σημείωση")
        ))
        .await
        .expect("response");
        assert_eq!(download.status(), StatusCode::OK);
        let disposition = download.headers()["content-disposition"]
            .to_str()
            .expect("ascii header")
            .to_string();
        assert!(
            disposition.ends_with(&format!(
                "filename*=UTF-8''{}",
                crate::vault_read::encode_relative_path("Ελληνική σημείωση.md")
            )),
            "{disposition}"
        );
    }

    #[tokio::test]
    async fn vault_scoped_asset_reports_a_retryable_unavailable_status_for_a_missing_directory() {
        // A managed-Git Vault can be enabled and accepting operations before
        // its checkout has materialized; simulate that by removing the
        // (local-source) Vault directory after creation. The asset route must
        // report the same retryable `vault_read_unavailable` code an exact
        // note read would for the identical underlying condition, not a
        // non-retryable 500 surfaced by an unchecked filesystem error.
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_root = tmp.path().join("materializing");
        let first = create_vault_with_files(&app, "Materializing", &vault_root, &[], 0).await;
        std::fs::remove_dir_all(&vault_root).expect("remove vault directory");

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/assets/diagram.png"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = json_body(response).await;
        assert_eq!(body["code"], "vault_read_unavailable");
        assert_eq!(body["retryable"], true);
    }

    #[tokio::test]
    async fn vault_scoped_routes_require_web_token_when_configured() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret")));
        let vault_path = tmp.path().join("token-vault");
        std::fs::create_dir_all(&vault_path).expect("create vault directory");

        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/notes/home")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/notes/home")
                    .header("authorization", "Bearer secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        // Authorized but the Vault does not exist: proves the token gate was
        // satisfied rather than short-circuiting before the handler ran.
        assert_eq!(authorized.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn vault_scoped_content_reads_reachable_unauthenticated_in_demo_mode() {
        // #109: exact reads and their contained resources stay reachable in
        // demo mode with no token — reaching the real handler (proven by the
        // structured `vault_not_found` body, not a generic router/static-file
        // 404) rather than the old #101-era posture where this whole group
        // was absent.
        let (demo_app, _demo_tmp, _demo_state) =
            app_for_tests_with_web_auth_and_demo_mode(None, true);
        let demo_response = demo_app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/notes/home")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(demo_response.status(), StatusCode::NOT_FOUND);
        let demo_body = json_body(demo_response).await;
        assert_eq!(demo_body["code"], "vault_not_found");
    }

    #[tokio::test]
    async fn vault_scoped_content_mutations_refuse_with_demo_read_only_in_demo_mode() {
        // Every content-mutation, attachment-upload, and write-capability
        // route in `vault_write.rs` (#109) must refuse before touching the
        // Vault's Markdown, rather than being absent.
        let (app, _tmp, _state) = app_for_tests_with_web_auth_and_demo_mode(None, true);
        let vault_id = "00000000-0000-4000-8000-000000000000";

        for (method, uri) in [
            ("POST", format!("/api/v1/vaults/{vault_id}/notes")),
            ("PUT", format!("/api/v1/vaults/{vault_id}/notes/home")),
            ("DELETE", format!("/api/v1/vaults/{vault_id}/notes/home")),
            (
                "PATCH",
                format!("/api/v1/vaults/{vault_id}/notes/home/rename"),
            ),
            (
                "PATCH",
                format!("/api/v1/vaults/{vault_id}/notes/home/move"),
            ),
            (
                "PATCH",
                format!("/api/v1/vaults/{vault_id}/notes/home/move-rename"),
            ),
            (
                "PATCH",
                format!("/api/v1/vaults/{vault_id}/notes/home/archive"),
            ),
            (
                "GET",
                format!("/api/v1/vaults/{vault_id}/write-capabilities"),
            ),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .method(method)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{method} {uri} should refuse in demo mode"
            );
            let body = json_body(response).await;
            assert_eq!(body["code"], "demo_read_only", "{method} {uri}");
        }

        let attachment_response = app
            .oneshot(attachment_upload_request(
                vault_id,
                "Attachments/demo.png",
                None,
            ))
            .await
            .expect("response");
        assert_eq!(attachment_response.status(), StatusCode::FORBIDDEN);
        let attachment_body = json_body(attachment_response).await;
        assert_eq!(attachment_body["code"], "demo_read_only");
    }

    // -----------------------------------------------------------------
    // #100: /api/v1/vaults/{scope}/{tree,recent,stats,graph,search} —
    // one-or-all collection reads and search
    // -----------------------------------------------------------------

    /// Collection reads (unlike exact reads) serve only the shared disposable
    /// cache's already-published Vault snapshot. The process-level worker that
    /// dispatches `VaultWorkKind::Index` is not started by this router fixture,
    /// so publish fixture snapshots directly through the same shared cache
    /// `VaultReadCore`/`VaultSearchCore` read from.
    fn publish_vault_snapshot(state: &AppState, vault_id: &str, vault_root: &std::path::Path) {
        use std::str::FromStr;
        let vault_id = crate::vault_registry::VaultId::from_str(vault_id).expect("parse vault id");
        let index = crate::vault::VaultIndex::build(vault_root).expect("build index");
        state
            .startup_sqlite
            .replace_vault_snapshot(vault_id, &index, state.embedder.as_ref())
            .expect("publish snapshot");
    }

    #[tokio::test]
    async fn vault_scope_tree_stats_graph_group_data_per_vault_for_all_scope() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first_root = tmp.path().join("first");
        let first = create_vault_with_files(
            &app,
            "First",
            &first_root,
            &[
                ("Home.md", "# Home\n\nfirst\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
            0,
        )
        .await;
        let second_root = tmp.path().join("second");
        let second = create_vault_with_files(
            &app,
            "Second",
            &second_root,
            &[
                ("Home.md", "# Home\n\nsecond\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
            1,
        )
        .await;
        publish_vault_snapshot(&_state, &first, &first_root);
        publish_vault_snapshot(&_state, &second, &second_root);

        let tree = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/tree")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(tree.status(), StatusCode::OK);
        let tree_body = json_body(tree).await;
        assert_eq!(tree_body["scope"], "all");
        assert_eq!(tree_body["partial"], false);
        assert_eq!(tree_body["data"].as_array().expect("tree data").len(), 2);
        assert_eq!(
            tree_body["participants"]
                .as_array()
                .expect("participants")
                .len(),
            2
        );
        for vault_tree in tree_body["data"].as_array().unwrap() {
            // The tree names its Vault; its Notes do not repeat it (#192).
            vault_tree["vault_id"].as_str().expect("vault_id");
            let root = &vault_tree["tree"];
            let notes = root["notes"].as_array().expect("notes");
            assert_eq!(root["note_count"], notes.len());
            // The route passes the default tree scope and always returns the
            // whole tree, so nothing is ever held back.
            assert!(root.get("truncated").is_none());
            for note in notes {
                assert!(note.get("vault_id").is_none());
                note["slug"].as_str().expect("slug");
            }
        }

        let stats = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/stats")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(stats.status(), StatusCode::OK);
        let stats_body = json_body(stats).await;
        assert_eq!(stats_body["data"].as_array().expect("stats data").len(), 2);
        assert!(
            stats_body["data"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["note_count"] == 2)
        );

        let graph = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/graph")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(graph.status(), StatusCode::OK);
        let graph_body = json_body(graph).await;
        let graph_data = graph_body["data"].as_array().expect("graph data");
        assert_eq!(graph_data.len(), 2);
        for vault_graph in graph_data {
            let vault_id = vault_graph["vault_id"].as_str().expect("vault_id");
            for edge in vault_graph["edges"].as_array().unwrap() {
                // No cross-Vault graph edges.
                assert_eq!(edge["vault_id"], vault_id);
            }
        }
        let vault_ids: std::collections::BTreeSet<_> = graph_data
            .iter()
            .map(|entry| entry["vault_id"].as_str().unwrap().to_string())
            .collect();
        assert!(vault_ids.contains(&first));
        assert!(vault_ids.contains(&second));
    }

    #[tokio::test]
    async fn vault_scoped_stats_detail_returns_the_rich_report_for_exactly_one_vault() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let root = tmp.path().join("first");
        let vault_id = create_vault_with_files(
            &app,
            "First",
            &root,
            &[
                (
                    "Home.md",
                    "---\ntags: [alpha]\n---\n# Home\n\none two three\n\n[[Shared]]",
                ),
                ("Shared.md", "# Shared\n\nfour five"),
            ],
            0,
        )
        .await;
        publish_vault_snapshot(&state, &vault_id, &root);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/stats/detail"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["vault_id"], vault_id);
        assert_eq!(body["stats"]["note_count"], 2);
        assert_eq!(body["stats"]["tag_count"], 1);
        assert_eq!(body["stats"]["link_count"], 1);
        assert_eq!(body["stats"]["most_linked"][0]["slug"], "shared", "{body}");

        let not_found = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/00000000-0000-4000-8000-000000000000/stats/detail")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
    }

    /// Home grows its list by asking again for a longer one (#850), so a
    /// longer answer has to open with the shorter one and reach every Note.
    #[tokio::test]
    async fn vault_scope_recent_serves_every_note_and_counts_the_vaults_that_answered() {
        let (app, tmp, state) = app_for_tests_with_web_auth(None);
        let mut roots = Vec::new();
        for (revision, (name, count)) in [("First", 30), ("Second", 10), ("Silent", 4)]
            .into_iter()
            .enumerate()
        {
            let root = tmp.path().join(name);
            let names: Vec<String> = (0..count).map(|n| format!("Note {n:02}.md")).collect();
            let files: Vec<(&str, &str)> = names.iter().map(|file| (file.as_str(), "x")).collect();
            let id = create_vault_with_files(&app, name, &root, &files, revision as u64).await;
            // Every Note shares one modification time, so the order rests on
            // the Vault and the slug alone.
            for file in &names {
                std::fs::File::open(root.join(file))
                    .and_then(|file| {
                        file.set_modified(
                            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
                        )
                    })
                    .expect("set modification time");
            }
            roots.push((id, root));
        }
        // The third Vault is never indexed, so it does not answer.
        for (id, root) in &roots[..2] {
            publish_vault_snapshot(&state, id, root);
        }

        let recent = async |scope: &str, query: &str| {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/vaults/{scope}/recent{query}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
            json_body(response).await
        };
        let rows = |body: &serde_json::Value| -> Vec<(String, String)> {
            body["data"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|note| {
                    (
                        note["vault_id"].as_str().expect("vault_id").to_string(),
                        note["slug"].as_str().expect("slug").to_string(),
                    )
                })
                .collect()
        };

        let default = recent("all", "").await;
        assert_eq!(rows(&default).len(), 5);
        assert_eq!(default["total"], 40);
        assert_eq!(default["partial"], true);
        assert_eq!(rows(&recent("all", "?limit=0").await).len(), 1);

        let whole = rows(&recent("all", "?limit=1000").await);
        let distinct: std::collections::BTreeSet<_> = whole.iter().cloned().collect();
        assert_eq!((whole.len(), distinct.len()), (40, 40));
        for limit in [6, 31, 40] {
            let step = rows(&recent("all", &format!("?limit={limit}")).await);
            assert_eq!(step, whole[..limit]);
        }

        let second = recent(&roots[1].0, "?limit=3").await;
        assert_eq!(rows(&second).len(), 3);
        assert_eq!(second["total"], 10);
    }

    #[tokio::test]
    async fn vault_scope_recent_and_search_flatten_across_vaults_and_honour_one_scope() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let first_root = tmp.path().join("first");
        let first = create_vault_with_files(
            &app,
            "First",
            &first_root,
            &[("Home.md", "# Home\n\nshared term")],
            0,
        )
        .await;
        let second_root = tmp.path().join("second");
        let second = create_vault_with_files(
            &app,
            "Second",
            &second_root,
            &[("Home.md", "# Home\n\nshared term")],
            1,
        )
        .await;
        publish_vault_snapshot(&_state, &first, &first_root);
        publish_vault_snapshot(&_state, &second, &second_root);

        let recent_all = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/recent")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(recent_all.status(), StatusCode::OK);
        let recent_all_body = json_body(recent_all).await;
        assert_eq!(
            recent_all_body["data"]
                .as_array()
                .expect("recent data")
                .len(),
            2
        );

        let recent_one = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{first}/recent"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(recent_one.status(), StatusCode::OK);
        let recent_one_body = json_body(recent_one).await;
        let recent_one_data = recent_one_body["data"].as_array().expect("recent one data");
        assert_eq!(recent_one_data.len(), 1);
        assert_eq!(recent_one_data[0]["vault_id"], first);

        let search_all = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search?q=shared&mode=keyword")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(search_all.status(), StatusCode::OK);
        let search_all_body = json_body(search_all).await;
        assert_eq!(search_all_body["scope"], "all");
        let results = search_all_body["data"]["results"]
            .as_array()
            .expect("search results");
        assert_eq!(results.len(), 2);
        let mut result_vault_ids: Vec<String> = results
            .iter()
            .map(|result| result["vault_id"].as_str().unwrap().to_string())
            .collect();
        result_vault_ids.sort();
        let mut expected = vec![first.clone(), second.clone()];
        expected.sort();
        assert_eq!(result_vault_ids, expected);

        let search_one = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{second}/search?q=shared&mode=keyword"
                    ))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(search_one.status(), StatusCode::OK);
        let search_one_body = json_body(search_one).await;
        let one_results = search_one_body["data"]["results"]
            .as_array()
            .expect("search one results");
        assert_eq!(one_results.len(), 1);
        assert_eq!(one_results[0]["vault_id"], second);
    }

    #[tokio::test]
    async fn vault_scope_zero_enabled_vaults_returns_a_complete_empty_envelope() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(None);

        for uri in [
            "/api/v1/vaults/all/tree",
            "/api/v1/vaults/all/recent",
            "/api/v1/vaults/all/stats",
            "/api/v1/vaults/all/graph",
            "/api/v1/vaults/all/search?q=anything",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "uri: {uri}");
            let body = json_body(response).await;
            assert_eq!(body["scope"], "all", "uri: {uri}");
            assert_eq!(body["partial"], false, "uri: {uri}");
            assert_eq!(
                body["participants"].as_array().expect("participants").len(),
                0,
                "uri: {uri}"
            );
            let data = &body["data"];
            let is_empty = data
                .as_array()
                .map(|array| array.is_empty())
                .unwrap_or_else(|| {
                    data["results"]
                        .as_array()
                        .expect("search results array")
                        .is_empty()
                });
            assert!(is_empty, "uri: {uri} data: {data}");
        }
    }

    #[tokio::test]
    async fn vault_scope_reports_structured_errors_for_invalid_scope_unknown_and_disabled_vault() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let vault_id = create_vault_with_files(
            &app,
            "Lifecycle",
            &tmp.path().join("lifecycle"),
            &[("Home.md", "# Home")],
            0,
        )
        .await;

        let invalid_scope = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/not-a-scope/tree")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(invalid_scope.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(invalid_scope).await["code"], "invalid_scope");

        let unknown_id = "00000000-0000-4000-8000-000000000000";
        let unknown = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{unknown_id}/stats"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(unknown).await["code"], "vault_not_found");

        let disable = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/vaults/{vault_id}/disable?expected_registry_revision=1"
                    ))
                    .method("POST")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disable.status(), StatusCode::OK);

        let disabled_read = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/vaults/{vault_id}/graph"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(disabled_read.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(disabled_read).await["code"], "vault_disabled");
    }

    #[tokio::test]
    async fn vault_scope_search_validates_query_and_applies_layer_selection_independently() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(None);
        let layered_root = tmp.path().join("layered");
        let layered = create_vault_with_files(
            &app,
            "Layered",
            &layered_root,
            &[
                ("sources/.hatchdoor-layer", "sources"),
                ("sources/Clipping.md", "# Clipping\n\nneedle"),
            ],
            0,
        )
        .await;
        let plain_root = tmp.path().join("plain");
        let plain = create_vault_with_files(
            &app,
            "Plain",
            &plain_root,
            &[("Home.md", "# Home\n\nneedle")],
            1,
        )
        .await;
        publish_vault_snapshot(&_state, &layered, &layered_root);
        publish_vault_snapshot(&_state, &plain, &plain_root);

        let missing_query = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(missing_query.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            json_body(missing_query).await["code"],
            "invalid_request_query"
        );

        let empty_query = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search?q=")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(empty_query.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(empty_query).await["code"], "invalid_search_query");

        // `tag` is a mode a response reports, never one a caller can ask for.
        let tag_mode = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search?q=%23topic&mode=tag")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(tag_mode.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(tag_mode).await["code"], "invalid_request_query");

        let absent_layer = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search?q=needle&mode=keyword&layers=ghost")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(absent_layer.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            json_body(absent_layer).await["code"],
            "invalid_layer_selection"
        );

        let selected_layer = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/search?q=needle&mode=keyword&layers=sources")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(selected_layer.status(), StatusCode::OK);
        let selected_layer_body = json_body(selected_layer).await;
        let results = selected_layer_body["data"]["results"]
            .as_array()
            .expect("results");
        assert_eq!(results.len(), 1);
        assert_ne!(results[0]["vault_id"], plain);
    }

    #[tokio::test]
    async fn vault_scope_routes_require_web_token_when_configured_and_reachable_unauthenticated_in_demo_mode()
     {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("secret")));

        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/tree")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/tree")
                    .header("authorization", "Bearer secret")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(authorized.status(), StatusCode::OK);

        // #109: one-or-all collection reads are pure reads, so they stay
        // reachable with no token at all in demo mode, unlike the old
        // #101-era posture where this whole group was absent (404).
        let (demo_app, _demo_tmp, _demo_state) =
            app_for_tests_with_web_auth_and_demo_mode(None, true);
        let demo_response = demo_app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/vaults/all/tree")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(demo_response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn vault_canonical_browser_note_url_reaches_the_spa_shell() {
        let (app, _tmp) = app_for_tests();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/v/00000000-0000-4000-8000-000000000000/n/home")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        // The discriminator is that this is *not* a router 404: the canonical
        // Note URL dispatches to the SPA shell rather than falling through.
        // Which success-side status the shell reports depends on whether
        // `frontend/dist` happens to exist — absent in CI and in a fresh
        // checkout (503), present for anyone who has run `just prod-check` or
        // `npm run build` (200). Asserting one of them makes the test pass or
        // fail on an untracked build artifact rather than on the routing this
        // covers, so accept both and pin the reason only in the 503 case.
        let status = response.status();
        assert!(
            status == StatusCode::OK || status == StatusCode::SERVICE_UNAVAILABLE,
            "canonical Note URL must reach the SPA shell, got {status}"
        );
        if status == StatusCode::SERVICE_UNAVAILABLE {
            let bytes = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            assert!(String::from_utf8_lossy(&bytes).contains("Frontend not built"));
        }
    }

    async fn get_status_and_body(uri: &str) -> (StatusCode, String) {
        let (app, _tmp) = app_for_tests();
        let response = app
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn unrecognised_address_reaches_the_spa_shell_as_a_404() {
        // Issue #302: a cold load of an address no route matches must reach the
        // app, which renders its own not-found state, rather than the static
        // file server's empty 404. The status stays 404 because the address is
        // not a page. Whether the app is there to serve depends on whether
        // `frontend/dist` happens to exist (see the canonical Note URL test
        // above), so only a built frontend pins the body.
        let built = std::path::Path::new("frontend/dist/index.html").exists();
        for uri in [
            "/nope",
            "/setting",
            "/v/00000000-0000-4000-8000-000000000000/n/20-projects/Beacon%20Launch.md",
        ] {
            let (status, body) = get_status_and_body(uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(
                body.contains("<div id=\"root\">"),
                built,
                "{uri} must be answered with the app shell when it is built, got {body:?}"
            );
        }
    }

    /// The built page, stood in for `frontend/dist/index.html` so the link
    /// preview tests (#512) do not depend on an untracked build artifact.
    const BUILT_PAGE: &str = "<!doctype html>\n<html lang=\"en\">\n  <head>\n    <meta charset=\"UTF-8\" />\n    <title>Hatchdoor</title>\n  </head>\n  <body>\n    <div id=\"root\"></div>\n  </body>\n</html>\n";

    const GENERAL_DESCRIPTION_TAG: &str = "<meta name=\"description\" content=\"Self-host your Obsidian vaults: a web UI for you, MCP for your AI agents. No Obsidian, no plugins required.\" />";

    /// A router over one enabled Vault and one disabled one, both registered
    /// directly because a demo instance refuses Vault creation. Returns the
    /// two Vault IDs, enabled first.
    async fn app_with_link_preview_vaults(
        web_bearer_token: Option<Arc<str>>,
        demo_mode: bool,
    ) -> (Router, TempDir, AppState, String, String) {
        crate::handlers::serve_test_index(BUILT_PAGE);
        let (app, tmp, state) =
            app_for_tests_with_web_auth_and_demo_mode(web_bearer_token, demo_mode);
        let public = tmp.path().join("public");
        std::fs::create_dir_all(public.join("sources")).expect("create layer directory");
        for (relative_path, contents) in [
            (
                "Beacon Launch.md",
                "---\ntags: [project]\n---\n# Beacon Launch\n\nThe **launch** plan for [[Beacon|the beacon]], run with `just launch`.\n\nA second paragraph.\n",
            ),
            (
                "Described.md",
                "---\ndescription: A summary the author wrote.\n---\nBody prose that loses to the property.\n",
            ),
            ("Diagram.md", "```mermaid\ngraph TD\n  A --> B\n```\n"),
            (
                "Rock & \"Roll\" <b>.md",
                "---\ndescription: 'Say \"hi\" &lt;/title&gt;&lt;script&gt;alert(1)&lt;/script&gt; <b>now</b>'\n---\n",
            ),
            ("sources/.hatchdoor-layer", "sources"),
            (
                "sources/Clipping.md",
                "A demoted clipping nobody browses.\n",
            ),
        ] {
            std::fs::write(public.join(relative_path), contents).expect("write fixture file");
        }
        let private = tmp.path().join("private");
        std::fs::create_dir_all(&private).expect("create disabled vault");
        std::fs::write(private.join("Secret Plan.md"), "Nobody may read this.\n")
            .expect("write disabled note");

        let ids = register_vaults_directly(
            &state,
            &[
                ("Public", public.as_path(), true),
                ("Private", private.as_path(), false),
            ],
        )
        .await;
        (app, tmp, state, ids[0].to_string(), ids[1].to_string())
    }

    async fn get_page(app: &Router, uri: &str) -> (StatusCode, String) {
        get_page_at(app, uri, "attacker.example").await
    }

    async fn get_page_at(app: &Router, uri: &str, host: &str) -> (StatusCode, String) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    // A link preview must never be built from these.
                    .header("host", host)
                    .header("x-forwarded-host", "forwarded.example")
                    .header("x-forwarded-proto", "https")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn set_public_url(state: &AppState, value: &str) {
        state
            .runtime_config
            .save([("HATCHDOOR_PUBLIC_URL".to_string(), value.to_string())])
            .expect("save public address");
    }

    #[tokio::test]
    async fn demo_note_address_previews_the_note_at_the_public_address() {
        let (app, _tmp, state, vault_id, _) = app_with_link_preview_vaults(None, true).await;
        set_public_url(&state, "https://demo.example.com/");

        let (status, page) = get_page(&app, &format!("/v/{vault_id}/n/beacon-launch")).await;
        assert_eq!(status, StatusCode::OK);
        let description = "The launch plan for the beacon, run with just launch.";
        for tag in [
            "<title>Beacon Launch · Hatchdoor</title>".to_string(),
            format!("<meta name=\"description\" content=\"{description}\" />"),
            "<meta property=\"og:title\" content=\"Beacon Launch\" />".to_string(),
            format!("<meta property=\"og:description\" content=\"{description}\" />"),
            "<meta property=\"og:type\" content=\"article\" />".to_string(),
            "<meta property=\"og:site_name\" content=\"Hatchdoor\" />".to_string(),
            format!(
                "<meta property=\"og:url\" content=\"https://demo.example.com/v/{vault_id}/n/beacon-launch\" />"
            ),
            "<meta property=\"og:image\" content=\"https://demo.example.com/link-preview.png\" />"
                .to_string(),
            "<meta property=\"og:image:width\" content=\"1200\" />".to_string(),
            "<meta property=\"og:image:height\" content=\"630\" />".to_string(),
            "<meta name=\"twitter:card\" content=\"summary_large_image\" />".to_string(),
        ] {
            assert!(page.contains(&tag), "{tag} missing from {page}");
        }
        assert!(page.contains("<div id=\"root\"></div>"));
        assert!(!page.contains(".example\"") && !page.contains("attacker"));

        // The setting applies live: clearing it drops the two absolute tags.
        set_public_url(&state, "");
        let (_, page) = get_page(&app, &format!("/v/{vault_id}/n/beacon-launch")).await;
        assert!(page.contains("<meta property=\"og:title\" content=\"Beacon Launch\" />"));
        assert!(!page.contains("og:image") && !page.contains("og:url"));
    }

    #[tokio::test]
    async fn demo_note_description_prefers_the_property_and_falls_back_to_the_general_one() {
        let (app, _tmp, _state, vault_id, _) = app_with_link_preview_vaults(None, true).await;

        let (_, described) = get_page(&app, &format!("/v/{vault_id}/n/described")).await;
        assert!(described.contains(
            "<meta property=\"og:description\" content=\"A summary the author wrote.\" />"
        ));
        assert!(!described.contains("Body prose"));

        let (_, diagram) = get_page(&app, &format!("/v/{vault_id}/n/diagram")).await;
        assert!(diagram.contains("<meta property=\"og:title\" content=\"Diagram\" />"));
        assert!(diagram.contains(GENERAL_DESCRIPTION_TAG));
        assert!(!diagram.contains("graph TD"));
    }

    #[tokio::test]
    async fn demo_preview_without_a_public_address_names_no_host() {
        let (app, _tmp, _state, vault_id, _) = app_with_link_preview_vaults(None, true).await;
        for uri in [
            format!("/v/{vault_id}/n/beacon-launch"),
            "/graph".to_string(),
        ] {
            let (status, page) = get_page(&app, &uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(page.contains("<meta property=\"og:title\""), "{uri}");
            assert!(page.contains("<meta property=\"og:description\""), "{uri}");
            assert!(page.contains("<meta name=\"twitter:card\" content=\"summary\" />"));
            for absent in [
                "og:image",
                "og:url",
                "attacker.example",
                "forwarded.example",
                "http",
            ] {
                assert!(
                    !page.contains(absent),
                    "{uri} must not carry {absent}: {page}"
                );
            }
        }
    }

    #[tokio::test]
    async fn demo_general_pages_carry_the_general_wording() {
        let (app, _tmp, state, _, _) = app_with_link_preview_vaults(None, true).await;
        set_public_url(&state, "https://demo.example.com");
        for (uri, status, title) in [
            ("/", StatusCode::OK, "Hatchdoor"),
            ("/graph", StatusCode::OK, "Graph · Hatchdoor"),
            ("/stats", StatusCode::OK, "Stats · Hatchdoor"),
            ("/settings", StatusCode::OK, "Settings · Hatchdoor"),
            ("/nope", StatusCode::NOT_FOUND, "Hatchdoor"),
        ] {
            let (answered, page) = get_page(&app, uri).await;
            assert_eq!(answered, status, "{uri}");
            assert!(
                page.contains(&format!("<title>{title}</title>")),
                "{uri}: {page}"
            );
            assert!(page.contains(GENERAL_DESCRIPTION_TAG), "{uri}");
            assert!(page.contains("<meta property=\"og:title\" content=\"Hatchdoor\" />"));
            assert!(page.contains("<meta property=\"og:type\" content=\"website\" />"));
            assert!(page.contains(&format!(
                "<meta property=\"og:url\" content=\"https://demo.example.com{uri}\" />"
            )));
        }
        // A reserved prefix still gets its bare 404, preview or not.
        assert_eq!(
            get_page(&app, "/api/nope").await,
            (StatusCode::NOT_FOUND, String::new())
        );
    }

    #[tokio::test]
    async fn demo_preview_names_nothing_the_demo_read_refuses() {
        let (app, _tmp, _state, vault_id, disabled_vault_id) =
            app_with_link_preview_vaults(None, true).await;
        for uri in [
            format!("/v/{vault_id}/n/no-such-note"),
            // A note on a demoted layer, which the demo does not serve.
            format!("/v/{vault_id}/n/clipping"),
            format!("/v/{disabled_vault_id}/n/secret-plan"),
            "/v/00000000-0000-4000-8000-000000000000/n/beacon-launch".to_string(),
            "/v/not-a-vault-id/n/beacon-launch".to_string(),
            format!("/v/{vault_id}/n/%FF"),
        ] {
            let (status, page) = get_page(&app, &uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(page.contains("<title>Hatchdoor</title>"), "{uri}: {page}");
            assert!(page.contains(GENERAL_DESCRIPTION_TAG), "{uri}");
            assert!(page.contains("<meta property=\"og:type\" content=\"website\" />"));
            for withheld in [
                "Clipping",
                "clipping nobody",
                "Secret",
                "Nobody may",
                "Private",
            ] {
                assert!(!page.contains(withheld), "{uri} leaked {withheld}: {page}");
            }
        }
    }

    #[tokio::test]
    async fn demo_preview_escapes_a_hostile_title_and_description() {
        let (app, _tmp, _state, vault_id, _) = app_with_link_preview_vaults(None, true).await;
        let slug = crate::vault::slugify("Rock & \"Roll\" <b>");
        let (status, page) = get_page(
            &app,
            &format!("/v/{vault_id}/n/{}", slug.replace(' ', "%20")),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("<title>Rock &amp; &quot;Roll&quot; &lt;b&gt; · Hatchdoor</title>"),
            "{page}"
        );
        assert!(page.contains(
            "<meta property=\"og:title\" content=\"Rock &amp; &quot;Roll&quot; &lt;b&gt;\" />"
        ));
        assert!(page.contains(
            "content=\"Say &quot;hi&quot; &lt;/title&gt;&lt;script&gt;alert(1)&lt;/script&gt; now\" />"
        ));
        assert_eq!(page.matches("</title>").count(), 1);
        assert!(!page.contains("<script") && !page.contains("<b>"));
    }

    #[tokio::test]
    async fn outside_demo_mode_the_page_is_the_built_file_byte_for_byte() {
        for web_bearer_token in [None, Some(Arc::<str>::from("secret"))] {
            let (app, _tmp, state, vault_id, _) =
                app_with_link_preview_vaults(web_bearer_token.clone(), false).await;
            set_public_url(&state, "https://notes.example.com");
            for (uri, status) in [
                ("/".to_string(), StatusCode::OK),
                ("/graph".to_string(), StatusCode::OK),
                ("/stats".to_string(), StatusCode::OK),
                ("/settings".to_string(), StatusCode::OK),
                (format!("/v/{vault_id}/n/beacon-launch"), StatusCode::OK),
                (format!("/v/{vault_id}/n/no-such-note"), StatusCode::OK),
                ("/nope".to_string(), StatusCode::NOT_FOUND),
            ] {
                // Without a web token the instance answers only its own names
                // (#629), so the page is asked for at the public address.
                assert_eq!(
                    get_page_at(&app, &uri, "notes.example.com").await,
                    (status, BUILT_PAGE.to_string()),
                    "{uri} with token {web_bearer_token:?}"
                );
            }
        }
    }

    #[test]
    fn the_link_preview_picture_is_1200_by_630_and_small_enough_for_chat_apps() {
        let picture = std::fs::read("frontend/public/link-preview.png").expect("picture");
        assert_eq!(&picture[..8], b"\x89PNG\r\n\x1a\n");
        // The IHDR chunk opens every PNG: width then height, big-endian.
        let dimension = |at: usize| u32::from_be_bytes(picture[at..at + 4].try_into().unwrap());
        assert_eq!((dimension(16), dimension(20)), (1200, 630));
        assert!(picture.len() < 300 * 1024, "{} bytes", picture.len());
    }

    #[tokio::test]
    async fn the_link_preview_picture_needs_no_token() {
        // A chat app's fetcher holds no token. Whether the file is there to
        // serve depends on `frontend/dist` (see the canonical Note URL test
        // above), so an unbuilt frontend pins only that no token was asked for.
        let built = std::path::Path::new("frontend/dist/link-preview.png").exists();
        for demo_mode in [true, false] {
            let web_bearer_token = (!demo_mode).then(|| Arc::<str>::from("secret"));
            let (app, _tmp, _state) =
                app_for_tests_with_web_auth_and_demo_mode(web_bearer_token, demo_mode);
            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/link-preview.png")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            let expected = if built {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            };
            assert_eq!(response.status(), expected, "demo mode {demo_mode}");
            if built {
                assert_eq!(response.headers()["content-type"], "image/png");
            }
        }
    }

    #[tokio::test]
    async fn reserved_prefixes_keep_their_bare_404() {
        // The API, Vault asset and health prefixes are never answered with the
        // app, matching the service worker's navigation denylist.
        for uri in [
            "/api/nope",
            "/api/v1/nope",
            "/vault-assets/nope.png",
            "/health/nope",
            "/healthz",
        ] {
            let (status, body) = get_status_and_body(uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(
                !body.contains("<div id=\"root\">"),
                "{uri} must not be answered with the app shell, got {body:?}"
            );
        }
    }

    fn folders_request(query: &str, token: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri(format!("/api/v1/folders{query}"));
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.body(Body::empty()).expect("request")
    }

    #[tokio::test]
    async fn folders_lists_the_vault_mount_behind_the_web_token() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let mount = tmp.path().join("mount");
        std::fs::create_dir_all(mount.join("Notes/Sub")).expect("mkdir");
        std::fs::write(mount.join("Notes/a.md"), "# a\n").expect("write");
        std::fs::create_dir_all(mount.join(".git")).expect("mkdir");

        for token in [None, Some("wrong")] {
            let response = app
                .clone()
                .oneshot(folders_request("", token))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        }

        let response = app
            .clone()
            .oneshot(folders_request("", Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["root_found"], true);
        assert_eq!(body["root"], mount.to_str().expect("utf-8 mount"));
        assert_eq!(body["path"], "");
        assert_eq!(
            body["folders"],
            serde_json::json!([{
                "name": "Notes",
                "path": "Notes",
                "markdown": {"count": 1, "at_least": false},
                "vault": null,
                "has_subfolders": true,
            }])
        );
        assert_eq!(body["skipped_invalid_names"], 0);

        let nested = app
            .clone()
            .oneshot(folders_request("?path=Notes", Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(nested.status(), StatusCode::OK);
        assert_eq!(json_body(nested).await["folders"][0]["path"], "Notes/Sub");

        for (query, status, code) in [
            (
                "?path=../..",
                StatusCode::BAD_REQUEST,
                "folder_outside_root",
            ),
            ("?path=Missing", StatusCode::NOT_FOUND, "folder_not_found"),
            ("?path=.git", StatusCode::NOT_FOUND, "folder_not_found"),
        ] {
            let response = app
                .clone()
                .oneshot(folders_request(query, Some("web-secret")))
                .await
                .expect("response");
            assert_eq!(response.status(), status, "{query}");
            assert_eq!(json_body(response).await["code"], code, "{query}");
        }
    }

    #[tokio::test]
    async fn folders_answers_a_missing_mount_with_an_empty_listing() {
        let (app, _tmp, _state) = app_for_tests_with_state();
        let response = app
            .oneshot(folders_request("", None))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["root_found"], false);
        assert_eq!(body["folders"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn folders_is_refused_in_demo_mode_with_or_without_a_token() {
        for web_token in [None, Some(Arc::<str>::from("web-secret"))] {
            let (app, tmp, _state) =
                app_for_tests_with_web_auth_and_demo_mode(web_token.clone(), true);
            std::fs::create_dir_all(tmp.path().join("mount/Notes")).expect("mkdir");
            for token in [None, web_token.as_deref()] {
                let response = app
                    .clone()
                    .oneshot(folders_request("", token))
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{token:?}");
                assert_eq!(json_body(response).await["code"], "demo_read_only");
            }
        }
    }

    fn create_folder_request(body: serde_json::Value, token: Option<&str>) -> Request<Body> {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/v1/folders")
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.body(Body::from(body.to_string())).expect("request")
    }

    #[tokio::test]
    async fn folders_creates_one_folder_behind_the_web_token() {
        let (app, tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let mount = tmp.path().join("mount");
        std::fs::create_dir_all(mount.join("Notes")).expect("mkdir");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).expect("mkdir");
        std::os::unix::fs::symlink(&outside, mount.join("Link")).expect("symlink");
        let body = serde_json::json!({"parent": "Notes", "name": "Journal"});

        for token in [None, Some("wrong")] {
            let response = app
                .clone()
                .oneshot(create_folder_request(body.clone(), token))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        }
        assert!(!mount.join("Notes/Journal").exists());

        let response = app
            .clone()
            .oneshot(create_folder_request(body.clone(), Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            json_body(response).await,
            serde_json::json!({
                "name": "Journal",
                "path": "Notes/Journal",
                "markdown": {"count": 0, "at_least": false},
                "vault": null,
                "has_subfolders": false,
            })
        );
        assert!(mount.join("Notes/Journal").is_dir());
        assert_eq!(
            std::fs::read_dir(mount.join("Notes/Journal"))
                .expect("read")
                .count(),
            0
        );

        // The parent defaults to the mount itself.
        let top = app
            .clone()
            .oneshot(create_folder_request(
                serde_json::json!({"name": "Top"}),
                Some("web-secret"),
            ))
            .await
            .expect("response");
        assert_eq!(top.status(), StatusCode::CREATED);
        assert_eq!(json_body(top).await["path"], "Top");

        for (body, status, code) in [
            (body, StatusCode::CONFLICT, "folder_name_taken"),
            (
                serde_json::json!({"parent": "", "name": "a/b"}),
                StatusCode::BAD_REQUEST,
                "folder_name_invalid",
            ),
            (
                serde_json::json!({"parent": "..", "name": "Out"}),
                StatusCode::BAD_REQUEST,
                "folder_outside_root",
            ),
            (
                serde_json::json!({"parent": "Missing", "name": "New"}),
                StatusCode::NOT_FOUND,
                "folder_parent_not_found",
            ),
            (
                serde_json::json!({"parent": "Link", "name": "New"}),
                StatusCode::NOT_FOUND,
                "folder_parent_not_found",
            ),
            (
                serde_json::json!({"name": "New", "recursive": true}),
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request_body",
            ),
        ] {
            let response = app
                .clone()
                .oneshot(create_folder_request(body.clone(), Some("web-secret")))
                .await
                .expect("response");
            assert_eq!(response.status(), status, "{body}");
            assert_eq!(json_body(response).await["code"], code, "{body}");
        }
        assert!(!tmp.path().join("Out").exists());
        assert!(!outside.join("New").exists());
    }

    #[tokio::test]
    async fn folders_creation_answers_a_missing_mount_without_making_it() {
        let (app, tmp, _state) = app_for_tests_with_state();
        let response = app
            .oneshot(create_folder_request(
                serde_json::json!({"name": "New"}),
                None,
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(response).await["code"], "folder_mount_not_found");
        assert!(!tmp.path().join("mount").exists());
    }

    #[tokio::test]
    async fn folders_creation_is_refused_in_demo_mode_with_or_without_a_token() {
        for web_token in [None, Some(Arc::<str>::from("web-secret"))] {
            let (app, tmp, _state) =
                app_for_tests_with_web_auth_and_demo_mode(web_token.clone(), true);
            std::fs::create_dir_all(tmp.path().join("mount")).expect("mkdir");
            for token in [None, web_token.as_deref()] {
                let response = app
                    .clone()
                    .oneshot(create_folder_request(
                        serde_json::json!({"name": "New"}),
                        token,
                    ))
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{token:?}");
                assert_eq!(json_body(response).await["code"], "demo_read_only");
            }
            assert!(!tmp.path().join("mount/New").exists());
        }
    }

    fn whats_new_request(token: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri("/api/v1/whats-new");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.body(Body::empty()).expect("request")
    }

    #[tokio::test]
    async fn whats_new_reports_the_version_record_behind_the_web_token() {
        let (_app, _tmp, mut state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        state.instance_versions = Arc::new(crate::instance_state::VersionRecord {
            current: "2.8.0".into(),
            previous: Some("2.7.0".into()),
            fresh_install: None,
        });
        let app = build_router(state, Some(Arc::from("web-secret")));

        for token in [None, Some("wrong")] {
            let response = app
                .clone()
                .oneshot(whats_new_request(token))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        }

        let response = app
            .oneshot(whats_new_request(Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body = json_body(response).await;
        assert_eq!(body["version"], crate::config::version_string());
        assert_eq!(body["previous_version"], "2.7.0");
        assert_eq!(body["fresh_install"], false);
        assert!(body["releases"].is_array());
    }

    fn app_docs_request(token: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri("/api/v1/docs/whats-new.md");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.body(Body::empty()).expect("request")
    }

    #[tokio::test]
    async fn the_app_docs_address_serves_whats_new_on_an_instance_with_no_web_token() {
        let (app, _tmp, _state) = app_for_tests_with_state();
        let response = app
            .clone()
            .oneshot(app_docs_request(None))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()["content-type"],
            "text/markdown; charset=utf-8"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert!(String::from_utf8_lossy(&body).starts_with("# What's new"));

        // The public address keeps refusing it (ADR-38 decision 6).
        let public = app
            .oneshot(
                Request::builder()
                    .uri("/docs/whats-new.md")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(public.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_app_docs_address_needs_the_web_token_when_one_is_configured() {
        let (app, _tmp, _state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        for token in [None, Some("wrong")] {
            let response = app
                .clone()
                .oneshot(app_docs_request(token))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        }
        let response = app
            .oneshot(app_docs_request(Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_app_docs_address_is_refused_in_demo_mode_with_or_without_a_token() {
        for web_token in [None, Some(Arc::<str>::from("web-secret"))] {
            let (app, _tmp, _state) =
                app_for_tests_with_web_auth_and_demo_mode(web_token.clone(), true);
            for token in [None, web_token.as_deref()] {
                let response = app
                    .clone()
                    .oneshot(app_docs_request(token))
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{token:?}");
                assert_eq!(json_body(response).await["code"], "demo_read_only");
            }
        }
    }

    #[tokio::test]
    async fn whats_new_on_a_fresh_install_says_so() {
        let (_app, _tmp, mut state) = app_for_tests_with_state();
        state.instance_versions = Arc::new(crate::instance_state::VersionRecord {
            current: "2.8.0".into(),
            previous: None,
            fresh_install: Some("2.8.0".into()),
        });
        let response = build_router(state, None)
            .oneshot(whats_new_request(None))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["previous_version"], serde_json::Value::Null);
        // The browser shows nothing on a fresh install, whatever is listed.
        assert_eq!(body["fresh_install"], true);
    }

    #[tokio::test]
    async fn whats_new_after_upgrading_a_fresh_install_is_no_longer_fresh() {
        let (_app, _tmp, mut state) = app_for_tests_with_state();
        state.instance_versions = Arc::new(crate::instance_state::VersionRecord {
            current: "2.9.0".into(),
            previous: Some("2.8.0".into()),
            fresh_install: Some("2.8.0".into()),
        });
        let response = build_router(state, None)
            .oneshot(whats_new_request(None))
            .await
            .expect("response");
        let body = json_body(response).await;
        assert_eq!(body["previous_version"], "2.8.0");
        assert_eq!(body["fresh_install"], false);
    }

    #[tokio::test]
    async fn whats_new_is_refused_in_demo_mode_with_or_without_a_token() {
        for web_token in [None, Some(Arc::<str>::from("web-secret"))] {
            let (app, _tmp, _state) =
                app_for_tests_with_web_auth_and_demo_mode(web_token.clone(), true);
            for token in [None, web_token.as_deref()] {
                let response = app
                    .clone()
                    .oneshot(whats_new_request(token))
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{token:?}");
                assert_eq!(json_body(response).await["code"], "demo_read_only");
            }
        }
    }

    #[test]
    fn a_start_with_a_registry_or_settings_on_disk_is_an_upgrade() {
        let running =
            crate::instance_state::base_version(&crate::config::version_string()).to_string();
        for existing in [None, Some("vaults.json"), Some("settings.json")] {
            let directory = tempfile::tempdir().expect("temporary directory");
            let registry = directory.path().join("vaults.json");
            let settings = directory.path().join("settings.json");
            if let Some(file) = existing {
                std::fs::write(directory.path().join(file), "{}").expect("write");
            }
            let store = crate::instance_state::InstanceStateStore::beside_registry(&registry);
            let record = record_instance_start(&store, is_existing_install(&registry, &settings));
            assert_eq!(record.current, running);
            match existing {
                None => {
                    assert_eq!(record.previous, None);
                    assert_eq!(record.fresh_install.as_deref(), Some(running.as_str()));
                }
                Some(_) => {
                    // A 2.7.0 build has no earlier version to point at.
                    let expected = (running != "2.7.0").then_some("2.7.0");
                    assert_eq!(record.previous.as_deref(), expected);
                    assert_eq!(record.fresh_install, None);
                }
            }
        }
    }

    /// A state whose usage report is on and kept in `tmp`, plus the store
    /// its record is written to.
    fn state_with_the_usage_report_on(
        mut state: AppState,
        tmp: &TempDir,
    ) -> (AppState, crate::instance_state::InstanceStateStore) {
        let store =
            crate::instance_state::InstanceStateStore::new(tmp.path().join("state/instance.json"));
        state
            .runtime_config
            .save([(
                crate::usage_report::USAGE_REPORT_SETTING.to_string(),
                "true".to_string(),
            )])
            .expect("turn the usage report on");
        state.usage_report = Arc::new(crate::usage_report::UsageReport::new(
            store.clone(),
            state.runtime_config.clone(),
            false,
        ));
        state.usage_report.reconcile();
        (state, store)
    }

    /// The day the usage report last saw a web request, once the save the
    /// middleware started has landed.
    async fn recorded_web_day(store: &crate::instance_state::InstanceStateStore) -> Option<String> {
        for _ in 0..200 {
            let section = store.section::<serde_json::Value>("usage_report");
            if let Some(day) = section
                .as_ref()
                .and_then(|section| section["web_seen"].as_str())
            {
                return Some(day.to_string());
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        None
    }

    #[tokio::test]
    async fn a_web_request_let_in_by_the_token_counts_as_web_activity() {
        let (_app, tmp, state) = app_for_tests_with_web_auth(Some(Arc::from("web-secret")));
        let (state, store) = state_with_the_usage_report_on(state, &tmp);
        let app = build_router(state, Some(Arc::from("web-secret")));

        // Neither a public route nor a refused request is web activity.
        let health = Request::builder().uri("/health").body(Body::empty());
        app.clone()
            .oneshot(health.expect("request"))
            .await
            .expect("response");
        let refused = app
            .clone()
            .oneshot(whats_new_request(Some("wrong")))
            .await
            .expect("response");
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let section = store.section::<serde_json::Value>("usage_report");
        assert_eq!(
            section.expect("the install ID")["web_seen"],
            serde_json::Value::Null
        );

        let response = app
            .oneshot(whats_new_request(Some("web-secret")))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let today = chrono::Utc::now().date_naive().to_string();
        let recorded = recorded_web_day(&store)
            .await
            .expect("web activity recorded");
        // The request and this line can fall either side of midnight UTC.
        assert!(recorded <= today && recorded.len() == 10, "{recorded}");
    }

    #[tokio::test]
    async fn a_web_request_counts_as_web_activity_on_an_install_with_no_token() {
        let (_app, tmp, state) = app_for_tests_with_state();
        let (state, store) = state_with_the_usage_report_on(state, &tmp);

        let response = build_router(state, None)
            .oneshot(whats_new_request(None))
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        assert!(recorded_web_day(&store).await.is_some());
    }

    #[tokio::test]
    async fn a_web_request_is_not_recorded_while_the_usage_report_is_off() {
        // A real store, so a recorded request would land on disk: the
        // fixture's inert report has none and could never write one (#581).
        let (_app, tmp, state) = app_for_tests_with_state();
        let (state, store) = state_with_the_usage_report_on(state, &tmp);
        assert!(
            store.section::<serde_json::Value>("usage_report").is_some(),
            "the install ID is saved while the report is on"
        );
        // Off the way a settings save turns it off, before any request
        // arrives, so the record holds no web day yet.
        state
            .runtime_config
            .save([(
                crate::usage_report::USAGE_REPORT_SETTING.to_string(),
                "false".to_string(),
            )])
            .expect("turn the usage report off");
        state.usage_report.reconcile();
        assert!(store.section::<serde_json::Value>("usage_report").is_none());

        let response = build_router(state, None)
            .oneshot(whats_new_request(None))
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(store.section::<serde_json::Value>("usage_report").is_none());
    }

    #[tokio::test]
    async fn a_later_start_reuses_the_stored_dimension_without_the_server() {
        let model = ExternalSearchModel::new(
            &crate::embed::external::fake_server::closed_address(),
            "m",
            None,
            "",
            "",
        );
        let sqlite = Arc::new(SqliteCache::in_memory(768).expect("cache"));
        sqlite
            .set_metadata("embedder_id", &model.identity(1024))
            .expect("stamp");

        let embedder = tokio::time::timeout(
            Duration::from_secs(5),
            connect_external_search_model(
                sqlite,
                model.clone(),
                StartupTracker::terms_required(),
                Duration::from_secs(60),
                Duration::from_secs(2),
                crate::app_state::ShutdownSignal::default(),
            ),
        )
        .await
        .expect("no wait for the server")
        .expect("embedder");

        assert_eq!(embedder.embedding_dim(), 1024);
        assert_eq!(embedder.identity(), model.identity(1024));
    }

    #[tokio::test]
    async fn a_later_start_takes_the_new_dimension_a_server_answers_with() {
        let server = crate::embed::external::fake_server::FakeServer::answering(vec![1.0; 3]);
        let model = ExternalSearchModel::new(&server.url, "m", None, "", "");
        let sqlite = Arc::new(SqliteCache::in_memory(768).expect("cache"));
        sqlite
            .set_metadata("embedder_id", &model.identity(2))
            .expect("stamp");

        let embedder = connect_external_search_model(
            sqlite,
            model.clone(),
            StartupTracker::terms_required(),
            Duration::from_secs(60),
            Duration::from_secs(5),
            crate::app_state::ShutdownSignal::default(),
        )
        .await
        .expect("embedder");

        assert_eq!(embedder.embedding_dim(), 3);
        assert_ne!(
            embedder.identity(),
            model.identity(2),
            "the index is rebuilt"
        );
    }

    #[tokio::test]
    async fn a_first_start_waits_at_the_setup_screen_while_the_server_is_down() {
        let url = crate::embed::external::fake_server::closed_address();
        let model = ExternalSearchModel::new(&url, "m", Some("sk-hidden"), "", "");
        let sqlite = Arc::new(SqliteCache::in_memory(768).expect("cache"));
        // Another model's index does not give this one a dimension.
        sqlite
            .set_metadata(
                "embedder_id",
                "NomicEmbedTextV15-768-max1024-fastembed-v5-ctx1",
            )
            .expect("stamp");
        let tracker = StartupTracker::terms_required();
        tracker.set_connecting();
        let shutdown = crate::app_state::ShutdownSignal::default();
        let task = tokio::spawn(connect_external_search_model(
            sqlite,
            model,
            tracker.clone(),
            Duration::from_millis(50),
            Duration::from_secs(5),
            shutdown.clone(),
        ));

        let mut reason = None;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            reason = tracker.connect_failure();
            if reason.is_some() {
                break;
            }
        }
        let reason = reason.expect("get_model_setup_status can say why it waits");
        assert!(
            reason.contains(&format!("Can't reach the search model at {url}")),
            "{reason}"
        );
        assert!(!reason.contains("sk-hidden"), "{reason}");
        let status = tracker.status();
        assert_eq!(status.step, Some("connect"));
        assert_eq!(
            status.message.as_deref(),
            Some(crate::startup::EXTERNAL_MODEL_WAITING)
        );
        assert!(!task.is_finished(), "it keeps trying");

        shutdown.trigger();
        let ended = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("shutdown ends the wait")
            .expect("join");
        assert!(ended.is_none());
    }

    #[tokio::test]
    async fn a_first_start_connects_once_the_server_answers() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = calls.clone();
        let server = crate::embed::external::fake_server::FakeServer::start(Box::new(move |_| {
            if counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
                (503, "loading".to_string())
            } else {
                (
                    200,
                    r#"{"data":[{"index":0,"embedding":[1.0,2.0,3.0]}]}"#.to_string(),
                )
            }
        }));
        let model = ExternalSearchModel::new(&server.url, "m", None, "", "");

        let embedder = tokio::time::timeout(
            Duration::from_secs(10),
            connect_external_search_model(
                Arc::new(SqliteCache::in_memory(768).expect("cache")),
                model,
                StartupTracker::terms_required(),
                Duration::from_millis(20),
                Duration::from_secs(5),
                crate::app_state::ShutdownSignal::default(),
            ),
        )
        .await
        .expect("connects")
        .expect("embedder");

        assert_eq!(embedder.embedding_dim(), 3);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// The external search model comes from the environment for the life of
    /// the process (ADR-56): neither a Gemma choice nor a retry replaces it,
    /// even once startup has settled and released the setup claim.
    #[tokio::test]
    async fn no_model_choice_replaces_an_external_search_model() {
        let (_app, tmp, mut state) = app_for_tests_with_state();
        state.model_setup =
            Arc::new(
                ModelSetup::new(tmp.path().join("models")).with_external(Some(
                    ExternalSearchModel::new("http://gpu:8000/v1", "m", None, "", ""),
                )),
            );
        state
            .model_setup
            .decline_gemma()
            .expect("an earlier Nomic choice");
        state.model_setup_started.store(false, Ordering::Release);
        let app = build_router(state.clone(), None);
        for path in [
            "/api/model/accept-gemma",
            "/api/model/decline-gemma",
            "/api/model/retry",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .method("POST")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::CONFLICT, "{path}");
        }
        assert!(!spawn_model_startup(state.clone(), SelectedModel::Nomic));
        assert!(!state.model_setup_started.load(Ordering::Acquire));
    }
}
