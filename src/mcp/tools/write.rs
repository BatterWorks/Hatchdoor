//! Vault-scoped MCP tools: note and attachment writes. The mutations —
//! [`WRITE_OPS`], dispatched by [`dispatch_write_tool`] — are gated by
//! `HATCHDOOR_MCP_WRITE_ENABLED` at the dispatch layer in `mod.rs`.
//!
//! Since #186 every mutation here is JSON-RPC shaping and nothing else: parse
//! this tool's arguments, hand them to the Vault mutation core
//! ([`crate::vault_mutation`]), and turn the typed outcome or the structured
//! error into a tool result or a JSON-RPC failure. The Vault gate, the
//! mutation lock, the index build, the slug lookup, the marker and noise
//! refusals, the archive prefix, the off-runtime write, and the write-error
//! translation all live there, shared with the HTTP routes. What stays here
//! is what only this transport knows: its own argument names and wording, the
//! `replace_section` mode spelling, and the base64 envelope `import_attachment`
//! arrives in.
//!
//! Only mutations live here. The three read tools that used to sit alongside
//! them for this module's Vault-scoping helpers (`list_note_attachments`,
//! `get_attachment`, `get_frontmatter`) moved to `read.rs` in #188, once the
//! read core took over the gating those helpers provided.

// Every argument struct below deserializes `vault_id` it never reads: the
// Vault is resolved from the raw arguments before any of them are parsed, and
// `deny_unknown_fields` would reject the field if it were dropped. Kept as a
// declared field rather than ignored, so an old client sending it still gets a
// structured invalid-parameter response for anything genuinely unrecognized.
#![allow(dead_code)]

use serde::Deserialize;
use serde_json::{Value, json};

use std::str::FromStr;
use std::sync::Arc;

use crate::app_state::AppState;
use crate::git::WriteOrigin;
use crate::mcp::results::UploadKind;
use crate::runtime_config::ConfigSnapshot;
use crate::transfer_link::UploadRequest;
use crate::vault::{AttachmentOutcome, SectionMode};
use crate::vault_error::VaultOperationError;
use crate::vault_mutation::{NoteWriteOutcome, VaultMutation, is_note_upload_target};
use crate::vault_read::{VaultReadCore, VaultReadError};
use crate::vault_registry::VaultId;
use crate::vault_runtime::VaultControlBlock;

use super::super::config::McpConfig;
use super::super::protocol::{JsonRpcFailure, tool_success};
use super::{non_empty_argument, write_tool_annotations};

/// A target resolved from the explicit MCP `vault_id`.  It is intentionally
/// not recoverable from `AppState`'s legacy single-Vault fields.
pub(super) struct McpVault {
    pub(super) vault_id: VaultId,
    control: VaultControlBlock,
    /// The live settings snapshot bound when this target was resolved, so the
    /// mutation core reads the same instance-wide defaults (the archive
    /// folder) the rest of this call does.
    settings: Arc<ConfigSnapshot>,
    /// The origin of every write this call makes: MCP, with the name the
    /// calling client sent (ADR-49). One per call, so every item of a
    /// `batch` shares it.
    origin: WriteOrigin,
}

impl McpVault {
    /// The mutation core's view of this Vault, carrying this call's
    /// `commit_summary` so the write it runs reaches the body of the commit
    /// that records it (#249). `scoped_vault` has already gated it and
    /// applied the core's own `ensure_mutable`, and the dispatcher holds its
    /// mutation lock (`mod.rs` for the length of one tool call, `batch.rs`
    /// for the length of a whole batch), which is why the operations below
    /// never re-take it.
    fn mutation(&self, commit_summary: Option<String>) -> VaultMutation {
        VaultMutation::gated(
            self.vault_id,
            self.control.clone(),
            Arc::clone(&self.settings),
            self.origin.clone(),
        )
        .with_commit_summary(commit_summary)
    }

    /// Whether the control block this target was resolved from is still the
    /// live one. A Vault definition edit reconciles a replacement block and
    /// revokes this one, so a caller holding a guard across that window —
    /// `batch`, for the length of a whole call — asks here before running
    /// another operation on it.
    pub(super) fn still_admits_operations(&self) -> bool {
        self.control.is_accepting_operations()
    }

    /// Whether `self` serializes against a guard taken from `other`. True for
    /// a replacement block that inherited the retiring one's write exclusion,
    /// which is what a definition edit produces (issue #321).
    pub(super) fn shares_write_exclusion(&self, other: &Self) -> bool {
        self.control
            .write_exclusion()
            .is_same(&other.control.write_exclusion())
    }
}

/// Resolve the explicit `vault_id` without asserting anything about the
/// Vault's write posture, so [`scoped_vault`] can apply the capability check
/// separately and report it as its own outcome.
fn readable_vault_by_id(
    state: &AppState,
    vault_id: VaultId,
    config: &McpConfig,
) -> Result<McpVault, JsonRpcFailure> {
    let core = VaultReadCore::new(&state.startup_sqlite, &state.vaults);
    let control = core.control_block(vault_id).map_err(vault_error)?;
    Ok(McpVault {
        vault_id,
        control,
        settings: state.runtime_snapshot(),
        origin: WriteOrigin::mcp(config.client_name.as_deref()),
    })
}

/// The `vault_id` a write item addresses, parsed but not resolved. `batch`
/// reads it out of every write item up front, before anything is resolved or
/// locked, to put its lock acquisitions in a canonical order.
pub(super) fn parse_vault_id(arguments: &Value) -> Result<VaultId, JsonRpcFailure> {
    let raw = arguments
        .get("vault_id")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonRpcFailure::invalid_params("vault_id is required"))?;
    VaultId::from_str(raw)
        .map_err(|_| JsonRpcFailure::invalid_params("vault_id must be a canonical Vault ID"))
}

pub(super) fn scoped_vault(
    state: &AppState,
    arguments: &Value,
    config: &McpConfig,
) -> Result<McpVault, JsonRpcFailure> {
    scoped_vault_by_id(state, parse_vault_id(arguments)?, config)
}

pub(super) fn scoped_vault_by_id(
    state: &AppState,
    vault_id: VaultId,
    config: &McpConfig,
) -> Result<McpVault, JsonRpcFailure> {
    let vault = readable_vault_by_id(state, vault_id, config)?;
    crate::vault_mutation::ensure_mutable(vault.vault_id, &vault.control)
        .map_err(mutation_error)?;
    Ok(vault)
}

/// A batch write item that can no longer run under the exclusion its call
/// acquired: the Vault was reconciled mid-batch onto a control block that
/// does not share it. Retryable, because the batch's own locks are released
/// when it returns and a fresh call resolves the live block.
pub(super) fn exclusion_lost_error(vault_id: VaultId) -> JsonRpcFailure {
    mutation_error(VaultOperationError::new(
        "vault_write_exclusion_lost",
        "Nothing was written: this Vault's definition changed while the batch was running, so \
         this item would have run outside the write lock the batch holds. Retry the remaining \
         items in a new call.",
        Some(vault_id),
        true,
    ))
}

pub(super) async fn acquire_mutation(
    vault: &McpVault,
) -> Result<tokio::sync::OwnedMutexGuard<()>, JsonRpcFailure> {
    vault
        .mutation(None)
        .acquire_mutation()
        .await
        .map_err(mutation_error)
}

fn vault_error(error: VaultReadError) -> JsonRpcFailure {
    JsonRpcFailure::not_found(serde_json::to_string(&error).unwrap_or(error.message))
}

/// The MCP half of ADR-19's mapping for a Vault mutation: one structured core
/// error becomes a tool error carrying that same `{code, message, vault_id,
/// retryable}` payload, except the two shapes this surface has always
/// reported at the protocol level instead — a target path this instance will
/// not write (noise-excluded, or the reserved layer marker) is an invalid
/// parameter, and an instance-side failure is an internal error whose detail
/// this surface (unlike HTTP) reports.
fn mutation_error(error: VaultOperationError) -> JsonRpcFailure {
    match error.code.as_str() {
        "noise_excluded_write" | "layer_marker_write" => {
            let domain_error =
                serde_json::to_value(&error).unwrap_or_else(|_| json!({ "code": error.code }));
            JsonRpcFailure::invalid_params(error.message).with_domain_error(domain_error)
        }
        "internal_error" => JsonRpcFailure::internal(error.message),
        _ => JsonRpcFailure::not_found(
            serde_json::to_string(&error).unwrap_or_else(|_| error.message.clone()),
        ),
    }
}

/// The success half of that mapping: the core's typed outcome, already
/// carrying its resolved layer, shaped into this tool's result value.
fn note_write_result(vault_id: VaultId, outcome: NoteWriteOutcome) -> Value {
    tool_success(crate::mcp::results::result_to_value(
        &crate::mcp::results::NoteWriteResult {
            vault_id: vault_id.to_string(),
            ok: true,
            slug: outcome.slug,
            relative_path: outcome.relative_path,
            content_hash: outcome.content_hash,
            layer: outcome.layer,
            quality_warnings: outcome.quality_warnings,
            rewritten_notes: outcome.rewritten_notes,
            moved_assets: outcome.moved_assets,
            trashed_path: outcome.trashed_path,
        },
    ))
}

/// Every note/attachment mutation tool, and the one list that says so. The
/// top-level dispatcher (`mod.rs`), the `batch` allow-list (`batch.rs`), and
/// [`dispatch_write_tool`] below all read this rather than repeating the names,
/// so a new write tool is wired by adding it here and to the `match` — and
/// `write_ops_match_the_advertised_catalogue` fails if it is added to the
/// catalogue and forgotten here.
///
/// Vault-management tools (`create_vault` through `publish_recovery_branch`) are deliberately
/// absent: they mutate the registry, not a Vault's content, and are dispatched
/// and gated separately.
pub(super) const WRITE_OPS: &[&str] = &[
    "create_note",
    "update_note",
    "append_to_note",
    "edit_note",
    "replace_section",
    "update_frontmatter",
    "rename_note",
    "move_note",
    "move_rename_note",
    "archive_note",
    "delete_note",
    "import_attachment",
    "create_upload_link",
    "move_attachment",
    "rename_attachment",
    "delete_attachment",
    "rename_tag",
    "delete_tag",
];

/// What a write inside `batch` passes as `expected_content_hash` to mean "the
/// hash an earlier item in this same call read for this note" (#599). `batch`
/// swaps it for that hash before the item reaches [`dispatch_write_tool`]. It
/// can never be a real hash, which always starts with its algorithm's name.
pub(super) const FROM_BATCH_HASH: &str = "from_batch";

/// The code a write carries when it reaches dispatch still holding
/// [`FROM_BATCH_HASH`].
const BATCH_HASH_UNAVAILABLE_CODE: &str = "batch_hash_unavailable";

/// Refuses a write whose `expected_content_hash` is still the
/// [`FROM_BATCH_HASH`] marker: a batch item with no earlier read or write of
/// that note in its call, or a standalone call, where there is no batch to
/// take a hash from. A code of its own, not `write_conflict`, because the
/// note did not change and retrying with the hash a conflict reports would
/// teach the caller to write without having read.
fn refuse_unresolved_batch_hash(vault: &McpVault, arguments: &Value) -> Result<(), JsonRpcFailure> {
    if !asks_for_batch_hash(arguments) {
        return Ok(());
    }
    Err(mutation_error(VaultOperationError::new(
        BATCH_HASH_UNAVAILABLE_CODE,
        "Nothing was written: expected_content_hash \"from_batch\" stands for the hash an earlier \
         item in the same batch call returned for this note, and there is none. Read the note \
         earlier in the same batch with get_note, get_note_outline, get_note_section or \
         get_frontmatter, using the same vault_id and slug as this write, or pass the note's \
         real content_hash. Only the tools that change, move or delete an existing note take \
         \"from_batch\"; create_upload_link needs the real hash.",
        Some(vault.vault_id),
        false,
    )))
}

/// Whether a write's arguments carry [`FROM_BATCH_HASH`] as their
/// `expected_content_hash`.
pub(super) fn asks_for_batch_hash(arguments: &Value) -> bool {
    arguments
        .get("expected_content_hash")
        .and_then(Value::as_str)
        == Some(FROM_BATCH_HASH)
}

/// Dispatches one write op to its underlying tool function. Shared by the
/// top-level MCP dispatcher (`mod.rs`, one call per request) and the `batch`
/// tool (`batch.rs`, one call per item): both resolve the target Vault and
/// its mutation lock themselves before calling this, since they hold that
/// lock on different schedules — a standalone call for just this one op, a
/// batch item for as long as its whole call keeps touching the same Vault.
pub(super) async fn dispatch_write_tool(
    state: AppState,
    vault: &McpVault,
    op: &str,
    arguments: Value,
    config: &McpConfig,
) -> Result<Value, JsonRpcFailure> {
    refuse_unresolved_batch_hash(vault, &arguments)?;
    match op {
        "create_note" => create_note_tool(state, vault, arguments).await,
        "update_note" => update_note_tool(state, vault, arguments).await,
        "append_to_note" => append_to_note_tool(state, vault, arguments).await,
        "edit_note" => edit_note_tool(state, vault, arguments).await,
        "replace_section" => replace_section_tool(state, vault, arguments).await,
        "update_frontmatter" => update_frontmatter_tool(state, vault, arguments).await,
        "rename_note" => rename_note_tool(state, vault, arguments).await,
        "move_note" => move_note_tool(state, vault, arguments).await,
        "move_rename_note" => move_rename_note_tool(state, vault, arguments).await,
        "archive_note" => archive_note_tool(state, vault, arguments).await,
        "delete_note" => delete_note_tool(state, vault, arguments).await,
        "import_attachment" => import_attachment_tool(state, vault, arguments, config).await,
        "create_upload_link" => create_upload_link_tool(state, vault, arguments, config).await,
        "move_attachment" => move_attachment_tool(state, vault, arguments).await,
        "rename_attachment" => rename_attachment_tool(state, vault, arguments).await,
        "delete_attachment" => delete_attachment_tool(state, vault, arguments).await,
        "rename_tag" => rename_tag_tool(state, vault, arguments).await,
        "delete_tag" => delete_tag_tool(state, vault, arguments).await,
        // Unreachable while [`WRITE_OPS`] and the arms above agree, which
        // `write_ops_match_the_advertised_catalogue` enforces. An error rather
        // than a panic anyway: a name that drifts out of step must not be able
        // to take the process down from a request.
        _ => Err(JsonRpcFailure::invalid_params(format!(
            "MCP tool is catalogued as a write tool but has no dispatch: {op}"
        ))),
    }
}

pub(super) async fn create_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: CreateNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid create_note arguments: {error}"))
    })?;
    let relative_path = non_empty_argument("relative_path", args.relative_path)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .create_note(
            &relative_path,
            &args.content,
            args.overwrite.unwrap_or(false),
        )
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn update_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: UpdateNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid update_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .update_note(&slug, &args.content, &args.expected_content_hash, None)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn update_frontmatter_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: UpdateFrontmatterArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid update_frontmatter arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .update_frontmatter(&slug, args.frontmatter, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn append_to_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: AppendNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid append_to_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    // Checked for emptiness but passed on untrimmed: the write layer reports
    // any line break it adds to the caller's text, so stripping the caller's
    // own trailing newline here would make that report false (#316).
    if args.content.trim().is_empty() {
        return Err(JsonRpcFailure::invalid_params("content cannot be empty"));
    }
    let outcome = vault
        .mutation(args.commit_summary)
        .append_to_note(&slug, &args.content, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn edit_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: EditNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid edit_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .edit_note(
            &slug,
            &args.old_string,
            &args.new_string,
            &args.expected_content_hash,
            args.replace_all.unwrap_or(false),
        )
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn replace_section_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ReplaceSectionArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid replace_section arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let heading = non_empty_argument("heading", args.heading)?;
    let mode = match args.mode.as_str() {
        "replace" => SectionMode::Replace,
        "before" => SectionMode::Before,
        "after" => SectionMode::After,
        other => {
            return Err(JsonRpcFailure::invalid_params(format!(
                "mode must be one of replace, before, after (got '{other}')"
            )));
        }
    };
    let outcome = vault
        .mutation(args.commit_summary)
        .replace_section(
            &slug,
            &heading,
            mode,
            &args.content,
            &args.expected_content_hash,
        )
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn rename_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: RenameNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid rename_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let new_title = non_empty_argument("new_title", args.new_title)?;
    // Adapter-owned because the two transports word it differently: this
    // surface reports an invalid parameter, HTTP an `invalid_write_input`
    // `400` (`handlers/vault_write.rs`'s rename route carries the same rule).
    if new_title.contains('/') || new_title.contains('\\') {
        return Err(JsonRpcFailure::invalid_params(
            "new_title cannot contain path separators",
        ));
    }
    let outcome = vault
        .mutation(args.commit_summary)
        .rename_note(&slug, &new_title, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn move_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: MoveNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid move_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .move_note(&slug, &args.target_folder, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn move_rename_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: MoveRenameNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid move_rename_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let target_relative_path =
        non_empty_argument("target_relative_path", args.target_relative_path)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .move_rename_note(&slug, &target_relative_path, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn archive_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ArchiveNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid archive_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .archive_note(&slug, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

pub(super) async fn delete_note_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: DeleteNoteArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid delete_note arguments: {error}"))
    })?;
    let slug = non_empty_argument("slug", args.slug)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .delete_note(&slug, &args.expected_content_hash)
        .await
        .map_err(mutation_error)?;
    Ok(note_write_result(vault.vault_id, outcome))
}

/// The base64 fallback for callers that cannot make an out-of-band HTTP
/// request. Decoding the payload is this transport's own business — the HTTP
/// upload route streams multipart bytes instead — so the cap on the encoded
/// length is checked here, before the decode, and the core then applies the
/// authoritative check to the decoded bytes.
pub(super) async fn import_attachment_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
    config: &McpConfig,
) -> Result<Value, JsonRpcFailure> {
    use base64::Engine as _;

    let args: ImportAttachmentArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid import_attachment arguments: {error}"))
    })?;
    let target_relative_path =
        non_empty_argument("target_relative_path", args.target_relative_path)?;

    // Whitespace-tolerant so line-wrapped base64 still decodes.
    let content: String = args
        .content
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();

    // Guard the encoded payload before decoding: base64 inflates bytes by ~4/3,
    // so anything longer than that for the cap cannot decode to an allowed size.
    // Rejecting up front avoids decoding a deliberately oversized payload; the
    // authoritative check on the decoded length runs in import_attachment_bytes.
    let max_base64_bytes = config.base64_limit();
    let max_encoded = max_base64_bytes
        .saturating_mul(4)
        .div_ceil(3)
        .saturating_add(4);
    if content.len() as u64 > max_encoded {
        return Err(JsonRpcFailure::invalid_params(format!(
            "attachment exceeds max size: base64 content is larger than the {max_base64_bytes}-byte base64 limit allows"
        )));
    }

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content.as_bytes())
        .map_err(|error| {
            JsonRpcFailure::invalid_params(format!("content is not valid base64: {error}"))
        })?;

    let outcome = vault
        .mutation(args.commit_summary)
        .import_attachment(
            &target_relative_path,
            bytes,
            max_base64_bytes,
            args.overwrite.unwrap_or(false),
        )
        .await
        .map_err(mutation_error)?;
    Ok(attachment_success(vault.vault_id, outcome))
}

/// Mint an upload transfer link (ADR-27, ADR-32) for one target: the route an
/// agent takes when it can make an HTTP request but holds neither the MCP
/// token nor the server's address. A `.md` target is a note upload, which
/// replaces an existing note only under its expected content hash; anything
/// else is an attachment upload. Refuses at once whatever the upload itself
/// would refuse before the bytes arrive, so an agent never sends a file to a
/// link that was doomed; the upload checks again when it lands.
pub(super) async fn create_upload_link_tool(
    state: AppState,
    vault: &McpVault,
    arguments: Value,
    config: &McpConfig,
) -> Result<Value, JsonRpcFailure> {
    let args: CreateUploadLinkArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid create_upload_link arguments: {error}"))
    })?;
    let target_relative_path =
        non_empty_argument("target_relative_path", args.target_relative_path)?;
    let overwrite = args.overwrite.unwrap_or(false);
    let expected_content_hash = match args.expected_content_hash {
        Some(hash) if hash.trim().is_empty() => {
            return Err(JsonRpcFailure::invalid_params(
                "expected_content_hash cannot be empty.",
            ));
        }
        hash => hash.map(|hash| hash.trim().to_string()),
    };
    let upload_kind = if is_note_upload_target(&target_relative_path) {
        match (overwrite, &expected_content_hash) {
            (true, None) => {
                return Err(JsonRpcFailure::invalid_params(
                    "Replacing a note through an upload link requires expected_content_hash, the note's current hash from get_frontmatter or get_note.",
                ));
            }
            (false, Some(_)) => {
                return Err(JsonRpcFailure::invalid_params(
                    "expected_content_hash applies only to a link that replaces a note; set overwrite to true, or leave the hash out to create a new note.",
                ));
            }
            _ => {}
        }
        vault
            .mutation(None)
            .check_note_upload(&target_relative_path, expected_content_hash.as_deref())
            .await
            .map_err(mutation_error)?;
        UploadKind::Note
    } else {
        if expected_content_hash.is_some() {
            return Err(JsonRpcFailure::invalid_params(
                "expected_content_hash applies only to a note upload, a target ending in .md.",
            ));
        }
        vault
            .mutation(None)
            .check_attachment_import(&target_relative_path, overwrite)
            .await
            .map_err(mutation_error)?;
        UploadKind::Attachment
    };

    let (key, base) = super::transfer_link_signer(&state, config)?;
    // Held by the server, not the link, and applied to the write when the
    // upload lands (#598).
    let request = UploadRequest {
        client_name: vault.origin.client_name(),
        commit_summary: args.commit_summary.as_deref(),
    };
    let link = match &expected_content_hash {
        Some(hash) => state.transfer_links.mint_note_replace(
            &key,
            base,
            vault.vault_id,
            &target_relative_path,
            hash,
            request,
        ),
        None => state.transfer_links.mint_upload(
            &key,
            base,
            vault.vault_id,
            &target_relative_path,
            overwrite,
            request,
        ),
    };
    let usage = match upload_kind {
        UploadKind::Note => NOTE_UPLOAD_USAGE,
        UploadKind::Attachment => ATTACHMENT_UPLOAD_USAGE,
    };
    Ok(tool_success(crate::mcp::results::result_to_value(
        &crate::mcp::results::UploadLinkResult {
            vault_id: vault.vault_id.to_string(),
            target_relative_path,
            upload_kind,
            overwrite,
            expected_content_hash,
            upload_url: link.url,
            method: "POST",
            expires_at: link.expires_at,
            max_bytes: config.max_attachment_bytes,
            usage,
        },
    )))
}

const ATTACHMENT_UPLOAD_USAGE: &str = "POST multipart/form-data to upload_url with the file in a field named `file`, e.g. curl -F file=@/path/to/file '<upload_url>'. No token or other header is needed. A `target_relative_path` field is optional and must match this link's target. The link works once and expires five minutes after it was minted; ask for a new one if it is refused.";

const NOTE_UPLOAD_USAGE: &str = "POST multipart/form-data to upload_url with the Markdown file in a field named `file`, e.g. curl -F file=@/path/to/note.md '<upload_url>'. No token or other header is needed. The file becomes a note exactly as create_note would write it: it must be UTF-8 with no NUL bytes, CRLF/CR line endings become LF and a final newline is added, and the answer is the note-write result (slug, relative_path, content_hash, layer, quality_warnings). A replacing link writes only while the note still has expected_content_hash, and otherwise fails with write_conflict. A `target_relative_path` field is optional and must match this link's target. The link works once and expires five minutes after it was minted; ask for a new one if it is refused.";

pub(super) async fn move_attachment_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: MoveAttachmentArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid move_attachment arguments: {error}"))
    })?;
    let source_relative_path =
        non_empty_argument("source_relative_path", args.source_relative_path)?;
    let target_relative_path =
        non_empty_argument("target_relative_path", args.target_relative_path)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .move_attachment(&source_relative_path, &target_relative_path)
        .await
        .map_err(mutation_error)?;
    Ok(attachment_success(vault.vault_id, outcome))
}

pub(super) async fn rename_attachment_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: RenameAttachmentArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid rename_attachment arguments: {error}"))
    })?;
    let source_relative_path =
        non_empty_argument("source_relative_path", args.source_relative_path)?;
    let new_filename = non_empty_argument("new_filename", args.new_filename)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .rename_attachment(&source_relative_path, &new_filename)
        .await
        .map_err(mutation_error)?;
    Ok(attachment_success(vault.vault_id, outcome))
}

pub(super) async fn delete_attachment_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: DeleteAttachmentArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid delete_attachment arguments: {error}"))
    })?;
    let source_relative_path =
        non_empty_argument("source_relative_path", args.source_relative_path)?;
    let outcome = vault
        .mutation(args.commit_summary)
        .delete_attachment(&source_relative_path)
        .await
        .map_err(mutation_error)?;
    Ok(attachment_success(vault.vault_id, outcome))
}

pub(super) async fn rename_tag_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: RenameTagArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid rename_tag arguments: {error}"))
    })?;
    let outcome = vault
        .mutation(args.commit_summary)
        .rename_tag(
            &args.old_tag,
            &args.new_tag,
            args.expected_plan_hash.as_deref(),
        )
        .await
        .map_err(mutation_error)?;
    Ok(rename_tag_result(vault.vault_id, outcome))
}

fn rename_tag_result(vault_id: VaultId, outcome: crate::vault::TagRename) -> Value {
    tool_success(crate::mcp::results::result_to_value(
        &crate::mcp::results::RenameTagResult {
            vault_id: vault_id.to_string(),
            ok: true,
            applied: outcome.applied,
            old_tag: outcome.old_tag,
            new_tag: outcome.new_tag,
            notes_affected: outcome.notes.len(),
            frontmatter_notes: outcome.frontmatter_notes,
            body_notes: outcome.body_notes,
            already_tagged_notes: outcome.already_tagged_notes,
            plan_hash: outcome.plan_hash,
            notes: outcome
                .notes
                .into_iter()
                .map(|note| crate::mcp::results::RenameTagNote {
                    slug: note.slug,
                    relative_path: note.relative_path,
                    frontmatter: note.frontmatter,
                    body: note.body,
                    content_hash: note.content_hash,
                })
                .collect(),
        },
    ))
}

pub(super) async fn delete_tag_tool(
    _state: AppState,
    vault: &McpVault,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: DeleteTagArgs = serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid delete_tag arguments: {error}"))
    })?;
    let outcome = vault
        .mutation(args.commit_summary)
        .delete_tag(&args.tag, args.expected_plan_hash.as_deref())
        .await
        .map_err(mutation_error)?;
    Ok(delete_tag_result(vault.vault_id, outcome))
}

fn delete_tag_result(vault_id: VaultId, outcome: crate::vault::TagDelete) -> Value {
    tool_success(crate::mcp::results::result_to_value(
        &crate::mcp::results::DeleteTagResult {
            vault_id: vault_id.to_string(),
            ok: true,
            applied: outcome.applied,
            tag: outcome.tag,
            notes_affected: outcome.notes.len(),
            plan_hash: outcome.plan_hash,
            notes: outcome
                .notes
                .into_iter()
                .map(|note| crate::mcp::results::DeleteTagNote {
                    slug: note.slug,
                    relative_path: note.relative_path,
                    content_hash: note.content_hash,
                })
                .collect(),
        },
    ))
}

fn attachment_success(vault_id: VaultId, outcome: AttachmentOutcome) -> Value {
    tool_success(crate::mcp::results::result_to_value(
        &crate::mcp::results::AttachmentWriteResult {
            vault_id: vault_id.to_string(),
            ok: true,
            attachment: outcome.attachment,
            rewritten_notes: outcome.rewritten_notes,
            trashed_path: outcome.trashed_path,
            cleanup_warning: outcome.cleanup_warning,
        },
    ))
}

pub(super) fn write_tools_list() -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "create_note",
            "description": "Create a Markdown note at a vault-relative path. Parent folders are created automatically. Fails if the note exists unless overwrite is true. The whole note is normalised on write: CRLF and CR line endings become LF and a missing final newline is added, quality_warnings names whichever of the two was applied, and the returned content_hash is the hash of the file as written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "relative_path": {"type": "string", "minLength": 1},
                    "content": {"type": "string"},
                    "overwrite": {"type": "boolean", "default": false},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["relative_path", "content"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "update_note",
            "description": "Replace the full Markdown content of an existing note. The whole note is normalised on write: CRLF and CR line endings become LF and a missing final newline is added, quality_warnings names whichever of the two was applied, and the returned content_hash is the hash of the file as written. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "content": {"type": "string"},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "content", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "append_to_note",
            "description": "Append Markdown content to an existing note. The existing text is left as it was. The appended text takes the note's own line ending (CRLF or LF, whichever the note mostly uses), a line break is added before it when the note's last line has none and after it when the text has none, quality_warnings names each conversion or added line break, and the returned content_hash is the hash of the file as written. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "content": {"type": "string", "minLength": 1},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "content", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(false, false)
        }),
        json!({
            "name": "edit_note",
            "description": "Make a surgical string replacement in an existing note. old_string must match exactly and be unique unless replace_all is true; otherwise the edit is rejected without writing. Prefer this over update_note for small changes. Every byte outside the replaced text is left as it was. Line breaks in new_string take the note's own line ending (CRLF or LF, whichever the note mostly uses), quality_warnings names any conversion, and the returned content_hash is the hash of the file as written. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "old_string": {"type": "string", "minLength": 1},
                    "new_string": {"type": "string"},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "replace_all": {"type": "boolean"},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "old_string", "new_string", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(false, false)
        }),
        json!({
            "name": "replace_section",
            "description": "Replace or insert around a whole Markdown section identified by its heading (e.g. '## Multi-engine support'). The section spans the heading line through the body up to the next same-or-higher heading. mode 'replace' overwrites the section (content should include the heading), 'before' inserts content above the heading, 'after' inserts content below the section. Headings inside fenced code blocks are ignored; the heading must match exactly and be unique. Every byte outside the section is left as it was. Line breaks in content take the note's own line ending (CRLF or LF, whichever the note mostly uses), a line break is added where content would otherwise run into an adjacent line, quality_warnings names each conversion or added line break, and the returned content_hash is the hash of the file as written. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "heading": {"type": "string", "minLength": 1},
                    "mode": {"type": "string", "enum": ["replace", "before", "after"]},
                    "content": {"type": "string"},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "heading", "mode", "content", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(false, false)
        }),
        json!({
            "name": "update_frontmatter",
            "description": "Shallow top-level YAML merge into an existing note's frontmatter. Only the keys you name change: every other byte of the block keeps the author's formatting - key order, one-line versus multi-line lists, indentation, quoting, comments - and the body is untouched. An explicit null value deletes a key; nested mappings replace wholesale (shallow semantics). A replaced list keeps the shape it had; a brand-new key is appended at the end of the block, with a list on one line. The whole call is refused, writing nothing, when a key you named cannot be edited unambiguously - a key written twice in the same block being the case that occurs in practice. A note with no frontmatter block gets one created. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "frontmatter": {"type": "object", "additionalProperties": true, "description": "Top-level frontmatter keys to set or replace. A null value deletes the key."},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "frontmatter", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "rename_note",
            "description": "Rename a note within its current folder, rewrite wikilink backlinks, carry along the assets that live inside the note's own folder, or a subfolder of it, and rewrite other notes' references to them. An asset kept elsewhere, such as a shared attachments folder, stays where it is and only this note's own link to it is repointed. A note sitting at the vault root has the whole Vault as its own folder, so an asset it references travels with it only when no other note embeds or links to that asset; one another note uses stays where it is. A link in the note's own body pointing at itself is retargeted by the same rules as anyone else's link to it, so the note's own text can change; rewritten_notes counts only the other notes, and the returned content_hash is the one to use for the next write. An Obsidian canvas (.canvas) card that shows this note or a carried asset is repointed too; a canvas that cannot be read as JSON is left untouched and named in quality_warnings. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed. If a note that is not valid UTF-8 text links to this note, or to an asset that moves with it, that link cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "new_title": {"type": "string", "minLength": 1},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "new_title", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "move_note",
            "description": "Move a note to a target vault-relative folder, rewrite wikilink backlinks, carry along the assets that live inside the note's own folder, or a subfolder of it, and rewrite other notes' references to them. An asset kept elsewhere, such as a shared attachments folder, stays where it is and only this note's own link to it is repointed. A note sitting at the vault root has the whole Vault as its own folder, so an asset it references travels with it only when no other note embeds or links to that asset; one another note uses stays where it is. A link in the note's own body pointing at itself is retargeted by the same rules as anyone else's link to it, so the note's own text can change; rewritten_notes counts only the other notes, and the returned content_hash is the one to use for the next write. An Obsidian canvas (.canvas) card that shows this note or a carried asset is repointed too; a canvas that cannot be read as JSON is left untouched and named in quality_warnings. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed. If a note that is not valid UTF-8 text links to this note, or to an asset that moves with it, that link cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "target_folder": {"type": "string"},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "target_folder", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "move_rename_note",
            "description": "Move and rename a note to a target vault-relative Markdown path in one operation, rewrite wikilink backlinks, carry along the assets that live inside the note's own folder, or a subfolder of it, and rewrite other notes' references to them. An asset kept elsewhere, such as a shared attachments folder, stays where it is and only this note's own link to it is repointed. A note sitting at the vault root has the whole Vault as its own folder, so an asset it references travels with it only when no other note embeds or links to that asset; one another note uses stays where it is. A link in the note's own body pointing at itself is retargeted by the same rules as anyone else's link to it, so the note's own text can change; rewritten_notes counts only the other notes, and the returned content_hash is the one to use for the next write. An Obsidian canvas (.canvas) card that shows this note or a carried asset is repointed too; a canvas that cannot be read as JSON is left untouched and named in quality_warnings. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed. If a note that is not valid UTF-8 text links to this note, or to an asset that moves with it, that link cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "target_relative_path": {"type": "string", "minLength": 1},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "target_relative_path", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "archive_note",
            "description": "Archive a note by moving it to Hatchdoor's configured archive folder, rewrite wikilink backlinks, carry along the assets that live inside the note's own folder, or a subfolder of it, and rewrite other notes' references to them. An asset kept elsewhere, such as a shared attachments folder, stays where it is and only this note's own link to it is repointed. A note sitting at the vault root has the whole Vault as its own folder, so an asset it references travels with it only when no other note embeds or links to that asset; one another note uses stays where it is. A link in the note's own body pointing at itself is retargeted by the same rules as anyone else's link to it, so the note's own text can change; rewritten_notes counts only the other notes, and the returned content_hash is the one to use for the next write. An Obsidian canvas (.canvas) card that shows this note or a carried asset is repointed too; a canvas that cannot be read as JSON is left untouched and named in quality_warnings. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed. If a note that is not valid UTF-8 text links to this note, or to an asset that moves with it, that link cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "delete_note",
            "description": "Trash a note by moving it to .hatchdoor-trash, trash the assets that live inside the note's own folder, or a subfolder of it, and rewrite other notes' references to those assets. Links to the deleted note itself (wikilinks, Markdown links and embeds) stay in the other notes exactly as written and show up as broken links in find_link_problems; edit those notes yourself if the links should go. rewritten_notes counts only notes whose asset references changed. A trashed asset keeps its folder under .hatchdoor-trash, with a number added when that name is taken there. An asset kept elsewhere, such as a shared attachments folder, stays where it is. The trashed note's own links to its assets are repointed where they need it. A note sitting at the vault root has the whole Vault as its own folder, so an asset it references is trashed with it only when no other note embeds or links to that asset; one another note uses stays where it is. The trashed copy keeps the link it holds to itself as written, since the note it names is gone either way. Requires expected_content_hash from get_note, or from get_frontmatter when the body is not needed. If a note that is not valid UTF-8 text references an asset that goes to the trash with it, that reference cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {"type": "string", "minLength": 1},
                    "expected_content_hash": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["slug", "expected_content_hash"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "import_attachment",
            "description": "Upload an attachment into one Vault by sending its bytes base64-encoded. This is the fallback for clients that cannot make an out-of-band HTTP request; it is size-limited (call get_attachment_import_config for this Vault to see the limit in bytes and the allowed extensions). Prefer create_upload_link whenever the client can make an HTTP request: the file then never passes through this conversation. Returns compact metadata for the imported file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content": {"type": "string", "minLength": 1, "description": "Base64-encoded file bytes."},
                    "target_relative_path": {"type": "string", "minLength": 1, "description": "Vault-relative destination path, e.g. Assets/diagram.png."},
                    "overwrite": {"type": "boolean", "default": false},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["content", "target_relative_path"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "create_upload_link",
            "description": "Get a short-lived upload link for one file, the recommended way to upload an attachment, or to import an existing Markdown file as a note, from any client that can make an HTTP request (shell, curl). The link carries its own credential and the server's address (the configured public address if set, else the address the client reached this MCP endpoint on, as reported by a reverse proxy's forwarded headers), so no token or endpoint knowledge is needed: POST the file to it as multipart/form-data in a field named `file`. It is good for one upload to exactly target_relative_path, works once, and expires five minutes after it is minted, or sooner if the server restarts or MCP write mode is turned off. A target ending in .md is a note upload: the file is written the way create_note writes a note, so its content never has to pass through this conversation. Replacing an existing note needs overwrite true and expected_content_hash, the note's current hash from get_frontmatter; the upload then writes only if the note still has that hash. Refused at once when the target is invalid, has an extension uploads do not allow, already exists and overwrite is false, or is a note whose hash no longer matches. The size limit is max_bytes in the answer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target_relative_path": {"type": "string", "minLength": 1, "description": "Vault-relative destination path, e.g. Assets/diagram.png, or Imports/Report.md for a note."},
                    "overwrite": {"type": "boolean", "default": false, "description": "Allow the upload to replace an existing file at the target. For a note this also needs expected_content_hash."},
                    "expected_content_hash": {"type": "string", "minLength": 1, "description": "Only for replacing a note (a .md target with overwrite true): the note's current content_hash from get_frontmatter or get_note."},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body, applied to the write when the upload arrives."}
                },
                "required": ["target_relative_path"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "move_attachment",
            "description": "Move an existing attachment to a new vault-relative path and rewrite all note references to it, and every Obsidian canvas (.canvas) card that shows it; a canvas that cannot be read as JSON is left untouched and named in cleanup_warning. Any file the Vault already holds qualifies, whatever its extension and even with none: the upload allowlist gates import_attachment only. A Markdown note is refused - use the note tools - as is a .hatchdoor-layer marker or anything under .git or a folder this Vault excludes as noise. If a note that is not valid UTF-8 text references this attachment, that reference cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_relative_path": {"type": "string", "minLength": 1},
                    "target_relative_path": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["source_relative_path", "target_relative_path"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "rename_attachment",
            "description": "Rename an existing attachment in its current folder and rewrite all note references to it, and every Obsidian canvas (.canvas) card that shows it; a canvas that cannot be read as JSON is left untouched and named in cleanup_warning. Any file the Vault already holds qualifies, whatever its extension and even with none: the upload allowlist gates import_attachment only. A Markdown note is refused - use the note tools - as is a .hatchdoor-layer marker or anything under .git or a folder this Vault excludes as noise. If a note that is not valid UTF-8 text references this attachment, that reference cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_relative_path": {"type": "string", "minLength": 1},
                    "new_filename": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["source_relative_path", "new_filename"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "delete_attachment",
            "description": "Trash an existing attachment under .hatchdoor-trash and rewrite all note references to the trashed path. Any file the Vault already holds qualifies, whatever its extension and even with none: the upload allowlist gates import_attachment only. A Markdown note is refused - use the note tools - as is a .hatchdoor-layer marker or anything under .git or a folder this Vault excludes as noise. If a note that is not valid UTF-8 text references this attachment, that reference cannot be rewritten in place: the call is refused with link_rewrite_unsupported, naming each such note, and nothing is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_relative_path": {"type": "string", "minLength": 1},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["source_relative_path"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "rename_tag",
            "description": "Rename a tag across one whole Vault, in frontmatter tags lists and in inline #namespaced/tags in note bodies. Always two calls. Without expected_plan_hash nothing is written: the answer is the plan, listing every note that would change, and its plan_hash. Call again with that plan_hash as expected_plan_hash to apply it; if the Vault changed in between, the call is refused with tag_rename_plan_stale and nothing is written. Renaming a tag also renames every tag nested under it (domain renames domain/homelab too), even when no note carries the parent itself. Matching ignores case; new_tag must be lowercase letters, digits, '-', '_' and '/'. Renaming into a tag a note already carries leaves it there once, and already_tagged_notes counts the notes that carried new_tag before, which is what makes the rename a merge. Only the renamed characters change: list shape, key order, quoting and every other byte stay as they were, and hashtags inside code blocks or inline code are not tags and are left alone. If any note carries the tag in a form that cannot be edited that way, the plan is refused with tag_shape_unsupported, naming each note, and nothing is written. A tag no note carries plans zero notes and no plan_hash. If a write fails partway, every note already rewritten is restored. Not allowed inside batch.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "old_tag": {"type": "string", "minLength": 1, "description": "The tag to rename, with or without a leading #. Matched case-insensitively, with everything nested under it."},
                    "new_tag": {"type": "string", "minLength": 1, "description": "The new name, with or without a leading #: lowercase letters, digits, '-', '_' and '/'."},
                    "expected_plan_hash": {"type": "string", "minLength": 1, "description": "The plan_hash from a previous call with the same tags. Omit it to plan; supply it to apply that plan."},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["old_tag", "new_tag"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
        json!({
            "name": "delete_tag",
            "description": "Delete one tag across one whole Vault by removing it from frontmatter tags lists. After a successful delete, a tag search for it finds no notes. Always two calls. Without expected_plan_hash nothing is written: the answer is the plan, listing every note that would change, and its plan_hash. Call again with that plan_hash as expected_plan_hash to apply it; if the Vault changed in between, the call is refused with tag_delete_plan_stale and nothing is written. Only the exact tag is removed, never the tags nested under it, and note bodies are never edited. So the delete is refused, writing nothing, while any note carries a tag nested under it (tag_has_nested_tags, naming each nested tag and how many notes carry it; delete those first, deepest first) or carries the tag inline in its body (tag_used_inline, naming each note; remove it from the text first). Matching ignores case and a leading # is accepted. When a note loses its last tag, it keeps an empty tags: [] list. Only the removed item changes: list shape, key order and every other byte stay as they were. If any note carries the tag in a form that cannot be edited that way, the plan is refused with tag_shape_unsupported, naming each note. A tag no note carries plans zero notes and no plan_hash. If a write fails partway, every note already rewritten is restored. Not allowed inside batch.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tag": {"type": "string", "minLength": 1, "description": "The tag to delete, with or without a leading #. Matched case-insensitively and exactly: tags nested under it are not deleted."},
                    "expected_plan_hash": {"type": "string", "minLength": 1, "description": "The plan_hash from a previous call with the same tag. Omit it to plan; supply it to apply that plan."},
                    "commit_summary": {"type": "string", "description": "Optional one-line summary of this change for the git commit body."}
                },
                "required": ["tag"],
                "additionalProperties": false
            },
            "annotations": write_tool_annotations(true, false)
        }),
    ];
    for tool in &mut tools {
        let schema = tool
            .get_mut("inputSchema")
            .expect("MCP write tool has an input schema");
        let properties = schema
            .get_mut("properties")
            .and_then(Value::as_object_mut)
            .expect("MCP write tool schema has properties");
        properties.insert(
            "vault_id".to_string(),
            json!({
                "type": "string",
                "minLength": 1,
                "description": "Canonical target Vault ID. The literal all is invalid."
            }),
        );
        schema
            .get_mut("required")
            .and_then(Value::as_array_mut)
            .expect("MCP write tool schema has required arguments")
            .push(json!("vault_id"));
    }
    tools
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateNoteArgs {
    vault_id: VaultId,
    relative_path: String,
    content: String,
    #[serde(default)]
    overwrite: Option<bool>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateNoteArgs {
    vault_id: VaultId,
    slug: String,
    content: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppendNoteArgs {
    vault_id: VaultId,
    slug: String,
    content: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditNoteArgs {
    vault_id: VaultId,
    slug: String,
    old_string: String,
    new_string: String,
    expected_content_hash: String,
    #[serde(default)]
    replace_all: Option<bool>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceSectionArgs {
    vault_id: VaultId,
    slug: String,
    heading: String,
    mode: String,
    content: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateFrontmatterArgs {
    vault_id: VaultId,
    slug: String,
    frontmatter: serde_json::Map<String, serde_json::Value>,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetFrontmatterArgs {
    vault_id: VaultId,
    slug: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameNoteArgs {
    vault_id: VaultId,
    slug: String,
    new_title: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveNoteArgs {
    vault_id: VaultId,
    slug: String,
    target_folder: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveRenameNoteArgs {
    vault_id: VaultId,
    slug: String,
    target_relative_path: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveNoteArgs {
    vault_id: VaultId,
    slug: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteNoteArgs {
    vault_id: VaultId,
    slug: String,
    expected_content_hash: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportAttachmentArgs {
    vault_id: VaultId,
    content: String,
    target_relative_path: String,
    #[serde(default)]
    overwrite: Option<bool>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateUploadLinkArgs {
    vault_id: VaultId,
    target_relative_path: String,
    #[serde(default)]
    overwrite: Option<bool>,
    #[serde(default)]
    expected_content_hash: Option<String>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetAttachmentArgs {
    vault_id: VaultId,
    relative_path: String,
    #[serde(default)]
    encoding: Option<AttachmentEncoding>,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AttachmentEncoding {
    Url,
    Base64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveAttachmentArgs {
    vault_id: VaultId,
    source_relative_path: String,
    target_relative_path: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameAttachmentArgs {
    vault_id: VaultId,
    source_relative_path: String,
    new_filename: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteAttachmentArgs {
    vault_id: VaultId,
    source_relative_path: String,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteTagArgs {
    vault_id: VaultId,
    tag: String,
    #[serde(default)]
    expected_plan_hash: Option<String>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameTagArgs {
    vault_id: VaultId,
    old_tag: String,
    new_tag: String,
    #[serde(default)]
    expected_plan_hash: Option<String>,
    #[serde(default)]
    commit_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultSlugArgs {
    vault_id: VaultId,
    slug: String,
}

#[cfg(test)]
mod scoped_tests {
    use super::*;

    #[test]
    fn every_advertised_write_tool_requires_one_vault_id() {
        for tool in write_tools_list() {
            assert!(tool["inputSchema"]["properties"].get("vault_id").is_some());
            assert!(
                tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("vault_id"))
            );
        }
    }

    /// The MCP tools reference says every write tool accepts a
    /// `commit_summary`; `create_upload_link` once did not (#598).
    #[test]
    fn every_advertised_write_tool_takes_a_commit_summary() {
        for tool in write_tools_list() {
            assert_eq!(
                tool["inputSchema"]["properties"]["commit_summary"]["type"], "string",
                "{}",
                tool["name"]
            );
        }
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn recovery_required_write_errors_expose_bounded_guidance() {
        // The translation is the core's; this asserts what reaches an MCP
        // client through this surface's own mapping of it.
        let vault_id = crate::vault_registry::VaultId::generate().expect("generate Vault id");
        let failure = mutation_error(crate::vault_mutation::write_operation_error(
            vault_id,
            crate::vault::WriteError::recovery_required(
                "vault mutation rollback was incomplete: restore rewritten note [Backlink.md]"
                    .to_string(),
            ),
        ));

        assert!(failure.message.contains("write_recovery_required"));
        assert!(failure.message.contains("recovery required"));
        assert!(failure.message.contains("Backlink.md"));
        assert!(!failure.message.contains("/home/"));
    }
}

#[cfg(test)]
mod finalize_tests {
    use super::*;

    #[test]
    fn write_ops_match_the_advertised_catalogue() {
        // The drift guard for the single source of truth: `WRITE_OPS` gates
        // dispatch in `mod.rs` and membership in `batch.rs`, while
        // `write_tools_list()` is what clients are actually told exists. A tool
        // catalogued but missing here would be advertised and then refused; one
        // listed here but not catalogued would be a gate on nothing.
        let mut advertised: Vec<String> = write_tools_list()
            .iter()
            .map(|tool| tool["name"].as_str().expect("tool name").to_string())
            .collect();
        let mut declared: Vec<String> = WRITE_OPS.iter().map(|op| (*op).to_string()).collect();
        advertised.sort();
        declared.sort();
        assert_eq!(
            advertised, declared,
            "WRITE_OPS and write_tools_list() must name exactly the same tools"
        );
    }

    /// Every tool that rewrites other notes' links names the refusal it gives
    /// when one of those notes is not valid UTF-8 text (#360).
    #[test]
    fn link_rewriting_tools_name_the_unrewritable_note_refusal() {
        let rewriting = [
            "rename_note",
            "move_note",
            "move_rename_note",
            "archive_note",
            "delete_note",
            "move_attachment",
            "rename_attachment",
            "delete_attachment",
        ];
        for tool in write_tools_list() {
            let name = tool["name"].as_str().expect("tool name");
            let description = tool["description"].as_str().expect("description");
            assert_eq!(
                description.contains("link_rewrite_unsupported"),
                rewriting.contains(&name),
                "{name}"
            );
        }
    }

    /// The two whole-content tools normalise the note and say so in their own
    /// description, since the hash they return can differ from a hash of what
    /// the caller sent (#260). The partial writes leave the rest of the note
    /// as it was (ADR-22, #316) and must not claim a whole-note normalisation.
    #[test]
    fn content_writing_tools_describe_their_line_ending_handling() {
        let normalising = ["create_note", "update_note"];
        let partial = ["append_to_note", "edit_note", "replace_section"];
        for tool in write_tools_list() {
            let name = tool["name"].as_str().expect("tool name");
            let description = tool["description"].as_str().expect("description");
            let says_so = description.contains("normalised on write")
                && description.contains("quality_warnings")
                && description.contains("content_hash is the hash of the file as written");
            assert_eq!(
                says_so,
                normalising.contains(&name),
                "{name}: normalisation sentence present = {says_so}"
            );
            if partial.contains(&name) {
                assert!(
                    description.contains("is left as it was")
                        && description.contains("the note's own line ending")
                        && description.contains("content_hash is the hash of the file as written"),
                    "{name}: partial-write sentence missing"
                );
            }
        }
    }

    #[test]
    fn mutation_error_maps_every_core_code_this_surface_can_receive() {
        // ADR-19: the core reports one structured error and this adapter owns
        // the JSON-RPC shape. Two meanings live only here — an unwritable
        // target path is an invalid parameter, and an instance-side failure is
        // an internal error whose detail this surface (unlike HTTP) reports.
        let vault_id = VaultId::generate().expect("generate Vault id");
        let map = |code: &str| {
            mutation_error(VaultOperationError::new(
                code,
                "detail",
                Some(vault_id),
                false,
            ))
        };

        for code in ["noise_excluded_write", "layer_marker_write"] {
            let refused = map(code);
            assert_eq!(refused.code, -32602);
            assert!(!refused.tool_level);
            assert_eq!(refused.message, "detail");
            // #327: the structured error rides along, so a batch item can
            // report the stable string code instead of -32602.
            let domain = refused.domain_error.expect("structured domain error");
            assert_eq!(domain["code"], code);
            assert_eq!(domain["vault_id"], vault_id.to_string());
        }

        let internal = map("internal_error");
        assert_eq!(internal.code, JsonRpcFailure::INTERNAL_ERROR_CODE);
        assert!(!internal.tool_level);
        assert_eq!(internal.message, "detail");

        // Everything else keeps carrying the structured payload verbatim, so
        // a client reads the same `{code, message, vault_id, retryable}` the
        // HTTP surface returns.
        for code in [
            "write_conflict",
            "capability_unavailable",
            "invalid_write_input",
            "note_not_found",
            "write_recovery_required",
            "write_failed",
            "vault_not_found",
            "vault_disabled",
            "vault_read_unavailable",
        ] {
            let failure = map(code);
            assert!(failure.tool_level, "{code} must stay a tool error");
            let payload: Value =
                serde_json::from_str(&failure.message).expect("structured payload");
            assert_eq!(payload["code"], code);
            assert_eq!(payload["message"], "detail");
            assert_eq!(payload["vault_id"], vault_id.to_string());
            assert_eq!(payload["retryable"], false);
        }
    }

    #[test]
    fn note_write_result_carries_the_cores_outcome_verbatim() {
        let vault_id = VaultId::generate().expect("generate Vault id");
        let value = note_write_result(
            vault_id,
            NoteWriteOutcome {
                slug: Some("clip".to_string()),
                relative_path: Some("sources/Clip".to_string()),
                content_hash: Some("h".to_string()),
                quality_warnings: vec!["warn".to_string()],
                rewritten_notes: 2,
                moved_assets: 1,
                trashed_path: None,
                layer: Some("sources".to_string()),
            },
        );
        let content = &value["structuredContent"];
        assert_eq!(content["ok"], true);
        assert_eq!(content["vault_id"], vault_id.to_string());
        assert_eq!(content["slug"], "clip");
        assert_eq!(content["relative_path"], "sources/Clip");
        assert_eq!(content["content_hash"], "h");
        assert_eq!(content["layer"], "sources");
        assert_eq!(content["quality_warnings"][0], "warn");
        assert_eq!(content["rewritten_notes"], 2);
        assert_eq!(content["moved_assets"], 1);
    }
}
