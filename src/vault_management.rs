//! Vault collection management: the shared core behind every change to which
//! Vaults this instance serves, and every projection of that collection.
//!
//! Before #187 this orchestration lived in `handlers/vaults.rs`, and the seven
//! MCP management tools reached it by calling those handler functions with
//! hand-built axum extractors and decoding the HTTP response body. The
//! sequence every Vault definition change runs — commit to the registry,
//! reconcile the live runtime through its foreground mutation boundary, then
//! answer from one collection snapshot — is domain behaviour, not transport
//! shaping, so it belongs here alongside the authenticated and demo
//! projections of a Vault, the credential-replacement Git retry rule, the
//! manual sync/retry/refresh controls, and the collection wire types.
//!
//! Failures leave here as the transport-neutral [`VaultOperationError`] from
//! #184, exactly as the Vault read and mutation cores report theirs (ADR-19).
//! Each adapter maps that error onto its own wire shape: `handlers/vaults.rs`
//! onto a status code plus the same JSON body, `mcp/tools/read.rs` onto a
//! structured tool error. An instance-side failure is logged and sanitized
//! here rather than in an adapter, so both surfaces report the same message
//! and neither leaks a filesystem path.
//!
//! What stays with the adapters is what only their transport knows:
//! extractors and rejection wording, status codes, the demo-mode refusal
//! middleware in `src/server.rs`, and the collection-wide SSE event stream,
//! which is a transport concern with no MCP counterpart.

mod adding;
mod described_source;
mod placing;
mod public_demo;
mod removed_and_given;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};

pub(crate) use adding::settle_stopped_adds;
pub use described_source::DescribedSource;
use placing::{Placed, no_folder_named};
pub use public_demo::{DemoReport, demo_report};
pub(crate) use removed_and_given::settle_stopped_moves;
pub use removed_and_given::{RemovedVaultOwner, RemovedVaultSummary, RemovedVaults};

use crate::app_state::AppState;
use crate::git::GitPollingClock;
use crate::people::{
    Actor, Added, AddedGroup, Arrived, Caller, CameBack, CodeAlong, Credentials, Doer, Holder,
    KeyChange, KeyLevel, Level, NamedVault, Need, NewSignIn, Refused, VaultAccess, VaultChange,
    WhoHasAccess,
};
use crate::to_the_end::to_the_end;
use crate::vault::{LinkPathForm, LinkStyle};
use crate::vault_error::VaultOperationError;
use crate::vault_registry::{
    DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS, HttpsCredentials, MoveUnderWay, NewVaultDefinition,
    PendingEdit, PreparedEditError, VaultCommitIdentity, VaultDefinition, VaultDefinitionEdit,
    VaultDefinitionError, VaultGitMode, VaultId, VaultRegistryError, VaultRegistryRecovery,
    VaultRegistryRecoveryKind, VaultRegistrySnapshot, VaultRegistryState, VaultRegistryStore,
    VaultSource, canonical_or_normalized, normalize_structural_source, same_source_identity,
};
use crate::vault_runtime::{
    CollectionVaultSnapshot, LocalContentStatus, RecoveryBranchStatus, VaultActivationStatus,
    VaultCapabilities, VaultCollectionRevisionEvent, VaultCollectionRuntime,
    VaultCollectionSnapshot, VaultGitStatus, VaultIndexTurn, VaultRuntimeError, VaultSearchStatus,
    VaultWatcherStatus, git_status_outlives_edit,
};
use crate::vault_runtime_state::format_timestamp;
use crate::vault_work::{ScheduleResult, VaultWorkKind};

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultSummary {
    pub vault_id: VaultId,
    pub name: String,
    pub enabled: bool,
    /// Absent on a demo with nobody picked (#109): the source names an absolute
    /// path on the operator's disk, or the remote a Vault tracks, and a demo
    /// visitor is not an operator. Absent also for somebody who does not
    /// manage the Vault. For an owner who is not an admin it leaves out the
    /// folder on the server (ADR-60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DescribedSource>,
    /// Whether the notes are in a clone Hatchdoor made itself in a home folder,
    /// which the source calls `existing_git`. Another Git address then sets
    /// that clone aside and downloads again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub downloaded: bool,
    pub exclude_patterns: Vec<String>,
    pub credential_configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_identity: Option<VaultCommitIdentity>,
    pub activation: VaultActivationStatus,
    pub local_content: LocalContentStatus,
    pub search: VaultSearchStatus,
    /// Where this Vault's indexing stands in the instance-wide indexing
    /// queue: `running`, or `waiting` while it is queued behind another
    /// Vault's or paused part-way to let another Vault index. Independent of
    /// `search`, which says what the Vault can answer meanwhile. Absent when
    /// no indexing is queued or running for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_turn: Option<VaultIndexTurn>,
    pub git: VaultGitStatus,
    /// When this Vault's last interval-arming Git turn finished, RFC 3339
    /// UTC — whether it succeeded or failed. A failed check is still a check,
    /// and `git`/`git_error` already say which it was; naming this "synced"
    /// would report a successful sync for a Vault that has only ever failed
    /// to authenticate. Absent for a Vault with no remote to poll, one that
    /// has not completed a turn yet, or a read that withholds operator
    /// detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<String>,
    /// When this Vault's next scheduled Git turn is due, RFC 3339 UTC.
    /// Present for every Vault with a remote to poll — one that has never
    /// completed a turn is due immediately, not unscheduled — and absent only
    /// for a Vault with no remote, or a read that withholds operator detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt_at: Option<String>,
    pub watcher: VaultWatcherStatus,
    pub capabilities: VaultCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_error: Option<VaultRuntimeError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_error: Option<VaultRuntimeError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_error: Option<VaultRuntimeError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watcher_error: Option<VaultRuntimeError>,
    /// The outcome of the latest request to publish this Vault's side of a
    /// sync conflict to its recovery branch (ADR-30). Absent until one is
    /// made, once the conflict clears, and on a read that withholds operator
    /// detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_branch: Option<RecoveryBranchStatus>,
    /// The form this Vault writes new note links and embeds in (ADR-33), read
    /// from the Vault on every listing. Absent when the Vault cannot be read,
    /// on a demo with nobody picked, and on a mutation response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_style: Option<LinkStyle>,
    /// The path form a Markdown link takes in this Vault. Present whenever
    /// `link_style` is, whichever style that is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_path_form: Option<LinkPathForm>,
    /// Who reads, changes and manages this Vault, for a signed-in person. An
    /// agent gets none, nor a visitor to a demo with nobody picked, so no tool's schema names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub access: Option<WhoHasAccess>,
}

#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct RegistryRecoveryInfo {
    pub code: String,
    pub kind: String,
    pub message: String,
}

impl From<&VaultRegistryRecovery> for RegistryRecoveryInfo {
    fn from(recovery: &VaultRegistryRecovery) -> Self {
        let kind = match recovery.kind() {
            VaultRegistryRecoveryKind::Corrupt => "corrupt".to_string(),
            VaultRegistryRecoveryKind::UnsupportedSchema { .. } => "unsupported_schema".to_string(),
            VaultRegistryRecoveryKind::FutureSchema { .. } => "future_schema".to_string(),
        };
        Self {
            code: "vault_registry_recovery_required".to_string(),
            kind,
            message: recovery.message().to_string(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultDiscoveryResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_revision: Option<u64>,
    /// Counts Vault collection status changes, not note content: a note
    /// write does not advance it, so it cannot say whether a collection read
    /// includes a write. That read's participants can.
    pub collection_revision: u64,
    /// The Vaults whoever asks can read.
    pub vaults: Vec<VaultSummary>,
    /// The ones an admin manages and cannot read. Present for an admin, also
    /// when there are none, and absent for everyone else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub unreadable_vaults: Option<Vec<VaultSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RegistryRecoveryInfo>,
    /// Instance-wide publication posture: `true` only under
    /// `HATCHDOOR_DEMO_MODE`. Always serialized (never omitted) so the
    /// browser can tell "not a demo" from "did not say".
    pub demo_mode: bool,
}

#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultMutationResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<VaultSummary>,
    pub registry_revision: u64,
    /// Counts Vault collection status changes, not note content: a note
    /// write does not advance it, so it cannot say whether a collection read
    /// includes a write. That read's participants can.
    pub collection_revision: u64,
    /// Present only on an edit that changed a managed Git Vault's
    /// repository, branch or folder and found a checkout to set aside (#639).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_checkout: Option<RetiredCheckoutReport>,
    /// Only after giving a Vault away, which no tool does: the folder it was
    /// copied from, when some of that is still there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub left_behind: Option<PathBuf>,
}

/// The old checkout a managed Git Vault's identity change set aside (#639).
/// Its work is kept, never deleted: the next Git turn clones the new remote
/// afresh, and anything the old remote never received stays in the archive.
#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct RetiredCheckoutReport {
    /// Where the old checkout now lives, relative to the instance state
    /// directory.
    pub archive: String,
    /// Whether notes not yet committed were committed there before it moved.
    pub committed: bool,
    /// Commits in the old checkout that its remote does not have. Only the
    /// archive holds them.
    pub unpushed_commits: usize,
}

#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultScheduleResponse {
    pub vault_id: VaultId,
    pub schedule: String,
}

/// `username` is optional: a caller may supply a token alone, and the
/// registry substitutes a documented fixed placeholder
/// (`vault_registry::HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER`) rather than
/// requiring one (#130).
#[derive(Debug, Deserialize)]
pub struct HttpsCredentialsInput {
    #[serde(default)]
    pub username: Option<String>,
    pub token: String,
}

impl From<HttpsCredentialsInput> for HttpsCredentials {
    fn from(value: HttpsCredentialsInput) -> Self {
        Self {
            username: value.username.unwrap_or_default(),
            token: value.token,
        }
    }
}

/// Explicit three-state credential update, mirroring
/// `vault_registry::HttpsCredentialUpdate`. An explicit tag (rather than a
/// nullable field) keeps "leave the stored credential alone" distinguishable
/// from "clear it" without relying on JSON-null-vs-absent ambiguity.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HttpsCredentialsPatch {
    Keep,
    Remove,
    Replace {
        #[serde(default)]
        username: Option<String>,
        token: String,
    },
}

impl From<HttpsCredentialsPatch> for crate::vault_registry::HttpsCredentialUpdate {
    fn from(value: HttpsCredentialsPatch) -> Self {
        match value {
            HttpsCredentialsPatch::Keep => Self::Keep,
            HttpsCredentialsPatch::Remove => Self::Remove,
            HttpsCredentialsPatch::Replace { username, token } => Self::Replace(HttpsCredentials {
                username: username.unwrap_or_default(),
                token,
            }),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_keep_credentials() -> HttpsCredentialsPatch {
    HttpsCredentialsPatch::Keep
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateVaultRequest {
    pub expected_registry_revision: u64,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub source: DescribedSource,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default)]
    pub https_credentials: Option<HttpsCredentialsInput>,
    /// Absent means the server-wide `HATCHDOOR_ARCHIVE_PREFIX` applies.
    #[serde(default)]
    pub archive_folder: Option<String>,
    /// Absent means the server-wide author identity applies.
    #[serde(default)]
    pub commit_identity: Option<VaultCommitIdentity>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditVaultRequest {
    pub expected_registry_revision: u64,
    pub name: String,
    pub source: DescribedSource,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default = "default_keep_credentials")]
    pub https_credentials: HttpsCredentialsPatch,
    #[serde(default)]
    pub confirm_identity_change: bool,
    /// Absent means the server-wide `HATCHDOOR_ARCHIVE_PREFIX` applies.
    #[serde(default)]
    pub archive_folder: Option<String>,
    /// Absent means the server-wide author identity applies.
    #[serde(default)]
    pub commit_identity: Option<VaultCommitIdentity>,
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Parse a caller-supplied Vault ID. Both surfaces need it before they can
/// name a Vault, and both report the same `invalid_vault_id` refusal, so it
/// is a core concern rather than an axum path-extractor detail;
/// `handlers/vaults.rs` re-exports it for its sibling adapters.
pub(crate) fn parse_vault_id(raw: &str) -> Result<VaultId, VaultOperationError> {
    VaultId::from_str(raw).map_err(|_| {
        VaultOperationError::new(
            "invalid_vault_id",
            "Vault ID must be a canonical UUID v4",
            None,
            false,
        )
    })
}

/// Every error code this core can report.
///
/// The HTTP adapter turns each of these into a status code, and its
/// `every_management_error_code_keeps_its_historical_status` test asserts its
/// table covers exactly this list — so a code added here without a declared
/// status fails the tests rather than silently becoming a `500` through the
/// table's catch-all arm. The list is maintained by hand alongside the
/// constructors below, and exists only to constrain the adapters, so it is
/// compiled for tests alone.
#[cfg(test)]
pub(crate) const MANAGEMENT_ERROR_CODES: &[&str] = &[
    "invalid_vault_id",
    "invalid_vault_definition",
    "vault_not_found",
    "duplicate_vault_name",
    "vault_path_overlap",
    "identity_change_requires_disabled",
    "identity_change_requires_confirmation",
    "registry_revision_conflict",
    "checkout_set_aside_failed",
    "vault_path_outside_mount",
    "vault_access_too_low",
    "not_an_admin",
    "vault_folder_needs_admin",
    "agent_key_ended",
    "people_files_damaged",
    "vault_folder_is_a_home",
    "vault_folder_taken",
    "vault_name_is_no_folder_name",
    "no_people_folder",
    "vault_folder_on_the_move",
    "vault_folder_unavailable",
    "vault_folder_holds_another",
    "vault_folder_is_there",
    "people_folder_not_writable",
    "vault_is_part_of_a_repository",
    "vault_folder_not_moved",
    "vault_files_not_deleted",
    "vault_disabled",
    "capability_unavailable",
    "vault_registry_recovery_required",
    "vault_unavailable",
    "registry_revision_exhausted",
    "internal_error",
];

/// An instance-side failure: logged here with its real detail, reported to
/// every surface with the same sanitized message. The sanitization lives in
/// the core rather than in one adapter so a filesystem path cannot reach one
/// surface merely because that surface skipped the scrubbing.
fn state_directory_of(registry: &VaultRegistryStore) -> &std::path::Path {
    registry
        .path()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
}

fn internal_error(detail: impl AsRef<str>, vault_id: Option<VaultId>) -> VaultOperationError {
    error!(detail = %detail.as_ref(), "Vault collection API internal error");
    VaultOperationError::new("internal_error", "Internal server error", vault_id, false)
}

fn recovery_error(recovery: &VaultRegistryRecovery) -> VaultOperationError {
    VaultOperationError::new(
        "vault_registry_recovery_required",
        recovery.message().to_string(),
        None,
        true,
    )
}

fn definition_error(error: VaultDefinitionError, vault_id: Option<VaultId>) -> VaultOperationError {
    let message = error.to_string();
    let code = match error {
        VaultDefinitionError::VaultNotFound => "vault_not_found",
        // Both depend on other current registry records, not on the shape of
        // this request in isolation, so they are state conflicts rather than
        // malformed input — the same request would succeed against a
        // different existing registry state.
        VaultDefinitionError::DuplicateName => "duplicate_vault_name",
        VaultDefinitionError::PathOverlap(_) => "vault_path_overlap",
        VaultDefinitionError::IdentityChangeRequiresDisabled => "identity_change_requires_disabled",
        VaultDefinitionError::IdentityChangeRequiresConfirmation => {
            "identity_change_requires_confirmation"
        }
        VaultDefinitionError::FolderOnTheMove => "vault_folder_on_the_move",
        VaultDefinitionError::InvalidName
        | VaultDefinitionError::InvalidExclusionPattern
        | VaultDefinitionError::InvalidArchiveFolder
        | VaultDefinitionError::InvalidCommitIdentity
        | VaultDefinitionError::InvalidSource(_) => "invalid_vault_definition",
    };
    VaultOperationError::new(code, message, vault_id, false)
}

fn registry_error(error: VaultRegistryError, vault_id: Option<VaultId>) -> VaultOperationError {
    match error {
        VaultRegistryError::RevisionConflict { expected, actual } => VaultOperationError::new(
            "registry_revision_conflict",
            format!("expected registry revision {expected}, current revision is {actual}"),
            vault_id,
            true,
        ),
        VaultRegistryError::RecoveryRequired => VaultOperationError::new(
            "vault_registry_recovery_required",
            "The Vault registry requires operator recovery and cannot be written until it is restored.",
            vault_id,
            true,
        ),
        VaultRegistryError::RevisionExhausted => {
            let message = error.to_string();
            VaultOperationError::new("registry_revision_exhausted", message, vault_id, false)
        }
        VaultRegistryError::LockPoisoned => {
            internal_error("Vault registry write lock poisoned", vault_id)
        }
        VaultRegistryError::InvalidDefinition(error) => definition_error(error, vault_id),
        VaultRegistryError::Storage(detail) => internal_error(detail, vault_id),
    }
}

/// The folders on this machine a source names: `checked`, which must sit
/// inside the mount (a `local` path, an `existing_git` repository), and
/// `read`, the folder Hatchdoor reads (the repository joined with its
/// subdirectory).
#[derive(Debug, PartialEq, Eq)]
struct LocalFolders {
    checked: PathBuf,
    read: PathBuf,
}

impl LocalFolders {
    /// The folders as the source spells them, unresolved. `None` for a
    /// managed Git source, whose checkout Hatchdoor places itself (ADR-54
    /// decision 4).
    fn as_written(source: &VaultSource) -> Option<Self> {
        match source {
            VaultSource::Local { path } => Some(Self {
                checked: path.clone(),
                read: path.clone(),
            }),
            VaultSource::ExistingGit {
                repository_path,
                vault_subdirectory,
                ..
            } => Some(Self {
                checked: repository_path.clone(),
                read: vault_subdirectory.as_ref().map_or_else(
                    || repository_path.clone(),
                    |subdirectory| repository_path.join(subdirectory),
                ),
            }),
            VaultSource::ManagedGit { .. } => None,
        }
    }

    /// The same folders resolved through [`resolve_folder`].
    fn resolved(source: &VaultSource) -> Option<Self> {
        Self::as_written(source).map(|folders| Self {
            checked: resolve_folder(&folders.checked),
            read: resolve_folder(&folders.read),
        })
    }

    /// Whether these are the notes `previous` is on, and no folder around them.
    fn stay_on(&self, previous: &VaultSource) -> bool {
        Self::as_written(previous).is_some_and(|saved| {
            self.read == saved.read && self.checked.starts_with(&saved.checked)
        })
    }
}

/// Whether `source` keeps the notes of `previous` and names no repository or
/// branch to get others from, as when Local history is turned on or off.
fn only_its_kind_changes(previous: &VaultSource, source: &VaultSource) -> bool {
    let names_a_repository = match source {
        VaultSource::Local { .. } => false,
        VaultSource::ManagedGit { .. } => true,
        VaultSource::ExistingGit {
            repository_url,
            branch,
            ..
        } => {
            let branch = branch.as_deref().unwrap_or_default();
            repository_url.is_some() || !branch.trim().is_empty()
        }
    };
    !names_a_repository
        && LocalFolders::resolved(source).is_some_and(|folders| folders.stay_on(previous))
}

/// A folder resolved the way the registry will resolve it when it saves:
/// through the operating system first, as its `canonicalize` does, so
/// `link/..` resolves through the symlink here exactly as it will there. Only
/// a path that does not exist falls back to the registry's lexical form,
/// which the registry then refuses as unreadable anyway.
fn resolve_folder(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| crate::vault_registry::canonical_or_normalized(path))
}

/// Who may name which folder (ADR-54). The web app may name any folder the
/// process can read; an agent only one inside the Vault mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderScope {
    Anywhere,
    InsideMount,
    /// None but the one the Vault is on: an owner who is not an admin
    /// (ADR-59).
    TheVaultsOwn,
}

fn vault_not_found(vault_id: VaultId) -> VaultOperationError {
    VaultOperationError::new(
        "vault_not_found",
        "Vault definition was not found",
        Some(vault_id),
        false,
    )
}

fn vault_disabled(vault_id: VaultId) -> VaultOperationError {
    VaultOperationError::new("vault_disabled", "Vault is disabled", Some(vault_id), false)
}

fn vault_unavailable(vault_id: VaultId) -> VaultOperationError {
    VaultOperationError::new(
        "vault_unavailable",
        "Vault is not currently accepting background work",
        Some(vault_id),
        true,
    )
}

// ---------------------------------------------------------------------------
// Projections
// ---------------------------------------------------------------------------

/// The status projection every registry-known Vault should have once
/// reconciled. A missing entry means this request observed a registry commit
/// the runtime has not reconciled yet — every mutation below commits and
/// reconciles within the same call, so this is defensive rather than an
/// expected path, and is reported as a retryable Vault-scoped status error
/// rather than a panic.
fn unreconciled_snapshot(definition: &VaultDefinition) -> CollectionVaultSnapshot {
    CollectionVaultSnapshot {
        vault_id: definition.vault_id(),
        name: definition.name().to_string(),
        enabled: definition.enabled(),
        activation: VaultActivationStatus::Unavailable,
        local_content: LocalContentStatus::Unavailable,
        search: VaultSearchStatus::Unavailable,
        index_turn: None,
        git: VaultGitStatus::Disabled,
        watcher: VaultWatcherStatus::Disabled,
        capabilities: VaultCapabilities::default(),
        activation_error: Some(VaultRuntimeError {
            code: "vault_runtime_not_reconciled".to_string(),
            message: "This Vault's registry commit has not been reconciled into the live \
                      collection yet; retry shortly."
                .to_string(),
            retryable: true,
            detail: None,
        }),
        search_error: None,
        git_error: None,
        watcher_error: None,
        recovery_branch: None,
    }
}

fn vault_summary(
    definition: &VaultDefinition,
    snapshot: &CollectionVaultSnapshot,
    clock: Option<GitPollingClock>,
) -> VaultSummary {
    VaultSummary {
        vault_id: snapshot.vault_id,
        name: snapshot.name.clone(),
        enabled: snapshot.enabled,
        source: Some(definition.source().clone().into()),
        downloaded: false,
        exclude_patterns: definition.exclude_patterns().to_vec(),
        credential_configured: definition.credential_configured(),
        archive_folder: definition.archive_folder().map(str::to_string),
        commit_identity: definition.commit_identity().cloned(),
        activation: snapshot.activation,
        local_content: snapshot.local_content,
        search: snapshot.search,
        index_turn: snapshot.index_turn,
        git: snapshot.git,
        last_checked_at: clock
            .and_then(|clock| clock.last_checked_at)
            .map(format_timestamp),
        next_attempt_at: clock.map(|clock| format_timestamp(clock.next_attempt_at)),
        watcher: snapshot.watcher,
        capabilities: snapshot.capabilities,
        activation_error: snapshot.activation_error.clone(),
        search_error: snapshot.search_error.clone(),
        git_error: snapshot.git_error.clone(),
        watcher_error: snapshot.watcher_error.clone(),
        recovery_branch: snapshot.recovery_branch.clone(),
        link_style: None,
        link_path_form: None,
        access: None,
    }
}

/// The same for somebody who reads the Vault and does not manage it. The words
/// of an error name folders of the server, and the rest is what only its owner
/// and the admins set. They are not told whether a sign-in is on file either.
fn withhold_settings(summary: &mut VaultSummary) {
    summary.source = None;
    summary.downloaded = false;
    summary.exclude_patterns.clear();
    summary.commit_identity = None;
    summary.archive_folder = None;
    summary.credential_configured = false;
    summary.activation_error = None;
    summary.search_error = None;
    summary.git_error = None;
    summary.watcher_error = None;
    summary.recovery_branch = None;
}

/// The same for an owner who is not an admin: they set everything but the
/// folder, and nothing tells them where on the server it is (ADR-60).
fn withhold_folder(summary: &mut VaultSummary, source: &VaultSource, folder: &Path) {
    summary.source = summary
        .source
        .take()
        .map(DescribedSource::without_its_folder);
    for error in [
        &mut summary.activation_error,
        &mut summary.search_error,
        &mut summary.git_error,
        &mut summary.watcher_error,
    ]
    .into_iter()
    .flatten()
    {
        error.message = without_the_folders(&error.message, source, folder);
    }
}

/// `message` without the folders of the server that `source` names, nor the
/// `folder` the Vault is in, which a managed clone does not name. No message
/// is meant to name one to somebody who is no admin, and this is for the words
/// of a disk or of Git that do.
fn without_the_folders(message: &str, source: &VaultSource, folder: &Path) -> String {
    let named = [
        LocalFolders::as_written(source),
        LocalFolders::resolved(source),
    ];
    // The longer one first: it starts with the other.
    named
        .into_iter()
        .flatten()
        .flat_map(|folders| [folders.read, folders.checked])
        .chain([folder.to_path_buf()])
        .fold(message.to_string(), |message, folder| {
            message.replace(&folder.display().to_string(), "its folder")
        })
}

/// The public-safe projection of one enabled Vault for a demo with nobody
/// picked (#109).
///
/// Keeps everything a visitor browses with — identity, name, and the four
/// independent status fields, so partial/stale/unavailable participation stays
/// honest (#109's fourth criterion, and #116's slot vocabulary) — and withholds
/// everything that describes the operator's deployment rather than the content:
/// the source's absolute path or remote, the exclusion list, the archive
/// folder, the commit author's name and email, and the runtime error details,
/// whose messages embed absolute paths. The browser already falls back to its
/// own sentence for every absent error, which is what #124 asks a demo to show
/// anyway.
///
/// `credential_configured` survives deliberately: #133 designates it the only
/// credential signal, and it names no path, URL, or secret.
///
/// The capability block is rewritten rather than withheld or passed through
/// (#243). Derived, it describes the Vault's directory and source; published
/// unauthenticated it would name writes, pulls and retries that the demo guard
/// refuses. [`VaultCapabilities::for_public_demo`] holds that rule, so the
/// fields are not hand-assembled here. `local_content` is left alone: it is a
/// status field about the directory, and reporting `read_write` next to
/// `mutate: false` already means the right thing in this API, where a
/// pull-only Git Vault reads exactly the same way.
fn public_vault_summary(
    definition: &VaultDefinition,
    snapshot: &CollectionVaultSnapshot,
) -> VaultSummary {
    VaultSummary {
        vault_id: snapshot.vault_id,
        name: snapshot.name.clone(),
        enabled: snapshot.enabled,
        source: None,
        downloaded: false,
        exclude_patterns: Vec::new(),
        credential_configured: definition.credential_configured(),
        archive_folder: None,
        commit_identity: None,
        activation: snapshot.activation,
        local_content: snapshot.local_content,
        search: snapshot.search,
        index_turn: snapshot.index_turn,
        git: snapshot.git,
        last_checked_at: None,
        next_attempt_at: None,
        watcher: snapshot.watcher,
        capabilities: snapshot.capabilities.for_public_demo(),
        activation_error: None,
        search_error: None,
        git_error: None,
        watcher_error: None,
        recovery_branch: None,
        link_style: None,
        link_path_form: None,
        access: None,
    }
}

// ---------------------------------------------------------------------------
// The core
// ---------------------------------------------------------------------------

/// The Vault collection management core. Cheap to construct per call, like
/// [`crate::vault_read::VaultReadCore`] and
/// [`crate::vault_mutation::VaultMutationCore`]; it has the composed
/// runtime because a definition change touches the registry, the live
/// collection runtime, the work coordinator, and the managed-Git scheduler
/// together, and reconciling them in that order within one call is the
/// behaviour this module exists to own. A change that is saved is followed up in
/// a task with a clone of this ([`to_the_end`]), so a caller who hangs up leaves
/// none half done.
#[derive(Clone)]
pub struct VaultCollectionManagement {
    state: AppState,
    /// Asked first in every operation, so that a Vault out of reach is
    /// answered before anything about it can show.
    access: VaultAccess,
    folder_scope: FolderScope,
}

impl VaultCollectionManagement {
    pub fn new(state: &AppState, access: VaultAccess) -> Self {
        Self {
            state: state.clone(),
            access,
            folder_scope: FolderScope::Anywhere,
        }
    }

    /// The same core for a caller that may name a folder on this machine
    /// only inside the Vault mount (`VAULT_PATH`): the MCP tools (ADR-54). A
    /// `create` or `edit` that names or moves to a folder outside it is
    /// refused with `vault_path_outside_mount`; every other operation, and an
    /// edit that leaves a Vault's folder where it is, behaves as from
    /// [`Self::new`].
    pub fn within_vault_mount(state: &AppState, access: VaultAccess) -> Self {
        Self {
            state: state.clone(),
            access,
            folder_scope: FolderScope::InsideMount,
        }
    }

    fn may(&self, vault_id: VaultId, need: Need) -> Result<(), VaultOperationError> {
        self.access
            .allows(vault_id, need)
            .map_err(|denied| VaultOperationError::denied(vault_id, denied))
    }

    /// Which folders this caller may name for a Vault that is there.
    fn scope_of_an_edit(&self) -> FolderScope {
        if self.access.chooses_folders().is_ok() {
            self.folder_scope
        } else {
            FolderScope::TheVaultsOwn
        }
    }

    /// Refuse a source whose folder this caller may not name. An admin in the
    /// web app names any. An agent names one inside the mount, or the folder
    /// `previous` already names (ADR-54 decisions 1 and 2). An owner names the
    /// latter only.
    fn ensure_folder_allowed(
        &self,
        source: &VaultSource,
        previous: Option<&VaultSource>,
        vault_id: Option<VaultId>,
    ) -> Result<(), VaultOperationError> {
        let scope = match previous {
            Some(_) => self.scope_of_an_edit(),
            None => self.folder_scope,
        };
        if scope == FolderScope::Anywhere {
            return Ok(());
        }
        let Some(folders) = LocalFolders::resolved(source) else {
            return Ok(());
        };
        // Unchanged means the same kind of source on the folders the
        // registry saved, compared as saved: the registry stored them
        // resolved, and resolving them again now would follow a symlink that
        // appeared since. A change of kind on the same folder, such as a
        // plain folder becoming a Local history repository, is a move.
        if let Some(previous) = previous
            && std::mem::discriminant(previous) == std::mem::discriminant(source)
            && let Some(saved) = LocalFolders::as_written(previous)
            && (LocalFolders::as_written(source).as_ref() == Some(&saved) || folders == saved)
        {
            return Ok(());
        }
        if scope == FolderScope::TheVaultsOwn {
            // Turning Local history on or off changes the kind of source on
            // the same notes, and that is the owner's to decide.
            return if previous.is_some_and(|previous| folders.stay_on(previous)) {
                Ok(())
            } else {
                Err(self.folder_needs_admin(vault_id))
            };
        }
        let resolved_mount = resolve_folder(&self.state.vault_mount_root);
        if folders.checked.starts_with(&resolved_mount) {
            return Ok(());
        }
        Err(VaultOperationError::new(
            "vault_path_outside_mount",
            format!(
                "An agent can add or move a Vault only to a folder inside the Vault mount, {}. This folder is outside it, so nothing changed. An admin can add it from Settings in the Hatchdoor web app.",
                resolved_mount.display()
            ),
            vault_id,
            false,
        ))
    }

    /// Discovery: every Vault this instance serves, with the collection
    /// revision the statuses were read at. Reachable at zero enabled Vaults
    /// and while the registry itself needs operator recovery, which it
    /// reports as an explicit `recovery` object rather than as an error.
    ///
    /// It lists only what the caller reaches. An admin gets the Vaults they
    /// manage and cannot read under a key of their own (ADR-59).
    ///
    /// A demo with nobody picked (#109) lists only *enabled* definitions and
    /// builds each through [`public_vault_summary`]: a visitor there gets the
    /// notes and nothing about the instance. With a demo person the list is
    /// that person's, and the HTTP adapter leaves out what a demo hides
    /// (`demo_answers`).
    pub fn list(&self) -> Result<VaultDiscoveryResponse, VaultOperationError> {
        match self.state.vault_registry.load() {
            Ok(VaultRegistryState::Ready(registry_snapshot)) => {
                let collection_snapshot = self.state.vaults.snapshot();
                let notes_alone = self.gives_out_notes_alone();
                let mut vaults = Vec::new();
                let mut unreadable_vaults = Vec::new();
                for definition in registry_snapshot.definitions() {
                    let vault_id = definition.vault_id();
                    let reach = self.access.reach(vault_id);
                    if !reach.sees() || (notes_alone && !definition.enabled()) {
                        continue;
                    }
                    let mut summary = self.summary(&definition, &collection_snapshot);
                    if reach.level.is_none() {
                        unreadable_vaults.push(summary);
                        continue;
                    }
                    if !notes_alone && let Some(style) = self.link_style(vault_id) {
                        summary.link_style = Some(style.style);
                        summary.link_path_form = Some(style.path_form);
                    }
                    vaults.push(summary);
                }
                Ok(VaultDiscoveryResponse {
                    registry_revision: Some(registry_snapshot.revision()),
                    collection_revision: collection_snapshot.collection_revision,
                    vaults,
                    unreadable_vaults: self
                        .access
                        .runs_the_instance()
                        .is_ok()
                        .then_some(unreadable_vaults),
                    recovery: None,
                    demo_mode: self.state.demo_mode,
                })
            }
            Ok(VaultRegistryState::Recovery(recovery)) => Ok(VaultDiscoveryResponse {
                registry_revision: None,
                collection_revision: 0,
                vaults: Vec::new(),
                unreadable_vaults: self.access.runs_the_instance().is_ok().then(Vec::new),
                recovery: Some(self.recovery_info(&recovery)),
                demo_mode: self.state.demo_mode,
            }),
            Err(error) => Err(internal_error(error.to_string(), None)),
        }
    }

    /// Why the Vault list cannot be read. Someone who is not an admin, a visitor
    /// to a demo included, can only ask one, and the words name a file of the server.
    fn recovery_info(&self, recovery: &VaultRegistryRecovery) -> RegistryRecoveryInfo {
        let mut info = RegistryRecoveryInfo::from(recovery);
        if self.access.runs_the_instance().is_err() {
            info.message =
                "The list of Vaults cannot be read right now. Ask an admin of this server."
                    .to_string();
        }
        info
    }

    /// One active Vault's link style, read from its directory now (ADR-33).
    /// Without Obsidian settings it walks the Vault and reads every note
    /// changed since the last listing, so this blocks on disk and the callers
    /// of [`Self::list`] run it off the async runtime.
    fn link_style(&self, vault_id: VaultId) -> Option<crate::vault::VaultLinkStyle> {
        let control = self.state.vaults.runtime(vault_id)?;
        let root = control.vault_path();
        crate::vault::vault_link_style(root, || {
            let catalog = control.authoritative_catalog().ok()?;
            Some(crate::vault::count_link_forms(
                root,
                catalog.by_slug.values().map(|note| note.path.as_path()),
            ))
        })
    }

    /// Create a new Vault definition.
    ///
    /// Whoever adds it owns it. A new one is a folder in the home folder of
    /// whoever that is; one that is there already takes an admin (ADR-60). An
    /// agent needs a key at manage, and what it adds is its person's.
    pub async fn create(
        &self,
        request: CreateVaultRequest,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        let core = self.clone();
        to_the_end(async move { core.create_now(request).await }).await
    }

    async fn create_now(
        &self,
        request: CreateVaultRequest,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        self.access
            .adds_vaults()
            .map_err(|refused| VaultOperationError::refused(&refused, None))?;
        if let VaultRegistryState::Recovery(recovery) = (self.state.vault_registry.load())
            .map_err(|error| internal_error(error.to_string(), None))?
        {
            return Err(recovery_error(&recovery));
        }
        let Placed { source, made } = self.place(&request.name, request.source)?;
        let vault = NamedVault {
            id: VaultRegistryStore::new_vault_id().map_err(|error| registry_error(error, None))?,
            name: Some(request.name.trim().to_string()),
        };
        let vault_id = vault.id;

        let definition = NewVaultDefinition {
            name: request.name,
            enabled: request.enabled,
            source,
            exclude_patterns: request.exclude_patterns,
            https_credentials: request.https_credentials.map(Into::into),
            archive_folder: request.archive_folder,
            commit_identity: request.commit_identity,
        };
        let added_by = (self.access.adding(&vault))
            .map_err(|refused| VaultOperationError::refused(&refused, None))?;
        self.begin_add(vault_id, Some(added_by), made.as_ref())?;
        let snapshot = self
            .state
            .vault_registry
            .add_as(vault_id, request.expected_registry_revision, definition)
            .inspect_err(|_| self.give_up_add(vault_id, made.as_ref()))
            .map_err(|error| registry_error(error, None))?;

        // Before the collection takes the Vault in: its owner then hears of it
        // with everyone else, and has it also when that step fails.
        let cloned_into = (made.as_ref().filter(|made| made.is_clone()))
            .map(|made| canonical_or_normalized(&made.path));
        let people = &self.state.people;
        let owned = people.own_added_vault(&self.access, vault, cloned_into, made.is_none());
        match owned.await {
            Ok(()) => self.forget_add(vault_id, made.as_ref()),
            Err(refused) => {
                error!(%vault_id, ?refused, "Could not save who owns a new Vault");
                // Someone who is no admin would never see the Vault they made,
                // and an agent may have lost its key since it asked. Any other
                // stays, and the next start of the server says whose it is.
                if made.is_some() || self.access.agent().is_some() {
                    self.take_off(vault_id).await?;
                    self.give_up_add(vault_id, made.as_ref());
                    return Err(VaultOperationError::refused(&refused, None));
                }
            }
        }
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, Some(vault_id)))?;
        Ok(self.mutation_response(&snapshot, Some(vault_id)))
    }

    /// Edit an existing Vault definition.
    pub async fn edit(
        &self,
        vault_id: VaultId,
        request: EditVaultRequest,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        let core = self.clone();
        to_the_end(async move { core.edit_now(vault_id, request).await }).await
    }

    async fn edit_now(
        &self,
        vault_id: VaultId,
        request: EditVaultRequest,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        self.may(vault_id, Need::Manage)?;
        // Captured before `request.https_credentials` moves into `edit`
        // below. `VaultDefinition`'s `PartialEq` only ever compares
        // `credential_configured` (a bool), never the redacted credential
        // value itself — by design, so retention/reconciliation never needs
        // to see a plaintext secret. That means replacing token A with token
        // B leaves `credential_configured` `true` before and after, so
        // nothing downstream of the registry commit can observe "credentials
        // actually changed" from the definition alone; this flag is the one
        // place that genuinely knows a new value was written this call
        // (issue #97's reopening finding 3; also relied on below for issue
        // #98's reopening finding, since the same blind spot means
        // `reconcile()` never emits a collection-revision event for a
        // credential-only change either).
        let credentials_replaced = matches!(
            request.https_credentials,
            HttpsCredentialsPatch::Replace { .. }
        );

        let listed = self.listed()?;
        let current = listed
            .definition(vault_id)
            .ok_or_else(|| vault_not_found(vault_id))?;
        let own_clone = self.own_clone(vault_id, current.source());
        let refused = |error: VaultRegistryError| {
            self.owners_registry_error(error, vault_id, current.source())
        };
        let Placed { source, made } =
            self.source_of_an_edit(vault_id, &request, current.source(), own_clone.as_deref())?;
        // Spelled as the list has it, so that a clone starts over only when
        // the list sees another repository too.
        let source = if own_clone.is_some() {
            normalize_structural_source(source).map_err(refused)?
        } else {
            source
        };
        // Checked first against the definition read now, so a folder outside
        // the mount is refused before the registry says whether it exists,
        // and again below against the definition the save replaces, so a
        // change that lands in between cannot slip past (ADR-54 decision 2).
        let ensure_allowed = |previous: &VaultSource| {
            if made.is_some() {
                return Ok(());
            }
            self.ensure_no_home(&source, Some(previous))?;
            // Which of its subfolders the Vault is in is its owner's to say.
            let in_own_clone = |source: &VaultSource| {
                let folders = LocalFolders::as_written(source);
                own_clone.is_some() && folders.map(|on| on.checked) == own_clone
            };
            if in_own_clone(previous) && in_own_clone(&source) {
                return Ok(());
            }
            self.ensure_folder_allowed(&source, Some(previous), Some(vault_id))
        };
        ensure_allowed(current.source())?;
        // Another repository can hold what the token of 2.x was kept from.
        let ensure_no_other_repository = |previous: &VaultSource| {
            if only_its_kind_changes(previous, &source) {
                return Ok(());
            }
            let adds = self.access.adds_vaults();
            adds.map_err(|refused| VaultOperationError::refused(&refused, Some(vault_id)))
        };
        // Asked before the save too, which first wants the Vault off: an agent
        // would turn it off for nothing. One that read an older list hears that.
        if made.is_none()
            && listed.revision() == request.expected_registry_revision
            && let Ok(as_listed) = normalize_structural_source(source.clone())
            && !same_source_identity(current.source(), &as_listed)
        {
            ensure_no_other_repository(current.source())?;
        }
        let replaced = own_clone
            .as_deref()
            .filter(|clone| self.clone_starts_over(clone, current.source(), &source));

        let edit = VaultDefinitionEdit {
            name: request.name,
            source: source.clone(),
            exclude_patterns: request.exclude_patterns,
            https_credentials: request.https_credentials.into(),
            confirm_identity_change: request.confirm_identity_change,
            archive_folder: request.archive_folder,
            commit_identity: request.commit_identity,
        };
        // Its identity changes only while it is off, and what it was doing
        // then can still be going on.
        if !current.enabled() {
            self.wait_until_still(vault_id).await;
        }
        if let Some(made) = &made {
            self.begin_add(vault_id, None, Some(made))?;
        }
        let mut retired = None;
        let mut noted = None;
        let mut forgets_last_sync = false;
        let prepare = |pending: PendingEdit<'_>| {
            // The wait above can outlast a key or a role.
            self.may(vault_id, Need::Manage)?;
            ensure_allowed(pending.previous)?;
            if pending.identity_changed {
                ensure_no_other_repository(pending.previous)?;
            }
            if pending.identity_changed {
                self.end_earlier_set_aside(vault_id, &pending)?;
            }
            retired = match &replaced {
                Some(clone) => self.retire_home_clone(vault_id, clone, &pending, &mut noted)?,
                None => self.retire_managed_checkout(vault_id, &pending, &mut noted)?,
            };
            forgets_last_sync = pending.identity_changed
                || !git_status_outlives_edit(
                    pending.previous,
                    &source,
                    self.state.managed_git.remembers_a_failure(vault_id),
                );
            Ok(())
        };
        let registry = &self.state.vault_registry;
        let revision = request.expected_registry_revision;
        let saved = if replaced.is_some() {
            registry.edit_replacing_clone(revision, vault_id, edit, prepare)
        } else {
            registry.edit_prepared(revision, vault_id, edit, prepare)
        };
        // The remembered sync belongs to the repository the Vault no longer
        // names, whatever kind of source it was. Kept, it would put the new
        // clone a whole poll interval after that repository's last sync and
        // republish its status meanwhile (#802). One that says nothing about
        // the Vault's new Git mode goes too, also when the mode was changed
        // while the Vault was paused (#968). Forgotten only now, once saved,
        // so a refused edit keeps it, and before the move is, so that a start
        // after a stop right here still does it.
        if saved.is_ok() && forgets_last_sync {
            self.state.managed_git.forget_persisted_state(vault_id);
        }
        // Saved or not: the list on disk says which of the two clones stays.
        if let Some(noted) = &noted {
            self.end_noted(vault_id, noted);
        }
        let snapshot = saved.map_err(|error| {
            if let Some(made) = &made {
                self.give_up_made(vault_id, made);
            }
            match error {
                PreparedEditError::Registry(error) => refused(error),
                PreparedEditError::Prepare(error) => error,
            }
        })?;
        let from_a_remote = matches!(
            source.git_mode(),
            Some(VaultGitMode::PullOnly | VaultGitMode::TwoWay)
        );
        if let Some(clone) = own_clone.as_deref().filter(|_| !from_a_remote)
            && let Err(error) = crate::git::home_clone::give_up_download(clone)
        {
            error!(%vault_id, %error, "Could not end the wait for a first download");
        }
        if let Some(made) = made {
            let cloned_into = canonical_or_normalized(&made.path);
            let people = &self.state.people;
            match people.note_clone(&self.access, vault_id, cloned_into).await {
                Ok(()) => self.forget_made(vault_id, &made),
                // The next start of the server notes it.
                Err(error) => {
                    error!(%vault_id, ?error, "Could not note that Hatchdoor made a clone");
                }
            }
        }
        self.record_edit(&current, &snapshot, credentials_replaced)
            .await;
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, Some(vault_id)))?;
        if credentials_replaced {
            self.request_git_retry_after_credential_replacement(&snapshot, vault_id);
            // Issue #98's reopening finding: `reconcile()` retained the same
            // `VaultControlBlock` above (definition equality can't see a
            // credential-only change), so it never bumped
            // `collection_revision` or emitted an event for this Vault.
            // Notify explicitly so SSE consumers can still invalidate its
            // Git/capability state after a real secret rotation.
            self.state.vaults.notify_definition_changed(vault_id);
        }
        let mut response = self.mutation_response(&snapshot, Some(vault_id));
        response.retired_checkout = retired.map(|retired| RetiredCheckoutReport {
            archive: retired.archive.to_string_lossy().into_owned(),
            committed: retired.committed,
            unpushed_commits: retired.unpushed_commits,
        });
        Ok(response)
    }

    /// What an edit changed, in the activity record: a new name, new settings,
    /// both, or nothing at all.
    async fn record_edit(
        &self,
        before: &VaultDefinition,
        saved: &VaultRegistrySnapshot,
        credentials_replaced: bool,
    ) {
        let Some(after) = saved.definition(before.vault_id()) else {
            return;
        };
        let mut changes = Vec::new();
        if after.name() != before.name() {
            changes.push(VaultChange::Renamed(after.name().to_string()));
        }
        let settings = changed_settings(before, &after, credentials_replaced);
        if !settings.is_empty() {
            changes.push(VaultChange::Settings(settings));
        }
        let vault = NamedVault {
            id: before.vault_id(),
            name: Some(before.name().to_string()),
        };
        self.record(vault, changes).await;
    }

    /// The change is made by now, so one that cannot be recorded is said in the
    /// log and stays.
    async fn record(&self, vault: NamedVault, changes: Vec<VaultChange>) {
        if changes.is_empty() {
            return;
        }
        let vault_id = vault.id;
        let people = &self.state.people;
        if let Err(refused) = people.vault_changed(&self.access, vault, changes).await {
            error!(%vault_id, ?refused, "Could not record a change to a Vault");
        }
    }

    /// Set a managed Git Vault's checkout aside when a validated edit is about
    /// to change its repository, branch or folder (#639), so the next Git
    /// turn clones the new identity instead of failing validation against
    /// the old checkout forever. Runs before the edit is saved: when the old
    /// checkout's notes cannot be committed, the edit is refused and the
    /// checkout stays where it is. `noted` is as on
    /// [`Self::retire_home_clone`].
    ///
    /// This also covers a change away from managed Git: a later change back
    /// would otherwise find a checkout of whatever remote it last named.
    fn retire_managed_checkout(
        &self,
        vault_id: VaultId,
        pending: &PendingEdit<'_>,
        noted: &mut Option<MoveUnderWay>,
    ) -> Result<Option<crate::git::RetiredCheckout>, VaultOperationError> {
        let VaultSource::ManagedGit { mode, .. } = pending.previous else {
            return Ok(None);
        };
        if !pending.identity_changed {
            return Ok(None);
        }
        let state_directory = self.managed_state_directory();
        let (author_name, author_email) = self.commits_as(pending);
        crate::git::retire_managed_checkout(
            &state_directory,
            vault_id,
            *mode,
            &author_name,
            &author_email,
            |route| self.note_set_aside(vault_id, pending, route, true, noted),
        )
        .map_err(|error| {
            let message = if error.code() == "managed_git_validation_failed" {
                // Hatchdoor cannot commit in a checkout it cannot validate,
                // so only moving it by hand gets the Vault past it (#802).
                format!(
                    "Nothing changed: the Vault's current checkout no longer matches what Hatchdoor cloned, so its notes cannot be committed, and it stays where it is. To change the repository anyway, pause the Vault, move the folder vaults/{vault_id}/repository out of Hatchdoor's state folder, and save again. See \"Changing the repository refused\" in How to troubleshoot common problems."
                )
            } else {
                format!(
                    "Nothing changed: the Vault's current checkout could not be set aside, so it and its notes stay where they are. {}",
                    error.message()
                )
            };
            VaultOperationError::new(
                "checkout_set_aside_failed",
                message,
                Some(vault_id),
                error.retryable(),
            )
        })
        .inspect(|retired| {
            if let Some(retired) = retired {
                info!(
                    %vault_id,
                    archive = %retired.archive.display(),
                    committed = retired.committed,
                    unpushed_commits = retired.unpushed_commits,
                    "set a managed checkout aside for an identity change"
                );
            }
        })
    }

    /// Whose name a commit of the Vault carries before the edit.
    fn commits_as(&self, pending: &PendingEdit<'_>) -> (String, String) {
        let (default_name, default_email) =
            crate::git::config::author_defaults(&self.state.runtime_config.snapshot());
        crate::git::config::resolve_commit_identity(
            pending.previous_commit_identity,
            &default_name,
            &default_email,
        )
    }

    /// Where an edit puts the Vault. A folder of the server it leaves out is
    /// the one the Vault is on, and only an admin names one.
    fn source_of_an_edit(
        &self,
        vault_id: VaultId,
        request: &EditVaultRequest,
        current: &VaultSource,
        own_clone: Option<&Path>,
    ) -> Result<Placed, VaultOperationError> {
        let asked = match own_clone {
            // The clone of whoever asks is one with a path in the list, and
            // another address for it is still about that clone.
            Some(clone) => request.source.clone().into_clone_in(clone),
            None => request.source.clone(),
        };
        let chooses_folders = self.access.chooses_folders().is_ok();
        if request.source.names_a_folder() && !chooses_folders {
            return Err(self.folder_needs_admin(Some(vault_id)));
        }
        let was_managed = matches!(current, VaultSource::ManagedGit { .. });
        if matches!(asked, DescribedSource::ManagedGit { .. }) && !was_managed {
            // Another folder than the one it is on, wherever that is.
            if !chooses_folders {
                return Err(self.folder_needs_admin(Some(vault_id)));
            }
            return self.place_clone(&request.name, asked);
        }
        let source = asked
            .resolved_against(Some(current))
            .ok_or_else(|| no_folder_named(Some(vault_id)))?;
        Ok(Placed { source, made: None })
    }

    /// The instance state directory: the folder holding the registry file,
    /// where managed checkouts live. The executor derives it the same way.
    fn managed_state_directory(&self) -> std::path::PathBuf {
        state_directory_of(&self.state.vault_registry).to_path_buf()
    }

    /// Enable or disable an existing Vault definition.
    pub async fn set_enabled(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
        enabled: bool,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        let core = self.clone();
        to_the_end(async move {
            core.set_enabled_now(vault_id, expected_registry_revision, enabled)
                .await
        })
        .await
    }

    async fn set_enabled_now(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
        enabled: bool,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        self.may(vault_id, Need::Manage)?;
        let _leaving = (!enabled).then(|| self.state.vaults.begin_leaving(vault_id));
        let before = (self.listed().ok()).and_then(|list| list.definition(vault_id));
        let result = if enabled {
            self.state
                .vault_registry
                .enable(expected_registry_revision, vault_id)
        } else {
            self.state
                .vault_registry
                .disable(expected_registry_revision, vault_id)
        };
        let snapshot = result.map_err(|error| {
            let definition = self
                .listed()
                .ok()
                .and_then(|list| list.definition(vault_id));
            match definition {
                Some(vault) => self.owners_registry_error(error, vault_id, vault.source()),
                None => registry_error(error, Some(vault_id)),
            }
        })?;
        if before.is_some_and(|before| before.enabled() != enabled) {
            let turned = if enabled {
                VaultChange::TurnedOn
            } else {
                VaultChange::TurnedOff
            };
            self.record(self.named(vault_id), vec![turned]).await;
        }
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, Some(vault_id)))?;
        Ok(self.mutation_response(&snapshot, Some(vault_id)))
    }

    /// Remove a Vault for everyone. Its files stay, and so does what an admin
    /// needs to bring it back.
    pub async fn disconnect(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        let core = self.clone();
        to_the_end(async move {
            core.disconnect_now(vault_id, expected_registry_revision)
                .await
        })
        .await
    }

    async fn disconnect_now(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        self.may(vault_id, Need::Manage)?;
        let _leaving = self.state.vaults.begin_leaving(vault_id);
        let vault = self.named(vault_id);
        let snapshot = self
            .state
            .vault_registry
            .remove(
                expected_registry_revision,
                vault_id,
                self.state.people.written_now(),
            )
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        // Nobody brings it back and shares it again before that ends.
        let _held = self.state.vault_registry.hold(vault_id);
        // Whoever it was shared with hears that it went before that ends.
        let reconciled = self.reconcile_after_commit(&snapshot).await;
        if let Err(refused) = self.state.people.vault_removed(&self.access, vault).await {
            // Nothing opens by what is left: the Vault is gone, and bringing
            // it back ends the sharing too.
            error!(%vault_id, ?refused, "Could not end the sharing of a removed Vault");
        }
        reconciled.map_err(|error| internal_error(error, Some(vault_id)))?;
        Ok(self.mutation_response(&snapshot, None))
    }

    /// Request an immediate Git turn for one Vault, bypassing its schedule: a
    /// remote sync for a Vault that has a remote, and a local commit for one
    /// that does not.
    pub fn sync(&self, vault_id: VaultId) -> Result<VaultScheduleResponse, VaultOperationError> {
        self.may(vault_id, Need::Change)?;
        self.managed_git_control(vault_id, false)
    }

    /// For a Vault with Git, the same admitted operation as [`Self::sync`],
    /// kept as a distinctly named entry point (mirrors
    /// `ManagedGitScheduler::retry_now`).
    ///
    /// A Local Vault has no Git turn to retry. Its retry looks at the folder
    /// again now, restarts a watcher that failed to start, and asks for an
    /// Index turn once the folder can be read (#641). A folder that still
    /// cannot be read answers `vault_unavailable` with the reason the probe
    /// found.
    pub async fn retry(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultScheduleResponse, VaultOperationError> {
        self.may(vault_id, Need::Change)?;
        let definition = self.enabled_definition(vault_id)?;
        if !matches!(definition.source(), VaultSource::Local { .. }) {
            return self.managed_git_control(vault_id, true);
        }
        let runtime = self
            .state
            .vaults
            .runtime(vault_id)
            .ok_or_else(|| vault_unavailable(vault_id))?;
        // The probe stats the folder, which a stalled network share can hold
        // up, so it runs off the workers that serve requests.
        let probe = runtime.clone();
        let readable = tokio::task::spawn_blocking(move || probe.retry_local_content())
            .await
            .map_err(|error| internal_error(error.to_string(), Some(vault_id)))?;
        if !readable {
            let message = runtime.snapshot().activation_error.map_or_else(
                || "The Vault's folder cannot be read".to_string(),
                |error| error.message,
            );
            return Err(VaultOperationError::new(
                "vault_unavailable",
                message,
                Some(vault_id),
                true,
            ));
        }
        schedule_response(
            vault_id,
            self.state
                .vault_work
                .request(vault_id, VaultWorkKind::Index),
        )
    }

    /// Admit a request to publish this Vault's side of a sync conflict to its
    /// recovery branch (ADR-30). Only a Two-way Vault whose Git status
    /// reports a conflict is eligible, which is exactly its
    /// `publish_recovery` capability. The publish runs later, as a Git turn
    /// of its own under the Vault's mutation lock, and reports on the Vault's
    /// `recovery_branch` status rather than here.
    pub async fn publish_recovery(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultScheduleResponse, VaultOperationError> {
        self.may(vault_id, Need::Manage)?;
        self.enabled_definition(vault_id)?;
        let eligible = self
            .state
            .vaults
            .runtime(vault_id)
            .is_some_and(|runtime| runtime.snapshot().capabilities.publish_recovery);
        if !eligible {
            return Err(VaultOperationError::new(
                "capability_unavailable",
                "A recovery branch can only be published for a Two-way Vault whose sync \
                 stopped on a conflict",
                Some(vault_id),
                false,
            ));
        }
        let asked = schedule_response(
            vault_id,
            self.state
                .vault_work
                .request(vault_id, VaultWorkKind::Recovery),
        )?;
        self.record(self.named(vault_id), vec![VaultChange::RecoveryBranch])
            .await;
        Ok(asked)
    }

    /// Admit one manual Git operation, choosing it from what this Vault
    /// actually has (#267).
    ///
    /// A Vault with a remote gets its remote sync, unchanged. A Vault with no
    /// remote, which means Local history, gets a commit turn, which is the
    /// whole of its Git behaviour. Only a Vault with neither is refused, so the old blanket
    /// refusal narrows from "this Vault has no remote" to "this Vault has no
    /// Git at all": remote *synchronisation* is still never attempted for
    /// Local history, because a commit turn opens no connection.
    ///
    /// A manual commit also clears any cooldown a previous failure armed. The
    /// operator asking for one is the case that suppression must not swallow,
    /// exactly as `VaultWorkCoordinator::request_if_idle`'s own doc comment
    /// reserves the guaranteed rerun for a user-driven request.
    fn managed_git_control(
        &self,
        vault_id: VaultId,
        retry: bool,
    ) -> Result<VaultScheduleResponse, VaultOperationError> {
        let definition = self.enabled_definition(vault_id)?;
        let Some(poll_interval) = definition.source().managed_git_poll_interval() else {
            if !crate::git::source_commits(definition.source()) {
                return Err(VaultOperationError::new(
                    "capability_unavailable",
                    "Manual Git sync is only available for a Vault that keeps Git history",
                    Some(vault_id),
                    false,
                ));
            }
            self.state.commit_cooldown.clear(vault_id);
            return schedule_response(
                vault_id,
                self.state
                    .vault_work
                    .request(vault_id, VaultWorkKind::Commit),
            );
        };

        let schedule = if retry {
            self.state.managed_git.retry_now(vault_id, poll_interval)
        } else {
            self.state.managed_git.sync_now(vault_id, poll_interval)
        };
        schedule_response(vault_id, schedule)
    }

    /// Request one Vault's next Index turn. This only admits work to the
    /// shared FIFO; the runtime worker performs the authoritative Markdown
    /// scan and atomic snapshot publication.
    pub async fn refresh(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultScheduleResponse, VaultOperationError> {
        self.may(vault_id, Need::Change)?;
        self.enabled_definition(vault_id)?;
        let runtime = self.state.vaults.runtime(vault_id);
        // A Local Vault's folder is looked at again first, off the request
        // workers, so a refresh answers for the folder as it stands, not as
        // activation found it (#641).
        if let Some(runtime) = &runtime {
            let probe = runtime.clone();
            tokio::task::spawn_blocking(move || probe.reprobe_local_content())
                .await
                .map_err(|error| internal_error(error.to_string(), Some(vault_id)))?;
        }
        if runtime.is_none_or(|runtime| !runtime.snapshot().capabilities.browse) {
            return Err(VaultOperationError::new(
                "capability_unavailable",
                "Vault refresh requires currently usable local Markdown content",
                Some(vault_id),
                true,
            ));
        }
        schedule_response(
            vault_id,
            self.state
                .vault_work
                .request(vault_id, VaultWorkKind::Index),
        )
    }

    /// Let someone or a group into a Vault, or change what they can do with it.
    pub async fn share(
        &self,
        vault_id: VaultId,
        to: Holder,
        level: Level,
    ) -> Result<(), SharingRefused> {
        let vault = self.shared_vault(vault_id)?;
        let core = self.clone();
        to_the_end(async move {
            let people = &core.state.people;
            let shared = people.share_vault(&core.access, vault, to, level).await;
            core.sharing_changed(vault_id, shared)
        })
        .await
    }

    /// Take someone or a group out of a Vault, or leave it.
    pub async fn stop_sharing(
        &self,
        vault_id: VaultId,
        from: Holder,
    ) -> Result<(), SharingRefused> {
        let vault = self.shared_vault(vault_id)?;
        let core = self.clone();
        to_the_end(async move {
            let people = &core.state.people;
            let stopped = people.stop_sharing_vault(&core.access, vault, from).await;
            core.sharing_changed(vault_id, stopped)
        })
        .await
    }

    fn sharing_changed(
        &self,
        vault_id: VaultId,
        changed: Result<(), Refused>,
    ) -> Result<(), SharingRefused> {
        changed.map_err(|refused| sharing_refused(vault_id, refused))?;
        self.state.vaults.notify_access_changed(vec![vault_id]);
        Ok(())
    }

    /// A Vault that is there and that this caller knows of.
    fn shared_vault(&self, vault_id: VaultId) -> Result<NamedVault, VaultOperationError> {
        let vault = self.named(vault_id);
        if vault.name.is_none() || !self.access.reach(vault_id).sees() {
            return Err(vault_not_found(vault_id));
        }
        Ok(vault)
    }

    fn named(&self, vault_id: VaultId) -> NamedVault {
        let named = vaults_by_name(&self.state).into_iter();
        named
            .into_iter()
            .find(|vault| vault.id == vault_id)
            .unwrap_or(NamedVault {
                id: vault_id,
                name: None,
            })
    }

    fn source_folder(&self, vault_id: VaultId, source: &VaultSource) -> PathBuf {
        self.state
            .vault_registry
            .source_vault_path(vault_id, source)
    }

    /// Why the list refused a change by whoever owns the Vault. Its words can
    /// name the folder the Vault is in, which only an admin is told.
    fn owners_registry_error(
        &self,
        error: VaultRegistryError,
        vault_id: VaultId,
        source: &VaultSource,
    ) -> VaultOperationError {
        let mut refused = registry_error(error, Some(vault_id));
        if self.access.chooses_folders().is_err()
            && without_the_folders(
                &refused.message,
                source,
                &self.source_folder(vault_id, source),
            ) != refused.message
        {
            refused.message = "Hatchdoor can't use this Vault's folder on the server right now, so nothing changed. Ask an admin to look at it.".to_string();
        }
        refused
    }

    fn ensure_admin(&self) -> Result<(), VaultOperationError> {
        self.access
            .runs_the_instance()
            .map_err(|refused| match refused {
                Refused::KeyTooLow { .. } => VaultOperationError::refused(&refused, None),
                _ => VaultOperationError::new(
                    "not_an_admin",
                    "Only an admin can do that.",
                    None,
                    false,
                ),
            })
    }

    /// One Vault as this caller may see it.
    fn summary(
        &self,
        definition: &VaultDefinition,
        collection: &VaultCollectionSnapshot,
    ) -> VaultSummary {
        let vault_id = definition.vault_id();
        let snapshot = collection
            .vaults
            .get(&vault_id)
            .cloned()
            .unwrap_or_else(|| unreconciled_snapshot(definition));
        if self.gives_out_notes_alone() {
            return public_vault_summary(definition, &snapshot);
        }
        let clock = self.state.managed_git.polling_clock(vault_id);
        let mut summary = vault_summary(definition, &snapshot, clock);
        let reach = self.access.reach(vault_id);
        summary.access = self.access.who_has_access(vault_id);
        summary.capabilities = summary.capabilities.within(reach);
        summary.downloaded = self.own_clone(vault_id, definition.source()).is_some();
        if !reach.manages {
            withhold_settings(&mut summary);
        } else if self.access.chooses_folders().is_err() {
            withhold_folder(
                &mut summary,
                definition.source(),
                &self.state.vault_registry.vault_path(definition),
            );
        }
        if self.state.demo_mode {
            // What the person may do, a visitor may not.
            summary.capabilities = summary.capabilities.for_public_demo();
        }
        summary
    }

    /// Whether this is a demo with nobody picked, for a visitor.
    fn gives_out_notes_alone(&self) -> bool {
        self.state.demo_mode && self.access.is_for_notes_alone()
    }

    /// The changes this caller hears of, for the event stream.
    pub fn news(&self) -> CollectionNews {
        CollectionNews {
            vaults: self.state.vaults.clone(),
            access: self.access.clone(),
            told: None,
        }
    }

    /// The collection-revision channel the HTTP adapter's SSE route publishes
    /// from. It lives here because ADR-19 forbids an adapter reaching past a
    /// core into the runtime; the `Event` framing, keep-alive, and stream
    /// itself stay in the adapter, which is the only surface that has one.
    pub fn subscribe_revisions(
        &self,
    ) -> tokio::sync::watch::Receiver<VaultCollectionRevisionEvent> {
        self.state.vaults.subscribe_revisions()
    }

    /// The Vault-control precondition both manual Git controls and the Index
    /// refresh share: the Vault has to be in the registry and enabled before
    /// any per-source capability question is worth asking.
    fn enabled_definition(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultDefinition, VaultOperationError> {
        let registry_snapshot = match self.state.vault_registry.load() {
            Ok(VaultRegistryState::Ready(snapshot)) => snapshot,
            Ok(VaultRegistryState::Recovery(recovery)) => return Err(recovery_error(&recovery)),
            Err(error) => return Err(internal_error(error.to_string(), Some(vault_id))),
        };
        let definition = registry_snapshot
            .definition(vault_id)
            .ok_or_else(|| vault_not_found(vault_id))?;
        if !definition.enabled() {
            return Err(vault_disabled(vault_id));
        }
        Ok(definition)
    }

    async fn reconcile_after_commit(&self, snapshot: &VaultRegistrySnapshot) -> Result<(), String> {
        let vaults = self.state.vaults.clone();
        let registry = self.state.vault_registry.clone();
        let vault_work = self.state.vault_work.clone();
        let managed_git = self.state.managed_git.clone();
        let snapshot = snapshot.clone();
        let (mutation_boundary, mutation_safe) = tokio::sync::oneshot::channel();
        let _reconciled = tokio::spawn(async move {
            vaults
                .reconcile_and_reconstruct_and_wait_for_mutation_boundary(
                    &registry,
                    &snapshot,
                    &vault_work,
                    &managed_git,
                    mutation_boundary,
                )
                .await;
        });
        mutation_safe.await.map_err(|_| {
            "Vault reconciliation task ended before its mutation boundary".to_string()
        })?
    }

    fn mutation_response(
        &self,
        snapshot: &VaultRegistrySnapshot,
        vault_id: Option<VaultId>,
    ) -> VaultMutationResponse {
        // One snapshot for both the reported `collection_revision` and the
        // returned Vault's status, so the two can never disagree about which
        // collection state they describe.
        let collection_snapshot = self.state.vaults.snapshot();
        let vault = vault_id.and_then(|vault_id| {
            let definition = snapshot.definition(vault_id)?;
            Some(self.summary(&definition, &collection_snapshot))
        });
        VaultMutationResponse {
            vault,
            registry_revision: snapshot.revision(),
            collection_revision: collection_snapshot.collection_revision,
            retired_checkout: None,
            left_behind: None,
        }
    }

    /// Request an immediate Git turn for `vault_id` after its edit just wrote
    /// new HTTPS credentials (issue #97's reopening finding 3): a prior
    /// authentication failure otherwise sits unretried until the normal
    /// schedule, since `VaultDefinition` equality — which `reconcile()` uses
    /// to decide whether to retain the existing `VaultControlBlock` and skip
    /// its Pending-status Git-turn request — cannot see the credential value
    /// change, only whether a credential is configured at all (`true` both
    /// before and after a Replace-over-Replace).
    ///
    /// [`Self::edit`] is the only call site of
    /// `VaultRegistryStore::edit`/`VaultDefinitionEdit` — both the HTTP route
    /// and the MCP `edit_vault` tool reach it — so this trigger, run once per
    /// successful edit after `reconcile_after_commit` completes, covers every
    /// path that can write `https_credentials`.
    ///
    /// Source-agnostic: both `ManagedGit` and a remote-backed `ExistingGit`
    /// (`PullOnly`/`TwoWay`) Vault are tracked by `ManagedGitScheduler` and
    /// carry a `managed_git_poll_interval`, so both retry through
    /// `managed_git.retry_now`, which self-registers the Vault if it was not
    /// already tracked. `Local` and an `ExistingGit` `LocalHistory` Vault
    /// carry no interval and are skipped — `Local` never accepts credentials
    /// (rejected earlier at commit time) and so never reaches here with
    /// `credentials_replaced` true, and `LocalHistory` has no remote to
    /// retry.
    fn request_git_retry_after_credential_replacement(
        &self,
        snapshot: &VaultRegistrySnapshot,
        vault_id: VaultId,
    ) {
        // A disabled Vault has no scheduler entry, and must not gain one here:
        // `retry_now` self-registers, and disconnect only deactivates entries
        // for Vaults that were active (#325). Enabling it later schedules its
        // Git turn through the ordinary activation path.
        let Some(definition) = snapshot
            .definition(vault_id)
            .filter(VaultDefinition::enabled)
        else {
            return;
        };
        if let Some(poll_interval) = definition.source().managed_git_poll_interval() {
            self.state.managed_git.retry_now(vault_id, poll_interval);
        }
    }
}

/// Why a Vault was not shared, or somebody not taken out of it.
#[derive(Debug)]
pub enum SharingRefused {
    Vault(VaultOperationError),
    /// It is about the person, and [`Refused::told`] has the words.
    Person(Refused),
}

impl From<VaultOperationError> for SharingRefused {
    fn from(error: VaultOperationError) -> Self {
        Self::Vault(error)
    }
}

fn sharing_refused(vault_id: VaultId, refused: Refused) -> SharingRefused {
    match refused {
        Refused::NoVaultAccess(denied) => VaultOperationError::denied(vault_id, denied).into(),
        refused => SharingRefused::Person(refused),
    }
}

/// Make the first admin, who owns every Vault on the list from then on.
pub async fn finish_setup(
    state: &AppState,
    code: String,
    chosen: Credentials,
    caller: Caller,
) -> Result<NewSignIn, Refused> {
    let listed = for_a_first_admin(state);
    state
        .people
        .finish_setup(code, chosen, listed, caller)
        .await
}

/// The Vaults the first admin owns from their setup on, as the list has them by
/// then.
fn for_a_first_admin(state: &AppState) -> impl FnOnce() -> Vec<VaultId> + Send + 'static {
    let listing = state.clone();
    move || {
        let listed = vaults_by_name(&listing).into_iter();
        listed.map(|vault| vault.id).collect()
    }
}

/// Finish a trip to the outside sign-in service, which can be the one that
/// makes the first admin.
pub async fn come_back_from_service(
    state: &AppState,
    cookie: Option<String>,
    came: CameBack,
    actor: Option<Actor>,
    caller: Caller,
) -> Result<Arrived, Refused> {
    let vaults = for_a_first_admin(state);
    let people = &state.people;
    people.come_back(cookie, came, actor, vaults, caller).await
}

/// The code of somebody whose trip there stopped half-way, as above.
pub async fn sign_in_after_service(
    state: &AppState,
    cookie: Option<String>,
    given: CodeAlong,
    caller: Caller,
) -> Result<NewSignIn, Refused> {
    let vaults = for_a_first_admin(state);
    let people = &state.people;
    people
        .sign_in_with_the_code(cookie, given, vaults, caller)
        .await
}

/// Remove a person, which ends every grant they held and leaves the Vaults
/// they owned to the admins.
pub async fn remove_person(
    state: &AppState,
    by: impl Into<Doer>,
    id: String,
    proof: Option<String>,
    caller: Caller,
) -> Result<(), Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let listed = vaults_by_name(&state);
        let removed = (state.people).remove_person(by, id, proof, listed, caller);
        removed.await.inspect(|_| {
            // Their agents' keys ended with them.
            state.tell_agents();
            access_changed_everywhere(&state);
        })
    })
    .await
}

/// Add a person. The groups they start in let them into Vaults, whose owners
/// see them in the list from then on.
pub async fn add_person(
    state: &AppState,
    by: impl Into<Doer>,
    sign_in_name: String,
    groups: Vec<String>,
    caller: Caller,
) -> Result<Added, Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let added = state.people.add_person(by, sign_in_name, groups, caller);
        added.await.inspect(|_| access_changed_everywhere(&state))
    })
    .await
}

/// Rename a person, whom the access lists of open pages name.
pub async fn rename_person(
    state: &AppState,
    by: impl Into<Doer>,
    id: String,
    sign_in_name: String,
    caller: Caller,
) -> Result<(), Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let renamed = state.people.rename(by, id, sign_in_name, caller);
        renamed.await.inspect(|_| access_changed_everywhere(&state))
    })
    .await
}

/// Add a group. It opens nothing yet.
pub async fn add_group(
    state: &AppState,
    by: impl Into<Doer>,
    name: String,
    people: Vec<String>,
    caller: Caller,
) -> Result<AddedGroup, Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let added = state.people.add_group(by, name, people, caller);
        added.await.inspect(|_| access_changed_everywhere(&state))
    })
    .await
}

/// What an admin does to a group that is there, and that changes who reaches a
/// Vault or what its access list says.
pub enum GroupChange {
    Rename(String),
    Remove,
    PutIn(String),
    TakeOut(String),
}

pub async fn change_group(
    state: &AppState,
    by: impl Into<Doer>,
    id: String,
    change: GroupChange,
    caller: Caller,
) -> Result<(), Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let people = &state.people;
        match change {
            GroupChange::Rename(name) => people.rename_group(by, id, name, caller).await,
            GroupChange::Remove => {
                let listed = vaults_by_name(&state);
                people.remove_group(by, id, listed, caller).await
            }
            GroupChange::PutIn(person_id) => people.put_in_group(by, id, person_id, caller).await,
            GroupChange::TakeOut(person_id) => {
                people.take_out_of_group(by, id, person_id, caller).await
            }
        }
        .inspect(|_| access_changed_everywhere(&state))
    })
    .await
}

/// Give or take the admin role, and with it the management of every Vault and
/// every admin key of that person.
pub async fn set_admin(
    state: &AppState,
    actor: &Actor,
    id: String,
    admin: bool,
    proof: Option<String>,
    caller: Caller,
) -> Result<(), Refused> {
    let (state, actor) = (state.clone(), actor.clone());
    to_the_end(async move {
        let set = (state.people).set_admin(&actor, id, admin, proof, caller);
        set.await.inspect(|_| {
            state.tell_agents();
            access_changed_everywhere(&state);
        })
    })
    .await
}

/// Change an agent's key, whose agent looks at its tools again.
pub async fn change_agent_key(
    state: &AppState,
    by: impl Into<Doer>,
    (person_id, key_id): (String, String),
    change: KeyChange,
    proof: Option<String>,
    caller: Caller,
) -> Result<(), Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let people = &state.people;
        let changed = people.change_key(by, person_id, key_id, change, proof, caller);
        changed.await.inspect(|()| state.tell_agents())
    })
    .await
}

/// Cancel an agent's key, or take one that ended off the list.
pub async fn cancel_agent_key(
    state: &AppState,
    by: impl Into<Doer>,
    (person_id, key_id): (String, String),
    caller: Caller,
) -> Result<(), Refused> {
    let (state, by) = (state.clone(), by.into());
    to_the_end(async move {
        let people = &state.people;
        let cancelled = people.cancel_key(by, person_id, key_id, caller);
        cancelled.await.inspect(|()| state.tell_agents())
    })
    .await
}

/// An admin manages every Vault, and any Vault may have been shared with a group
/// or with somebody who is gone, so open pages look at the whole list again.
/// They read the people and the groups with it. A page of somebody who sees no
/// Vault hears of none of this, and shows it when it is opened again.
fn access_changed_everywhere(state: &AppState) {
    let vaults = state.vaults.snapshot().vaults.into_keys().collect();
    state.vaults.notify_access_changed(vaults);
}

/// Every Vault on the list, paused ones included. Empty while the list cannot
/// be read.
fn vaults_by_name(state: &AppState) -> Vec<NamedVault> {
    let Ok(VaultRegistryState::Ready(listed)) = state.vault_registry.load() else {
        return Vec::new();
    };
    listed
        .definitions()
        .map(|definition| NamedVault {
            id: definition.vault_id(),
            name: Some(definition.name().to_string()),
        })
        .collect()
}

/// What one subscriber has heard of the collection. A change to a Vault they do
/// not see sends them nothing.
pub struct CollectionNews {
    vaults: VaultCollectionRuntime,
    access: VaultAccess,
    /// The revision they heard last, and the Vaults they saw then.
    told: Option<(u64, BTreeSet<VaultId>)>,
}

impl CollectionNews {
    /// What to tell them after `event`, if anything. A Vault they saw and no
    /// longer see is news too, once.
    pub fn after(
        &mut self,
        event: &VaultCollectionRevisionEvent,
    ) -> Option<VaultCollectionRevisionEvent> {
        let heard = self.told.as_ref().map(|(revision, _)| *revision);
        let (revision, changed) = match heard {
            Some(heard) => self.vaults.changed_since(heard),
            None => (event.collection_revision, event.vault_ids.clone()),
        };
        let sees: BTreeSet<VaultId> = self
            .vaults
            .snapshot()
            .vaults
            .into_keys()
            .filter(|vault_id| self.access.reach(*vault_id).sees())
            .collect();
        let saw = self.told.replace((revision, sees.clone()));
        let first = saw.is_none();
        let saw = saw.map(|(_, saw)| saw).unwrap_or_default();
        let mut news: BTreeSet<VaultId> = changed
            .into_iter()
            .filter(|vault_id| sees.contains(vault_id) || saw.contains(vault_id))
            .collect();
        if !first {
            news.extend(sees.symmetric_difference(&saw));
        }
        (first || !news.is_empty()).then(|| VaultCollectionRevisionEvent {
            collection_revision: revision,
            vault_ids: news.into_iter().collect(),
            category: event.category,
        })
    }
}

fn schedule_response(
    vault_id: VaultId,
    schedule: ScheduleResult,
) -> Result<VaultScheduleResponse, VaultOperationError> {
    match schedule {
        ScheduleResult::Queued => Ok(VaultScheduleResponse {
            vault_id,
            schedule: "queued".to_string(),
        }),
        ScheduleResult::Coalesced => Ok(VaultScheduleResponse {
            vault_id,
            schedule: "coalesced".to_string(),
        }),
        ScheduleResult::Rejected => Err(vault_unavailable(vault_id)),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::app_state::AppState;
    use crate::cache::SqliteCache;

    /// A minimal `AppState` for exercising Vault collection management
    /// directly (mirrors `mcp/routes.rs`'s own `test_state` shape).
    /// `startup_sqlite` still needs a real (in-memory, so cheap)
    /// `SqliteCache` because the field is not optional; the tests register
    /// whatever Vaults they need through the registry.
    ///
    /// Returns the coordinator's worker too — discarded by most callers, but
    /// a test that needs to drain a queued turn (e.g. the one Vault
    /// activation itself requests) needs direct access to it, since nothing
    /// else in this process consumes the coordinator's queue. Also returns
    /// the backing `TempDir` so it outlives the state.
    ///
    /// Shared with `handlers/vaults.rs`'s adapter tests, which drive the same
    /// composed runtime through the HTTP entry points.
    pub(crate) fn test_state() -> (
        AppState,
        crate::vault_work::VaultWorkWorker,
        tempfile::TempDir,
    ) {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mcp_tools_changed, _) = tokio::sync::broadcast::channel(16);
        let (vault_work, worker) = crate::vault_work::VaultWorkCoordinator::new();
        let registry_path = directory.path().join("state/vaults.json");
        let managed_git = std::sync::Arc::new(crate::git::ManagedGitScheduler::with_state_store(
            vault_work.clone(),
            std::sync::Arc::new(
                crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(&registry_path),
            ),
        ));
        let state = AppState {
            vault_registry: crate::vault_registry::VaultRegistryStore::new(registry_path),
            vaults: crate::vault_runtime::VaultCollectionRuntime::new(),
            vault_work,
            managed_git,
            commit_cooldown: std::sync::Arc::new(crate::git::CommitCooldown::new()),
            startup_sqlite: std::sync::Arc::new(
                SqliteCache::in_memory(384).expect("in-memory cache"),
            ),
            mcp_tools_changed,
            embedder: crate::app_state::test_embedder(),
            runtime_embedder: std::sync::Arc::new(crate::embed::RuntimeEmbedder::new()),
            model_setup: std::sync::Arc::new(crate::model_setup::ModelSetup::new(
                directory.path().join("models"),
            )),
            model_setup_started: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            people: crate::people::PeopleAccess::for_tests(),
            demo_mode: false,
            demo_analytics: None,
            runtime_config: crate::runtime_config::RuntimeConfig::for_tests(),
            startup: crate::startup::StartupTracker::ready(),
            clock: Default::default(),
            transfer_links: Default::default(),
            vault_mount_root: Default::default(),
            instance_versions: Default::default(),
            agent_connections: Default::default(),
            usage_report: Default::default(),
            shutdown: Default::default(),
        };
        (state, worker, directory)
    }
}

/// Which settings of a Vault an edit gave another value, by the names the API
/// has for them. What they are set to stays out: an address or a path is not
/// for the activity record.
fn changed_settings(
    before: &VaultDefinition,
    after: &VaultDefinition,
    credentials_replaced: bool,
) -> Vec<String> {
    let mut names = changed_source_settings(before.source(), after.source());
    let others = [
        (
            "https_credentials",
            credentials_replaced || after.credential_configured() != before.credential_configured(),
        ),
        (
            "exclude_patterns",
            after.exclude_patterns() != before.exclude_patterns(),
        ),
        (
            "archive_folder",
            after.archive_folder() != before.archive_folder(),
        ),
        (
            "commit_identity",
            after.commit_identity() != before.commit_identity(),
        ),
    ];
    let others = others.into_iter().filter(|(_, changed)| *changed);
    names.extend(others.map(|(name, _)| name));
    names.sort_unstable();
    names.into_iter().map(str::to_string).collect()
}

/// What a source says, whichever type it is.
struct SourceSettings<'a> {
    kind: &'static str,
    /// The folder on this server, under the name this type has for it.
    folder: Option<(&'static str, &'a Path)>,
    repository_url: Option<&'a str>,
    branch: Option<&'a str>,
    vault_subdirectory: Option<&'a Path>,
    poll_interval_secs: u64,
}

impl<'a> SourceSettings<'a> {
    fn of(source: &'a VaultSource) -> Self {
        match source {
            VaultSource::Local { path } => Self {
                kind: "local",
                folder: Some(("path", path)),
                repository_url: None,
                branch: None,
                vault_subdirectory: None,
                poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
            },
            VaultSource::ExistingGit {
                repository_path,
                repository_url,
                branch,
                vault_subdirectory,
                mode: _,
                poll_interval_secs,
            } => Self {
                kind: "existing_git",
                folder: Some(("repository_path", repository_path)),
                repository_url: repository_url.as_deref(),
                branch: branch.as_deref(),
                vault_subdirectory: vault_subdirectory.as_deref(),
                poll_interval_secs: *poll_interval_secs,
            },
            VaultSource::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode: _,
                poll_interval_secs,
            } => Self {
                kind: "managed_git",
                folder: None,
                repository_url: Some(repository_url),
                branch: branch.as_deref(),
                vault_subdirectory: vault_subdirectory.as_deref(),
                poll_interval_secs: *poll_interval_secs,
            },
        }
    }

    /// Where the notes are.
    fn notes(&self) -> Option<PathBuf> {
        let (_, folder) = self.folder?;
        Some(match self.vault_subdirectory {
            Some(inside) => folder.join(inside),
            None => folder.to_path_buf(),
        })
    }
}

/// Turning Git on or off names neither a folder whose notes stayed where they
/// were, which only has another field then, nor the schedule while it is the
/// one every Vault starts with.
fn changed_source_settings(before: &VaultSource, after: &VaultSource) -> Vec<&'static str> {
    let (earlier, later) = (SourceSettings::of(before), SourceSettings::of(after));
    let is_same_kind = earlier.kind == later.kind;
    let has_moved = if is_same_kind {
        earlier.folder != later.folder
    } else {
        earlier.notes() != later.notes()
    };
    let folder = later.folder.or(earlier.folder).map(|(name, _)| name);
    let changed = [
        ("type", !is_same_kind),
        (folder.unwrap_or("path"), has_moved),
        (
            "repository_url",
            earlier.repository_url != later.repository_url,
        ),
        ("branch", earlier.branch != later.branch),
        (
            "vault_subdirectory",
            earlier.vault_subdirectory != later.vault_subdirectory,
        ),
        ("mode", before.git_mode() != after.git_mode()),
        (
            "poll_interval_secs",
            earlier.poll_interval_secs != later.poll_interval_secs,
        ),
    ];
    let changed = changed.into_iter().filter(|(_, changed)| *changed);
    changed.map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::test_support::test_state;
    use super::*;
    use crate::vault_registry::VaultGitMode;
    use crate::vault_runtime::VaultChangeCategory;
    use crate::vault_work::VaultWorkError;

    fn managed_git_source(poll_interval_secs: u64) -> VaultSource {
        VaultSource::ManagedGit {
            repository_url: "https://example.test/owner/notes.git".to_string(),
            branch: None,
            vault_subdirectory: None,
            mode: VaultGitMode::PullOnly,
            poll_interval_secs,
        }
    }

    fn existing(folder: &str, inside: Option<&str>, url: Option<&str>, poll: u64) -> VaultSource {
        VaultSource::ExistingGit {
            repository_path: folder.into(),
            repository_url: url.map(str::to_string),
            branch: None,
            vault_subdirectory: inside.map(PathBuf::from),
            mode: match url {
                Some(_) => VaultGitMode::TwoWay,
                None => VaultGitMode::LocalHistory,
            },
            poll_interval_secs: poll,
        }
    }

    #[test]
    fn an_edit_names_what_it_changed_of_the_source_and_nothing_else() {
        const DAILY: u64 = DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS;
        let local = |path: &str| VaultSource::Local { path: path.into() };
        let url = Some("https://example.test/notes.git");
        let kept = existing("/v", None, None, DAILY);
        let synced = existing("/v", None, url, DAILY);
        let inside = existing("/v", Some("notes"), None, DAILY);
        let names = changed_source_settings;

        assert_eq!(names(&synced, &synced.clone()), Vec::<&str>::new());
        assert_eq!(names(&local("/v"), &local("/w")), ["path"]);
        let moved = existing("/w", None, None, DAILY);
        assert_eq!(names(&kept, &moved), ["repository_path"]);
        let elsewhere = existing("/v", None, Some("https://example.test/other.git"), DAILY);
        assert_eq!(names(&synced, &elsewhere), ["repository_url"]);
        let hourly = existing("/v", None, url, 3600);
        assert_eq!(names(&synced, &hourly), ["poll_interval_secs"]);

        // Git on, and off again, with the notes where they were.
        assert_eq!(names(&local("/v"), &kept), ["type", "mode"]);
        assert_eq!(names(&kept, &local("/v")), ["type", "mode"]);
        let off = names(&inside, &local("/v/notes"));
        assert_eq!(off, ["type", "vault_subdirectory", "mode"]);
        // From and to a repository that Hatchdoor downloads.
        let managed = |branch: Option<&str>, inside: Option<&str>, mode| VaultSource::ManagedGit {
            repository_url: "https://example.test/notes.git".to_string(),
            branch: branch.map(str::to_string),
            vault_subdirectory: inside.map(PathBuf::from),
            mode,
            poll_interval_secs: DAILY,
        };
        let two_way = managed(None, None, VaultGitMode::TwoWay);
        let turned = names(
            &two_way,
            &managed(Some("main"), Some("in"), VaultGitMode::PullOnly),
        );
        assert_eq!(turned, ["branch", "vault_subdirectory", "mode"]);
        assert_eq!(names(&synced, &two_way), ["type", "repository_path"]);
        assert_eq!(names(&two_way, &synced), ["type", "repository_path"]);
        let off = names(&two_way, &local("/v"));
        assert_eq!(off, ["type", "path", "repository_url", "mode"]);
        // With a schedule or a folder of its own in the same save.
        let on = names(&local("/v"), &hourly);
        assert_eq!(on, ["type", "repository_url", "mode", "poll_interval_secs"]);
        let on = names(&local("/v"), &moved);
        assert_eq!(on, ["type", "repository_path", "mode"]);
    }

    fn create_request(name: &str, source: VaultSource) -> CreateVaultRequest {
        CreateVaultRequest {
            expected_registry_revision: 0,
            name: name.to_string(),
            enabled: true,
            source: source.into(),
            exclude_patterns: Vec::new(),
            https_credentials: None,
            archive_folder: None,
            commit_identity: None,
        }
    }

    fn ready_snapshot(state: &AppState) -> VaultRegistrySnapshot {
        let VaultRegistryState::Ready(snapshot) =
            state.vault_registry.load().expect("load registry")
        else {
            panic!("registry entered recovery");
        };
        snapshot
    }

    /// ADR-54: the check both `edit` sites call. An unchanged folder is the
    /// same kind of source on the folders as the registry saved them; any
    /// other source must resolve inside the mount, and `new` checks nothing.
    #[test]
    fn the_mount_rule_admits_only_unchanged_folders_outside_the_mount() {
        let (mut state, _worker, directory) = test_state();
        let mount = directory.path().join("mount");
        let outside = directory.path().join("outside");
        let inside = mount.join("inside");
        std::fs::create_dir_all(&inside).expect("inside dir");
        std::fs::create_dir_all(&outside).expect("outside dir");
        state.vault_mount_root = mount.clone();
        let outside = outside.canonicalize().expect("canonical outside");
        let agent =
            VaultCollectionManagement::within_vault_mount(&state, VaultAccess::to_everything());
        let refused = |result: Result<(), VaultOperationError>| {
            assert_eq!(
                result.expect_err("refused").code,
                "vault_path_outside_mount"
            );
        };
        let local = |path: &Path| VaultSource::Local {
            path: path.to_path_buf(),
        };
        let history = |path: &Path| VaultSource::ExistingGit {
            repository_path: path.to_path_buf(),
            repository_url: None,
            branch: None,
            vault_subdirectory: None,
            mode: VaultGitMode::LocalHistory,
            poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
        };

        let saved = local(&outside);
        agent
            .ensure_folder_allowed(&local(&outside), Some(&saved), None)
            .expect("the saved folder, as listed");
        agent
            .ensure_folder_allowed(&local(&outside.join(".")), Some(&saved), None)
            .expect("the saved folder, spelled differently");
        refused(agent.ensure_folder_allowed(&local(&outside), None, None));
        // A plain folder turned into a Local history repository in place
        // would make Hatchdoor create `.git` outside the mount.
        refused(agent.ensure_folder_allowed(&history(&outside), Some(&saved), None));

        // A saved folder inside the mount that became a symlink to the
        // outside is compared as saved, not as it resolves today.
        let swapped = mount.join("swapped");
        std::os::unix::fs::symlink(&outside, &swapped).expect("symlink");
        refused(agent.ensure_folder_allowed(&local(&outside), Some(&local(&swapped)), None));

        agent
            .ensure_folder_allowed(&local(&inside), Some(&saved), None)
            .expect("a move into the mount");
        agent
            .ensure_folder_allowed(&managed_git_source(900), Some(&saved), None)
            .expect("managed Git places its own checkout");
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .ensure_folder_allowed(&local(&outside), None, None)
            .expect("the web app may name any folder");
    }

    #[test]
    fn unreconciled_snapshot_reports_a_retryable_status_error() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("vault");
        std::fs::create_dir_all(&path).expect("vault dir");
        let store = crate::vault_registry::VaultRegistryStore::new(
            directory.path().join("state/vaults.json"),
        );
        let snapshot = store
            .add(
                0,
                NewVaultDefinition {
                    name: "Test".to_string(),
                    enabled: true,
                    source: VaultSource::Local { path },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add vault");
        let definition = snapshot.definitions().next().expect("one definition");
        let fallback = unreconciled_snapshot(&definition);
        assert_eq!(fallback.activation, VaultActivationStatus::Unavailable);
        assert!(
            fallback
                .activation_error
                .as_ref()
                .is_some_and(|error| error.retryable)
        );
    }

    #[test]
    fn https_credentials_patch_keep_round_trips_to_registry_update() {
        let update: crate::vault_registry::HttpsCredentialUpdate =
            HttpsCredentialsPatch::Keep.into();
        assert!(matches!(
            update,
            crate::vault_registry::HttpsCredentialUpdate::Keep
        ));
    }

    /// #109's projection rule, asserted where it now lives: a demo publishes
    /// only enabled Vaults, and withholds everything that describes the
    /// operator's deployment rather than the content. `credential_configured`
    /// survives deliberately (#133 designates it the only credential signal).
    ///
    /// #243 adds the capability block to what the demo rewrites. The Vaults
    /// here are driven into states whose *derived* capabilities disagree with
    /// what a visitor may do — one writable and retryable, one unavailable —
    /// so the demo form is proven to override rather than to coincide.
    #[tokio::test]
    async fn demo_discovery_publishes_only_enabled_vaults_through_the_public_projection() {
        let (mut state, _worker, directory) = test_state();
        let published_path = directory.path().join("published");
        let hidden_path = directory.path().join("hidden");
        let offline_path = directory.path().join("offline");
        let indexing_path = directory.path().join("indexing");
        std::fs::create_dir_all(&published_path).expect("vault dir");
        std::fs::create_dir_all(&hidden_path).expect("vault dir");
        std::fs::create_dir_all(&offline_path).expect("vault dir");
        std::fs::create_dir_all(&indexing_path).expect("vault dir");

        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        core.create(CreateVaultRequest {
            exclude_patterns: vec!["Private/**".to_string()],
            archive_folder: Some("Archive".to_string()),
            commit_identity: Some(VaultCommitIdentity {
                name: "Operator".to_string(),
                email: "operator@example.test".to_string(),
            }),
            ..create_request(
                "Published",
                VaultSource::Local {
                    path: published_path,
                },
            )
        })
        .await
        .expect("create the published Vault");

        let revision = ready_snapshot(&state).revision();
        core.create(CreateVaultRequest {
            expected_registry_revision: revision,
            enabled: false,
            ..create_request("Hidden", VaultSource::Local { path: hidden_path })
        })
        .await
        .expect("create the disabled Vault");

        let revision = ready_snapshot(&state).revision();
        core.create(CreateVaultRequest {
            expected_registry_revision: revision,
            ..create_request("Offline", VaultSource::Local { path: offline_path })
        })
        .await
        .expect("create the unavailable Vault");

        let revision = ready_snapshot(&state).revision();
        core.create(CreateVaultRequest {
            expected_registry_revision: revision,
            ..create_request(
                "Indexing",
                VaultSource::Local {
                    path: indexing_path,
                },
            )
        })
        .await
        .expect("create the indexing Vault");

        // Drive every enabled Vault into a state a real instance reaches, so
        // the capabilities under test are the derived ones rather than the
        // all-false placeholder an unreconciled definition carries.
        let registry_snapshot = ready_snapshot(&state);
        state
            .vaults
            .reconcile(&state.vault_registry, &registry_snapshot);
        let vault_id = |name: &str| {
            registry_snapshot
                .definitions()
                .find(|definition| definition.name() == name)
                .expect("the named definition")
                .vault_id()
        };
        let retryable = |code: &str| VaultRuntimeError {
            code: code.to_string(),
            message: "try again".to_string(),
            retryable: true,
            detail: None,
        };

        let published_runtime = state
            .vaults
            .runtime(vault_id("Published"))
            .expect("the published Vault is live");
        published_runtime
            .set_local_content_status(LocalContentStatus::ReadWrite, None)
            .expect("publish local content");
        // Stale, not Ready: the Vault still answers searches from its last
        // generation while the failed turn stays retryable, which is what
        // makes `retry` derive true next to `mutate`.
        published_runtime
            .set_search_status(VaultSearchStatus::Stale, Some(retryable("index_failed")))
            .expect("publish search status");

        let offline_runtime = state
            .vaults
            .runtime(vault_id("Offline"))
            .expect("the offline Vault is live");
        offline_runtime
            .set_local_content_status(
                LocalContentStatus::Unavailable,
                Some(retryable("vault_path_unreadable")),
            )
            .expect("publish local content");
        offline_runtime
            .set_search_status(VaultSearchStatus::Unavailable, None)
            .expect("publish search status");

        // Browsable while its first index runs: `browse` true, `search` false.
        // The pair that proves the demo form passes these two through rather
        // than pinning the whole block false.
        let indexing_runtime = state
            .vaults
            .runtime(vault_id("Indexing"))
            .expect("the indexing Vault is live");
        indexing_runtime
            .set_local_content_status(LocalContentStatus::ReadWrite, None)
            .expect("publish local content");
        indexing_runtime
            .set_search_status(VaultSearchStatus::Indexing, None)
            .expect("publish search status");
        // Queued behind another Vault's indexing (ADR-35 decision 5).
        indexing_runtime.refresh_index_turn(|| Some(VaultIndexTurn::Waiting));

        let authenticated = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("authenticated discovery");
        assert_eq!(authenticated.vaults.len(), 4);
        assert!(!authenticated.demo_mode);
        fn named<'a>(vaults: &'a [VaultSummary], name: &str) -> &'a VaultSummary {
            vaults
                .iter()
                .find(|vault| vault.name == name)
                .unwrap_or_else(|| panic!("the {name} Vault"))
        }
        let published = named(&authenticated.vaults, "Published");
        assert!(published.source.is_some());
        assert_eq!(published.exclude_patterns, vec!["Private/**".to_string()]);
        // The registry canonicalizes the stored folder, so the projection
        // reports what was committed rather than what was requested.
        assert_eq!(published.archive_folder.as_deref(), Some("Archive/"));
        assert!(published.commit_identity.is_some());
        // The premise of the demo assertions below: an operator sees a Vault
        // that really is writable and really has something to retry.
        assert_eq!(
            published.capabilities,
            VaultCapabilities {
                browse: true,
                search: true,
                mutate: true,
                pull: false,
                push: false,
                retry: true,
                commit: false,
                sync: false,
                publish_recovery: false,
            },
            "the authenticated projection keeps reporting the derived capabilities"
        );
        assert_eq!(
            named(&authenticated.vaults, "Offline").capabilities,
            VaultCapabilities {
                browse: false,
                search: false,
                mutate: false,
                pull: false,
                push: false,
                retry: true,
                commit: false,
                sync: false,
                publish_recovery: false,
            },
            "an unavailable Vault browses nowhere but is worth retrying"
        );
        assert_eq!(
            named(&authenticated.vaults, "Indexing").capabilities,
            VaultCapabilities {
                browse: true,
                search: false,
                mutate: true,
                pull: false,
                push: false,
                retry: false,
                commit: false,
                sync: false,
                publish_recovery: false,
            },
            "a Vault mid-index browses but does not search"
        );
        let waiting = serde_json::to_value(named(&authenticated.vaults, "Indexing"))
            .expect("serialize the waiting Vault");
        assert_eq!(waiting["index_turn"], "waiting");
        let idle = serde_json::to_value(named(&authenticated.vaults, "Published"))
            .expect("serialize the idle Vault");
        assert!(
            idle.get("index_turn").is_none(),
            "a Vault with no indexing queued or running omits index_turn"
        );

        state.demo_mode = true;
        let demo = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("demo discovery");
        assert!(demo.demo_mode);
        assert_eq!(
            demo.vaults.len(),
            3,
            "a demo must not name a Vault it does not serve"
        );
        assert!(
            !demo.vaults.iter().any(|vault| vault.name == "Hidden"),
            "a demo must not name a disabled Vault"
        );
        let published = named(&demo.vaults, "Published");
        assert!(published.source.is_none());
        assert!(published.exclude_patterns.is_empty());
        assert!(published.archive_folder.is_none());
        assert!(published.commit_identity.is_none());
        assert!(published.activation_error.is_none());
        assert!(published.search_error.is_none());
        assert!(published.git_error.is_none());
        assert!(published.watcher_error.is_none());
        assert!(!published.credential_configured);
        // #243: the capability block answers the visitor's question, not the
        // directory's. Every route behind `mutate`, `pull`, `push` and `retry`
        // answers `403 demo_read_only`, so reporting them true names requests
        // that cannot succeed.
        assert_eq!(
            published.capabilities,
            VaultCapabilities {
                browse: true,
                search: true,
                mutate: false,
                pull: false,
                push: false,
                retry: false,
                commit: false,
                sync: false,
                publish_recovery: false,
            },
            "a demo reports what an unauthenticated visitor may do"
        );
        // `local_content` is a status field about the directory and stays as
        // derived, exactly as it already does for a pull-only Git Vault.
        assert_eq!(published.local_content, LocalContentStatus::ReadWrite);
        // `browse` and `search` keep their derived values, because those reads
        // do work on a demo. The mid-index Vault is the discriminating case:
        // it comes back `browse: true, search: false`, so the two are passed
        // through rather than pinned either way, and its derived `mutate: true`
        // is rewritten like every other Vault's.
        assert_eq!(
            named(&demo.vaults, "Indexing").capabilities,
            VaultCapabilities {
                browse: true,
                search: false,
                mutate: false,
                pull: false,
                push: false,
                retry: false,
                commit: false,
                sync: false,
                publish_recovery: false,
            },
            "a demo passes browse and search through untouched"
        );
        assert_eq!(
            named(&demo.vaults, "Indexing").index_turn,
            Some(VaultIndexTurn::Waiting),
            "waiting is status, not deployment detail, so a demo keeps it"
        );
        // Its derived `retry: true` names the one Vault-control route a demo
        // also refuses, so the demo form drops it with the rest.
        assert_eq!(
            named(&demo.vaults, "Offline").capabilities,
            VaultCapabilities::default(),
            "a demo offers no retry for a Vault a visitor cannot retry"
        );
    }

    fn two_way_source(url: &str, vault_subdirectory: Option<&str>) -> VaultSource {
        VaultSource::ManagedGit {
            repository_url: url.to_string(),
            branch: None,
            vault_subdirectory: vault_subdirectory.map(std::path::PathBuf::from),
            mode: VaultGitMode::TwoWay,
            poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
        }
    }

    /// A disabled Two-way managed Vault with a checkout of `url` on disk, the
    /// way a first clone leaves it: one commit, `origin` and the receipt
    /// naming `url`. Returns the Vault and its checkout folder.
    async fn disabled_vault_with_checkout(
        state: &AppState,
        url: &str,
        vault_subdirectory: Option<&str>,
    ) -> (VaultId, std::path::PathBuf) {
        VaultCollectionManagement::new(state, VaultAccess::to_everything())
            .create(CreateVaultRequest {
                enabled: false,
                ..create_request("Remote notes", two_way_source(url, vault_subdirectory))
            })
            .await
            .expect("create the disabled Vault");
        let vault_id = ready_snapshot(state).vault_ids().next().expect("one Vault");
        let vault_directory = state
            .vault_registry
            .path()
            .parent()
            .expect("state directory")
            .join("vaults")
            .join(vault_id.to_string());
        let checkout = vault_directory.join("repository");
        let notes = vault_subdirectory.map_or_else(|| checkout.clone(), |sub| checkout.join(sub));
        std::fs::create_dir_all(&notes).expect("checkout folders");
        let repository = git2::Repository::init(&checkout).expect("checkout repository");
        std::fs::write(notes.join("Home.md"), "# Home\n").expect("note");
        let mut index = repository.index().expect("index");
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .expect("stage");
        let tree = repository
            .find_tree(index.write_tree().expect("tree"))
            .expect("tree");
        let signature = git2::Signature::now("Test", "test@example.test").expect("signature");
        repository
            .commit(Some("HEAD"), &signature, &signature, "first", &tree, &[])
            .expect("commit");
        repository.remote("origin", url).expect("origin");
        let branch = repository
            .head()
            .expect("HEAD")
            .shorthand()
            .expect("branch")
            .to_string();
        std::fs::write(
            vault_directory.join(".hatchdoor-managed-checkout.json"),
            serde_json::json!({
                "repository_url": url,
                "resolved_branch": branch,
                "vault_subdirectory": vault_subdirectory,
            })
            .to_string(),
        )
        .expect("receipt");
        (vault_id, checkout)
    }

    fn identity_edit(revision: u64, source: VaultSource) -> EditVaultRequest {
        EditVaultRequest {
            expected_registry_revision: revision,
            name: "Remote notes".to_string(),
            source: source.into(),
            exclude_patterns: Vec::new(),
            https_credentials: HttpsCredentialsPatch::Keep,
            confirm_identity_change: true,
            archive_folder: None,
            commit_identity: None,
        }
    }

    /// #639: a confirmed URL change on a managed Vault commits the old
    /// checkout's pending note, moves the checkout into the Vault's
    /// `retired-checkouts/` folder and reports it, so the next turn clones
    /// the new remote instead of failing validation for good.
    #[tokio::test]
    async fn a_managed_identity_change_sets_the_old_checkout_aside_and_reports_it() {
        let (state, _worker, _directory) = test_state();
        let (vault_id, checkout) =
            disabled_vault_with_checkout(&state, "https://example.test/owner/old.git", None).await;
        std::fs::write(checkout.join("After.md"), "after\n").expect("note not yet committed");

        let response = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                identity_edit(
                    ready_snapshot(&state).revision(),
                    two_way_source("https://example.test/owner/new.git", None),
                ),
            )
            .await
            .expect("the identity change saves");

        let retired = response
            .retired_checkout
            .expect("the old checkout is reported");
        assert!(retired.committed);
        assert_eq!(
            retired.unpushed_commits, 2,
            "its remote never received either"
        );
        assert!(!checkout.exists(), "the next turn clones afresh");
        let state_directory = state
            .vault_registry
            .path()
            .parent()
            .expect("state directory")
            .canonicalize()
            .expect("canonical state directory");
        let archived = state_directory.join(&retired.archive).join("repository");
        assert!(archived.join("After.md").is_file());
        let archived_repository = git2::Repository::open(&archived).expect("archived repository");
        let head = archived_repository
            .head()
            .expect("HEAD")
            .peel_to_tree()
            .expect("tree");
        assert!(head.get_path(std::path::Path::new("After.md")).is_ok());
        assert!(matches!(
            ready_snapshot(&state)
                .definition(vault_id)
                .expect("definition")
                .source(),
            VaultSource::ManagedGit { repository_url, .. }
                if repository_url == "https://example.test/owner/new.git"
        ));
    }

    /// #639: when the old checkout's notes cannot be committed, the edit is
    /// refused, the definition is unchanged and the checkout stays put.
    #[tokio::test]
    async fn a_managed_identity_change_whose_notes_cannot_be_committed_changes_nothing() {
        let (state, _worker, _directory) = test_state();
        let (vault_id, checkout) = disabled_vault_with_checkout(
            &state,
            "https://example.test/owner/old.git",
            Some("vault"),
        )
        .await;
        // A change outside the Vault folder is one a Vault commit refuses.
        std::fs::write(checkout.join("Outside.md"), "outside\n").expect("outside change");
        let revision = ready_snapshot(&state).revision();

        let refused = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                identity_edit(
                    revision,
                    two_way_source("https://example.test/owner/new.git", Some("vault")),
                ),
            )
            .await
            .expect_err("the edit is refused");

        assert_eq!(refused.code, "checkout_set_aside_failed");
        assert!(refused.message.starts_with("Nothing changed"));
        assert_eq!(ready_snapshot(&state).revision(), revision, "nothing saved");
        assert!(checkout.join("Outside.md").is_file(), "nothing moved");
    }

    /// #802: a repository change made the way Settings makes it (pause,
    /// save, resume) starts the fresh clone as soon as the Vault is back on,
    /// rather than one poll interval after the old remote's last sync, and
    /// the Vault does not claim the old remote's "ready" meanwhile.
    #[tokio::test]
    async fn resuming_after_a_repository_change_clones_at_once() {
        let (state, mut worker, _directory) = test_state();
        let (vault_id, _checkout) =
            disabled_vault_with_checkout(&state, "https://example.test/owner/old.git", None).await;
        let management = VaultCollectionManagement::new(&state, VaultAccess::to_everything());

        // The Vault runs and syncs, which remembers that turn and arms the
        // next one a day away.
        management
            .set_enabled(vault_id, ready_snapshot(&state).revision(), true)
            .await
            .expect("enable");
        // Activation queues an Index turn and the first sync; run both.
        while state.vault_work.has_work(vault_id, VaultWorkKind::Git) {
            worker
                .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
                .await
                .expect("queued work");
        }
        state
            .managed_git
            .record_outcome(vault_id, &Ok(crate::git::ManagedGitOutcome::Synchronized));
        state
            .vaults
            .runtime(vault_id)
            .expect("active runtime")
            .set_git_status(VaultGitStatus::Ready, None)
            .expect("publish ready");
        assert!(!state.vault_work.has_work(vault_id, VaultWorkKind::Git));

        management
            .set_enabled(vault_id, ready_snapshot(&state).revision(), false)
            .await
            .expect("pause");
        management
            .edit(
                vault_id,
                identity_edit(
                    ready_snapshot(&state).revision(),
                    two_way_source("https://example.test/owner/new.git", None),
                ),
            )
            .await
            .expect("the repository change saves");
        management
            .set_enabled(vault_id, ready_snapshot(&state).revision(), true)
            .await
            .expect("resume");

        assert!(
            state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "the fresh clone is requested at once"
        );
        assert!(
            state
                .managed_git
                .next_attempt_for_test(vault_id)
                .expect("tracked")
                <= std::time::Instant::now(),
            "the Git turn is due now, not a poll interval after the old remote's sync"
        );
        assert_eq!(
            state
                .vaults
                .runtime(vault_id)
                .expect("active runtime")
                .snapshot()
                .git,
            VaultGitStatus::Pending,
            "the old remote's ready is not the new one's"
        );
    }

    /// #802: a refused repository change leaves the Vault's remembered sync,
    /// and so its schedule, as it was.
    #[tokio::test]
    async fn a_refused_repository_change_keeps_the_remembered_sync() {
        let (state, _worker, _directory) = test_state();
        let (vault_id, checkout) = disabled_vault_with_checkout(
            &state,
            "https://example.test/owner/old.git",
            Some("vault"),
        )
        .await;
        state
            .managed_git
            .activate(vault_id, std::time::Duration::from_secs(86_400));
        state
            .managed_git
            .record_outcome(vault_id, &Ok(crate::git::ManagedGitOutcome::Synchronized));
        state.managed_git.deactivate(vault_id);
        std::fs::write(checkout.join("Outside.md"), "outside\n").expect("outside change");

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                identity_edit(
                    ready_snapshot(&state).revision(),
                    two_way_source("https://example.test/owner/new.git", Some("vault")),
                ),
            )
            .await
            .expect_err("the edit is refused");

        let store = crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(
            state.vault_registry.path(),
        );
        assert!(
            store.last_git_turn(vault_id).is_some(),
            "the remembered sync survives a refused change"
        );

        // Resuming, as Settings does after a refusal, brings back the old
        // schedule and status rather than a fresh turn.
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .set_enabled(vault_id, ready_snapshot(&state).revision(), true)
            .await
            .expect("resume");
        assert!(!state.vault_work.has_work(vault_id, VaultWorkKind::Git));
        assert!(
            state
                .managed_git
                .next_attempt_for_test(vault_id)
                .expect("tracked")
                > std::time::Instant::now() + std::time::Duration::from_secs(3600),
            "the next sync stays a poll interval after the remembered one"
        );
        assert_eq!(
            state
                .vaults
                .runtime(vault_id)
                .expect("active runtime")
                .snapshot()
                .git,
            VaultGitStatus::Ready
        );
    }

    /// #898: when a pulled commit removed the Vault's folder, another folder
    /// can be saved, which is what the app tells the reader to do.
    #[tokio::test]
    async fn another_folder_can_be_saved_while_the_old_one_is_missing() {
        let (state, _worker, _directory) = test_state();
        let url = "https://example.test/owner/notes.git";
        let (vault_id, checkout) = disabled_vault_with_checkout(&state, url, Some("vault")).await;
        // The commit that removed the folder, as a sync leaves it.
        std::fs::remove_dir_all(checkout.join("vault")).expect("folder gone");
        let repository = git2::Repository::open(&checkout).expect("checkout");
        let mut index = repository.index().expect("index");
        index.clear().expect("empty index");
        index.write().expect("write index");
        let tree = repository
            .find_tree(index.write_tree().expect("tree"))
            .expect("tree");
        let signature = git2::Signature::now("Test", "test@example.test").expect("signature");
        let parent = repository
            .head()
            .and_then(|head| head.peel_to_commit())
            .expect("parent");
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                "removed",
                &tree,
                &[&parent],
            )
            .expect("commit");

        let response = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                identity_edit(
                    ready_snapshot(&state).revision(),
                    two_way_source(url, Some("notes")),
                ),
            )
            .await
            .expect("the new folder saves");

        assert!(
            !response
                .retired_checkout
                .expect("the old checkout is reported")
                .committed
        );
        assert!(!checkout.exists(), "the next turn clones afresh");
    }

    /// #802: an old checkout that no longer validates refuses the change,
    /// moves nothing, and the message names the way out.
    #[tokio::test]
    async fn a_repository_change_over_a_checkout_that_does_not_validate_is_refused() {
        let (state, _worker, _directory) = test_state();
        let (vault_id, checkout) =
            disabled_vault_with_checkout(&state, "https://example.test/owner/old.git", None).await;
        std::fs::write(checkout.join("After.md"), "after\n").expect("pending note");
        let repository = git2::Repository::open(&checkout).expect("checkout");
        let head = repository.head().expect("HEAD").target().expect("commit");
        repository.set_head_detached(head).expect("detach HEAD");
        let revision = ready_snapshot(&state).revision();

        let refused = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                identity_edit(
                    revision,
                    two_way_source("https://example.test/owner/new.git", None),
                ),
            )
            .await
            .expect_err("the edit is refused");

        assert_eq!(refused.code, "checkout_set_aside_failed");
        assert!(refused.message.starts_with("Nothing changed"));
        assert!(
            refused
                .message
                .contains(&format!("vaults/{vault_id}/repository")),
            "the message names the folder to move: {}",
            refused.message
        );
        assert!(
            refused
                .message
                .contains("How to troubleshoot common problems"),
            "the message points to the guide: {}",
            refused.message
        );
        assert_eq!(ready_snapshot(&state).revision(), revision, "nothing saved");
        assert!(checkout.join("After.md").is_file(), "nothing moved");
    }

    /// An edit that keeps the managed source's identity never touches the
    /// checkout.
    #[tokio::test]
    async fn an_ordinary_edit_leaves_the_managed_checkout_alone() {
        let (state, _worker, _directory) = test_state();
        let (vault_id, checkout) =
            disabled_vault_with_checkout(&state, "https://example.test/owner/old.git", None).await;

        let response = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    confirm_identity_change: false,
                    name: "Renamed notes".to_string(),
                    ..identity_edit(
                        ready_snapshot(&state).revision(),
                        two_way_source("https://example.test/owner/old.git", None),
                    )
                },
            )
            .await
            .expect("an ordinary edit saves");

        assert!(response.retired_checkout.is_none());
        assert!(checkout.join("Home.md").is_file());
    }

    /// #325: replacing credentials on a *disabled* remote-backed Vault used to
    /// self-register it with the Git scheduler through `retry_now`, an entry
    /// disconnect never removes because it only deactivates active Vaults.
    #[tokio::test]
    async fn credential_replacement_on_a_disabled_vault_registers_no_git_schedule() {
        let (state, _worker, _directory) = test_state();

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(CreateVaultRequest {
                enabled: false,
                https_credentials: Some(HttpsCredentialsInput {
                    username: Some("git-user".to_string()),
                    token: "old-token".to_string(),
                }),
                ..create_request(
                    "Remote notes",
                    managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
                )
            })
            .await
            .expect("create the disabled Vault");
        let snapshot = ready_snapshot(&state);
        let vault_id = snapshot.vault_ids().next().expect("one Vault");
        assert_eq!(state.managed_git.poll_interval_for_test(vault_id), None);

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    expected_registry_revision: snapshot.revision(),
                    name: "Remote notes".to_string(),
                    source: managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS).into(),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialsPatch::Replace {
                        username: Some("git-user".to_string()),
                        token: "new-token".to_string(),
                    },
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .await
            .expect("replace the disabled Vault's credentials");

        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            None,
            "a disabled Vault must not gain a Git schedule entry"
        );
        assert!(!state.vault_work.has_work(vault_id, VaultWorkKind::Git));
    }

    /// Closes issue #97's reopening finding 3: replacing a Vault's HTTPS
    /// credentials while it sits in an authentication-failure Git status
    /// used to leave it unretried until the normal (non-backoff, "wait for
    /// a configuration change, a manual retry, or a restart") schedule,
    /// because `VaultDefinition`'s `PartialEq` only ever sees
    /// `credential_configured: bool` — `true` both before and after a
    /// Replace-over-Replace — never the actual credential value, so
    /// `reconcile()` retained the same `VaultControlBlock` and never
    /// reached the Git-turn-request logic gated behind a *new* control
    /// block's `Pending` status.
    #[tokio::test]
    async fn credential_replacement_requests_an_immediate_retry_after_an_authentication_failure() {
        let (state, mut worker, _directory) = test_state();

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(CreateVaultRequest {
                https_credentials: Some(HttpsCredentialsInput {
                    username: Some("git-user".to_string()),
                    token: "old-token".to_string(),
                }),
                ..create_request(
                    "Remote notes",
                    managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
                )
            })
            .await
            .expect("create the Vault");
        let snapshot = ready_snapshot(&state);
        let vault_id = snapshot.vault_ids().next().expect("one Vault");

        // Drain the one Git turn Vault activation itself requests (the fresh
        // Vault starts `Pending`) and record it as an authentication
        // failure — exactly what a real turn's outcome publication does,
        // without needing a live network call. This leaves the Vault
        // quiescent (no automatic retry pending) in an authentication-
        // failure Git status, matching the finding's precondition.
        let auth_failure = VaultWorkError::new(
            "managed_git_authentication_failed",
            "bad credentials",
            false,
        );
        let outcome = worker
            .run_next(|_| {
                let auth_failure = auth_failure.clone();
                async move { Err::<(), _>(auth_failure) }
            })
            .await
            .expect("Vault activation's initial Git turn");
        assert_eq!(outcome.request.vault_id(), vault_id);
        state
            .managed_git
            .record_outcome(vault_id, &Err(auth_failure.clone()));
        state
            .vaults
            .runtime(vault_id)
            .expect("active runtime")
            .set_git_status(
                VaultGitStatus::Unavailable,
                Some(VaultRuntimeError {
                    code: auth_failure.code().to_string(),
                    message: auth_failure.message().to_string(),
                    retryable: auth_failure.retryable(),
                    detail: None,
                }),
            )
            .expect("publish authentication-failure status");
        assert!(
            !state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "the Vault must be quiescent before the credential replacement under test"
        );

        // Replace credentials. The redacted definition's `credential_configured`
        // stays `true` before and after, so without this fix nothing would
        // notice the value actually changed.
        let current = ready_snapshot(&state);
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    expected_registry_revision: current.revision(),
                    name: "Remote notes".to_string(),
                    source: managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS).into(),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialsPatch::Replace {
                        username: Some("git-user".to_string()),
                        token: "new-token".to_string(),
                    },
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .await
            .expect("edit the Vault");

        assert!(
            state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "replacing credentials on an authentication-failed Vault must request an immediate retry"
        );
    }

    /// Closes issue #98's reopening finding: replacing an already-configured
    /// credential must still publish a `Definition`-category collection-
    /// revision event, even though `VaultDefinition` equality can't observe
    /// the change and `reconcile()` retains the same `VaultControlBlock`
    /// unchanged (the same blind spot #97's reopening finding 3 fixed for
    /// Git retry scheduling — that fix never touched the revision/event
    /// path SSE consumers rely on).
    #[tokio::test]
    async fn credential_replacement_notifies_definition_change_for_sse_consumers() {
        let (state, _worker, _directory) = test_state();

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(CreateVaultRequest {
                https_credentials: Some(HttpsCredentialsInput {
                    username: Some("git-user".to_string()),
                    token: "old-token".to_string(),
                }),
                ..create_request(
                    "Remote notes",
                    managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
                )
            })
            .await
            .expect("create the Vault");
        let snapshot = ready_snapshot(&state);
        let vault_id = snapshot.vault_ids().next().expect("one Vault");

        let mut revisions = state.vaults.subscribe_revisions();
        let before = revisions.borrow().collection_revision;

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    expected_registry_revision: snapshot.revision(),
                    name: "Remote notes".to_string(),
                    source: managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS).into(),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialsPatch::Replace {
                        username: Some("git-user".to_string()),
                        token: "new-token".to_string(),
                    },
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .await
            .expect("edit the Vault");

        assert!(
            revisions.has_changed().expect("revisions channel open"),
            "a credential-only replacement must still publish a collection-revision event"
        );
        let event = revisions.borrow_and_update().clone();
        assert!(event.collection_revision > before);
        assert_eq!(event.vault_ids, vec![vault_id]);
        assert_eq!(event.category, VaultChangeCategory::Definition);
    }

    /// Closes a Spec-review finding on issue #97's reopening finding 2:
    /// `vault_runtime.rs`'s reconcile loop is the *only* path that pushes an
    /// edited `poll_interval_secs` into the live `ManagedGitScheduler` — a
    /// non-retained (definition-changed) `VaultControlBlock` calls
    /// `managed_git.activate(vault_id, poll_interval)` regardless of Git
    /// status. `managed_task.rs`'s own unit tests (e.g.
    /// `two_vaults_with_different_poll_intervals_get_independent_schedules`,
    /// `reactivating_with_a_changed_interval_updates_it_without_resetting_an_armed_backoff`)
    /// exercise `ManagedGitScheduler::activate` directly, in isolation —
    /// this test instead drives the real edit path (registry `edit()` +
    /// `reconcile_and_reconstruct`) end to end and observes the *running*
    /// scheduler's stored per-Vault state through its `#[cfg(test)]`
    /// accessors, proving: (1) an interval-only edit on an already-active
    /// managed-Git Vault reaches the live scheduler with no restart or
    /// manual reactivation, and (2) doing so leaves an in-progress backoff
    /// untouched — interval update and backoff preservation are two
    /// independent concerns, and this is where that claim is actually
    /// load-bearing (the real edit path), not just at the scheduler-unit
    /// level.
    ///
    /// Also closes a second, independent Spec-review finding on the same
    /// edit path: publishing the Vault's Git status to `Unavailable` (a
    /// real retryable failure) before the edit, and asserting
    /// `VaultWorkCoordinator::has_work` stays `false` afterward, proves the
    /// edit does not *also* force an unwanted immediate real Git turn —
    /// `activation_snapshot` used to reset every non-retained
    /// reconstruction's Git status back to `Pending` unconditionally,
    /// which the active loop treats as "needs an immediate first sync" and
    /// requests a real turn for, silently bypassing whatever backoff
    /// finding 1 had armed. See
    /// `vault_runtime::tests::editing_a_non_identity_field_preserves_the_vaults_actual_prior_git_status`
    /// for the same property proven directly at the `reconcile()` level.
    #[tokio::test]
    async fn editing_only_the_poll_interval_updates_the_live_scheduler_without_disturbing_backoff()
    {
        let (state, mut worker, _directory) = test_state();

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Remote notes",
                managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");

        // Arm an in-progress backoff by draining the initial creation-
        // triggered Git turn as a retryable failure — the same technique
        // the credential-replacement test above uses — so the interval-only
        // edit below has something to prove it does *not* disturb. Also
        // publish the Vault's actual Git status as `Unavailable` (exactly
        // what a real turn's outcome-publication does, alongside
        // `record_outcome`), so the edit below has a genuinely non-`Pending`
        // status to prove it does not silently discard.
        let transient = VaultWorkError::new("managed_git_remote_unreachable", "x", true);
        let outcome = worker
            .run_next(|_| {
                let transient = transient.clone();
                async move { Err::<(), _>(transient) }
            })
            .await
            .expect("Vault activation's initial Git turn");
        assert_eq!(outcome.request.vault_id(), vault_id);
        state
            .managed_git
            .record_outcome(vault_id, &Err(transient.clone()));
        state
            .vaults
            .runtime(vault_id)
            .expect("active runtime")
            .set_git_status(
                VaultGitStatus::Unavailable,
                Some(VaultRuntimeError {
                    code: transient.code().to_string(),
                    message: transient.message().to_string(),
                    retryable: transient.retryable(),
                    detail: None,
                }),
            )
            .expect("publish the real transient Git failure");
        let armed_next_attempt = state
            .managed_git
            .next_attempt_for_test(vault_id)
            .expect("Vault tracked by the scheduler after its first turn");
        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            Some(std::time::Duration::from_secs(
                DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS
            )),
            "the scheduler must start out tracking the Vault's original interval"
        );
        assert!(
            !state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "the Vault must be quiescent (mid-backoff, no queued turn) before the edit under test"
        );

        // Edit only the poll interval: same source identity, same
        // credentials, no confirmation needed.
        let current = ready_snapshot(&state);
        let new_interval_secs = DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS * 2;
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    expected_registry_revision: current.revision(),
                    name: "Remote notes".to_string(),
                    source: managed_git_source(new_interval_secs).into(),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialsPatch::Keep,
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .await
            .expect("edit the Vault");

        // The edit itself took effect: the reloaded definition carries the
        // new interval.
        assert_eq!(
            ready_snapshot(&state)
                .definition(vault_id)
                .and_then(|definition| definition.source().managed_git_poll_interval()),
            Some(std::time::Duration::from_secs(new_interval_secs)),
            "the edit must have actually persisted the new interval"
        );

        // The live scheduler's stored interval reflects the edit — reached
        // purely through reconcile()'s non-retained-definition path, no
        // restart or manual reactivation.
        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            Some(std::time::Duration::from_secs(new_interval_secs)),
            "an interval-only edit must reach the live ManagedGitScheduler"
        );
        // And the in-progress backoff armed above is untouched.
        assert_eq!(
            state.managed_git.next_attempt_for_test(vault_id),
            Some(armed_next_attempt),
            "an interval-only edit must not reset an in-progress backoff"
        );
        // And, the specific coordinator-level effect a forced `Pending`
        // reset would have caused: no immediate real Git turn was queued.
        assert!(
            !state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "a benign interval-only edit must not force an immediate real Git turn \
             while the Vault is mid-backoff from a real transient failure"
        );
    }

    /// #968: a mode changed while the Vault is paused has no control block to
    /// start over, only the remembered sync. A failure must not hold the new
    /// mode's first sync back or be republished as its own; a healthy sync is
    /// as true in either remote mode, so it stays.
    #[tokio::test]
    async fn a_vault_resumed_in_another_mode_syncs_at_once_only_after_a_failure() {
        let failure = || {
            Err(VaultWorkError::new(
                "managed_git_pull_only_local_commits",
                "x",
                false,
            ))
        };
        let passing = || {
            Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "x",
                true,
            ))
        };
        let healthy = || Ok(crate::git::ManagedGitOutcome::UpToDate);
        for (remembered, mode, syncs) in [
            (failure(), VaultGitMode::PullOnly, false),
            (failure(), VaultGitMode::TwoWay, true),
            (passing(), VaultGitMode::PullOnly, true),
            (passing(), VaultGitMode::TwoWay, true),
            (healthy(), VaultGitMode::TwoWay, false),
        ] {
            for paused in [true, false] {
                let (state, _worker, _directory) = test_state();
                let store = std::sync::Arc::new(
                    crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(
                        state.vault_registry.path(),
                    ),
                );
                let state = AppState {
                    managed_git: std::sync::Arc::new(
                        crate::git::ManagedGitScheduler::with_state_store(
                            state.vault_work.clone(),
                            store,
                        ),
                    ),
                    ..state
                };
                let management =
                    VaultCollectionManagement::new(&state, VaultAccess::to_everything());
                management
                    .create(create_request(
                        "Remote notes",
                        managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
                    ))
                    .await
                    .expect("create the Vault");
                let vault_id = ready_snapshot(&state).vault_ids().next().expect("a Vault");
                let runtime = state.vaults.runtime(vault_id).expect("runtime");
                let (git, git_error) = match &remembered {
                    Ok(_) => (VaultGitStatus::Ready, None),
                    Err(error) => (
                        VaultGitStatus::Unavailable,
                        Some(VaultRuntimeError {
                            code: error.code().to_string(),
                            message: error.message().to_string(),
                            retryable: error.retryable(),
                            detail: None,
                        }),
                    ),
                };
                runtime
                    .set_git_status(git, git_error)
                    .expect("publish the last sync");
                // An older healthy sync, which the last one replaces.
                state.managed_git.record_outcome(vault_id, &healthy());
                state.managed_git.record_outcome(vault_id, &remembered);

                // Changed while enabled, then paused and resumed, the Vault
                // must read the same as one changed while it was paused.
                let enable = |enabled| {
                    management.set_enabled(vault_id, ready_snapshot(&state).revision(), enabled)
                };
                if paused {
                    enable(false).await.expect("pause");
                }
                let mut source = managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS);
                if let VaultSource::ManagedGit { mode: edited, .. } = &mut source {
                    *edited = mode;
                }
                management
                    .edit(
                        vault_id,
                        EditVaultRequest {
                            expected_registry_revision: ready_snapshot(&state).revision(),
                            name: "Remote notes".to_string(),
                            source: source.into(),
                            exclude_patterns: Vec::new(),
                            https_credentials: HttpsCredentialsPatch::Keep,
                            confirm_identity_change: false,
                            archive_folder: None,
                            commit_identity: None,
                        },
                    )
                    .await
                    .expect("edit the Vault");
                if !paused {
                    enable(false).await.expect("pause");
                }
                enable(true).await.expect("resume");

                let case = format!("{remembered:?} to {mode:?}, paused: {paused}");
                assert_eq!(
                    state.vault_work.has_work(vault_id, VaultWorkKind::Git),
                    syncs,
                    "{case}"
                );
                let snapshot = state.vaults.runtime(vault_id).expect("runtime").snapshot();
                assert_eq!(snapshot.git == VaultGitStatus::Pending, syncs, "{case}");
                assert_eq!(
                    snapshot.git_error.is_some(),
                    remembered.is_err() && !syncs,
                    "{case}"
                );
            }
        }
    }

    /// Issue #132: sync and retry used to refuse every `ExistingGit` Vault
    /// outright — the control checked `managed_git_poll_interval()`, which
    /// returned `None` for every `ExistingGit` mode. A remote-backed
    /// `ExistingGit` Vault (`PullOnly`/`TwoWay`) is now scheduler-tracked
    /// exactly like `ManagedGit`, so both controls must admit it — this is
    /// the acceptance criterion "`An ExistingGit Vault in PullOnly or TwoWay
    /// ... accepts POST /sync and POST /retry`", mirroring
    /// `vaults_v1_sync_and_retry_require_a_managed_git_source`'s coverage of
    /// the still-refused `Local` case (`src/server.rs`) but for the
    /// newly-admitted source kind.
    #[tokio::test]
    async fn sync_and_retry_admit_an_existing_git_pull_only_vault_and_track_its_schedule() {
        let (state, _worker, directory) = test_state();
        let repository_path = directory.path().join("existing-pull-only-repo");
        std::fs::create_dir_all(&repository_path).expect("create repo directory");
        git2::Repository::init(&repository_path).expect("init git repo");

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Existing checkout",
                VaultSource::ExistingGit {
                    repository_path,
                    repository_url: Some("https://example.test/owner/notes.git".to_string()),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");

        // Activation alone must already have registered the schedule —
        // `reconcile_and_reconstruct`'s activation loop calls
        // `managed_git.activate` for any source with a
        // `managed_git_poll_interval`, generically across source kinds.
        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            Some(std::time::Duration::from_secs(
                DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS
            )),
            "an ExistingGit PullOnly Vault must be tracked by the scheduler on activation"
        );

        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        core.sync(vault_id)
            .expect("manual sync must no longer be refused for an ExistingGit PullOnly Vault");
        core.retry(vault_id)
            .await
            .expect("manual retry must no longer be refused for an ExistingGit PullOnly Vault");
    }

    /// Companion to `sync_and_retry_admit_an_existing_git_pull_only_vault_and_track_its_schedule`:
    /// the other half of "an `ExistingGit` Vault in `LocalHistory` carries no
    /// schedule". It still carries none, because nothing here polls a
    /// remote, but the refusal it used to get has narrowed (#267). A manual control on a
    /// Vault with no remote now admits the one Git operation it does have, a
    /// commit turn, and admits it through the work coordinator rather than
    /// the managed-Git scheduler, which is what keeps "Local history never
    /// contacts a remote" true.
    #[tokio::test]
    async fn sync_and_retry_admit_a_commit_turn_for_an_existing_git_local_history_vault() {
        let (state, _worker, directory) = test_state();
        let repository_path = directory.path().join("local-history-repo");
        std::fs::create_dir_all(&repository_path).expect("create repo directory");
        git2::Repository::init(&repository_path).expect("init git repo");

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Local history checkout",
                VaultSource::ExistingGit {
                    repository_path,
                    repository_url: None,
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::LocalHistory,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");

        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            None,
            "a LocalHistory Vault must never be tracked by the scheduler"
        );

        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        core.sync(vault_id)
            .expect("manual sync admits a commit turn for a Vault with no remote");
        assert!(
            state.vault_work.has_work(vault_id, VaultWorkKind::Commit),
            "the admitted operation is a commit, not a remote sync"
        );
        assert!(
            !state.vault_work.has_work(vault_id, VaultWorkKind::Git),
            "no remote-sync turn is ever requested for a Vault with no remote"
        );
        assert_eq!(
            state.managed_git.poll_interval_for_test(vault_id),
            None,
            "and admitting it still does not put the Vault on a remote schedule"
        );

        core.retry(vault_id)
            .await
            .expect("manual retry admits the same commit turn");
    }

    /// A `Local` Vault has no Git at all, so manual sync still refuses it
    /// outright. Retry does not: it looks at the folder again and asks for an
    /// Index turn (#641), and still never a Git or commit turn.
    #[tokio::test]
    async fn sync_refuses_a_local_vault_and_retry_reprobes_it() {
        let (state, _worker, directory) = test_state();
        let path = directory.path().join("plain-notes");
        std::fs::create_dir_all(&path).expect("vault dir");

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request("Plain notes", VaultSource::Local { path }))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");

        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        assert_eq!(
            core.sync(vault_id).expect_err("sync refused").code,
            "capability_unavailable"
        );
        assert!(
            !state.vault_work.has_work(vault_id, VaultWorkKind::Commit),
            "a refused control queues nothing"
        );
        core.retry(vault_id)
            .await
            .expect("retry re-probes a readable Local Vault");
        assert!(state.vault_work.has_work(vault_id, VaultWorkKind::Index));
        assert!(!state.vault_work.has_work(vault_id, VaultWorkKind::Commit));
        assert!(!state.vault_work.has_work(vault_id, VaultWorkKind::Git));
    }

    /// A Local Vault whose folder was missing at activation: Try again says
    /// why while the folder is still missing, and once it exists, makes the
    /// Vault active with its watcher running and asks for its first Index
    /// turn, with no wait for the next tick (#641).
    #[tokio::test]
    async fn retry_activates_a_local_vault_whose_folder_appeared() {
        let (state, _worker, directory) = test_state();
        let path = directory.path().join("later-notes");
        std::fs::create_dir_all(&path).expect("vault dir");
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Later notes",
                VaultSource::Local { path: path.clone() },
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");
        std::fs::remove_dir_all(&path).expect("the folder goes away");

        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        let refused = core
            .retry(vault_id)
            .await
            .expect_err("folder still missing");
        assert_eq!(refused.code, "vault_unavailable");
        assert!(refused.retryable);
        assert!(
            refused.message.contains("unavailable") && !refused.message.contains("later-notes"),
            "{}",
            refused.message
        );
        let status = state.vaults.runtime(vault_id).expect("runtime").snapshot();
        assert_eq!(status.activation, VaultActivationStatus::Unavailable);
        assert!(status.capabilities.retry);
        assert_eq!(status.watcher, VaultWatcherStatus::Disabled);

        std::fs::create_dir_all(&path).expect("the folder comes back");
        std::fs::write(path.join("Found.md"), "# Found").expect("write note");
        core.retry(vault_id).await.expect("retry finds the folder");
        let status = state.vaults.runtime(vault_id).expect("runtime").snapshot();
        assert_eq!(status.activation, VaultActivationStatus::Active);
        assert_eq!(status.local_content, LocalContentStatus::ReadWrite);
        assert!(status.capabilities.browse);
        assert!(state.vault_work.has_work(vault_id, VaultWorkKind::Index));
    }

    /// Hatchdoor never writes into the operator's folder on its own: a brand
    /// new `Local` Vault pointed at an empty directory stays empty (ADR-40).
    #[tokio::test]
    async fn creating_a_local_vault_on_an_empty_directory_writes_no_files() {
        let (state, _worker, directory) = test_state();
        let path = directory.path().join("fresh-notes");
        std::fs::create_dir_all(&path).expect("vault dir");

        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Fresh notes",
                VaultSource::Local { path: path.clone() },
            ))
            .await
            .expect("create the Vault");

        let entries: Vec<_> = std::fs::read_dir(&path)
            .expect("read the Vault directory")
            .map(|entry| entry.expect("directory entry").file_name())
            .collect();
        assert!(
            entries.is_empty(),
            "creating a Vault must not write into its folder, found {entries:?}"
        );
    }

    /// Closes the observability half of the durable-schedule change: a
    /// managed-Git Vault's summary must say when it last completed a Git turn
    /// and when its next one is due. Without these, the only way to answer
    /// "is this Vault still polling?" is to read the server's logs or stat
    /// the checkout's `FETCH_HEAD` — which is how the gap was found.
    #[tokio::test]
    async fn a_managed_git_vaults_summary_reports_its_last_and_next_git_turn() {
        let (state, _worker, _directory) = test_state();
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Remote notes",
                VaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");
        state
            .managed_git
            .record_outcome(vault_id, &Ok(crate::git::ManagedGitOutcome::UpToDate));

        let listed = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("list the collection");
        let summary = listed
            .vaults
            .iter()
            .find(|summary| summary.vault_id == vault_id)
            .expect("the managed Vault");

        let last_checked_at = summary
            .last_checked_at
            .as_deref()
            .expect("a completed turn must be reported");
        let next_attempt_at = summary
            .next_attempt_at
            .as_deref()
            .expect("a tracked Vault must report its next turn");
        let parse = |raw: &str| {
            chrono::DateTime::parse_from_rfc3339(raw)
                .expect("an RFC 3339 timestamp")
                .timestamp()
        };
        let gap = parse(next_attempt_at) - parse(last_checked_at);
        let configured = i64::try_from(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS).expect("interval");
        assert!(
            (gap - configured).abs() <= 2,
            "the next turn must fall one poll interval after the last one: {last_checked_at} -> {next_attempt_at}"
        );
    }

    /// Shortening a Vault's poll interval must bring its *already armed* next
    /// turn forward, not merely apply to the turn after it. Found in
    /// production: a Vault whose last turn armed a 24h deadline was edited
    /// down to hourly, and then sat for the rest of that 24h without a single
    /// poll, because `activate` updated the stored interval in place and left
    /// the deadline alone. The operator's whole reason for shortening the
    /// interval is the *next* check, so a change they can watch not happening
    /// for a day reads as a broken scheduler.
    ///
    /// Observed through the same `list()` summary the settings page reads,
    /// rather than the scheduler's test accessors, because the gap between
    /// `last_checked_at` and `next_attempt_at` is exactly what an operator
    /// checks after making this edit.
    #[tokio::test]
    async fn shortening_the_poll_interval_brings_the_armed_next_turn_forward() {
        let (state, _worker, _directory) = test_state();
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Remote notes",
                managed_git_source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
            ))
            .await
            .expect("create the Vault");
        let vault_id = ready_snapshot(&state)
            .vault_ids()
            .next()
            .expect("one Vault");
        // One successful turn, arming the long interval the edit below
        // shortens. Without it the Vault is due immediately anyway and the
        // property under test cannot fail.
        state
            .managed_git
            .record_outcome(vault_id, &Ok(crate::git::ManagedGitOutcome::UpToDate));

        let shortened_secs = 3600;
        assert!(
            shortened_secs < DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
            "this test only means anything if the edit shortens the interval"
        );
        let current = ready_snapshot(&state);
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .edit(
                vault_id,
                EditVaultRequest {
                    expected_registry_revision: current.revision(),
                    name: "Remote notes".to_string(),
                    source: managed_git_source(shortened_secs).into(),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialsPatch::Keep,
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .await
            .expect("edit the Vault");

        let listed = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("list the collection");
        let summary = listed
            .vaults
            .iter()
            .find(|summary| summary.vault_id == vault_id)
            .expect("the managed Vault");
        let parse = |raw: &str| {
            chrono::DateTime::parse_from_rfc3339(raw)
                .expect("an RFC 3339 timestamp")
                .timestamp()
        };
        let last_checked_at = summary
            .last_checked_at
            .as_deref()
            .expect("the completed turn must still be reported");
        let next_attempt_at = summary
            .next_attempt_at
            .as_deref()
            .expect("a tracked Vault must report its next turn");
        let gap = parse(next_attempt_at) - parse(last_checked_at);
        let shortened = i64::try_from(shortened_secs).expect("interval");
        assert!(
            (gap - shortened).abs() <= 2,
            "the next turn must fall one *new* interval after the last one, \
             not one old interval: {last_checked_at} -> {next_attempt_at}"
        );
    }

    /// A Vault that has never completed a turn is due *now*, not unscheduled:
    /// `next_attempt_at` is what tells an operator the Vault is waiting on a
    /// check rather than forgotten, so it must be present from the moment the
    /// Vault is tracked. `last_checked_at` is the only one of the pair that
    /// waits for a completed turn.
    #[tokio::test]
    async fn a_managed_git_vault_reports_its_next_turn_before_its_first_one_completes() {
        let (state, _worker, _directory) = test_state();
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Remote notes",
                VaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
            ))
            .await
            .expect("create the Vault");

        let listed = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("list the collection");
        let summary = listed.vaults.first().expect("the managed Vault");
        assert_eq!(
            summary.last_checked_at, None,
            "no turn has completed, so there is nothing to report as checked"
        );
        assert!(
            summary.next_attempt_at.is_some(),
            "a tracked Vault always has a next turn, even before its first one"
        );
    }

    /// A `Local` Vault has no remote to poll, so it carries no schedule to
    /// report — the fields stay absent rather than inventing a turn that
    /// never happens.
    #[tokio::test]
    async fn a_local_vaults_summary_reports_no_git_schedule() {
        let (state, _worker, directory) = test_state();
        let vault_path = directory.path().join("local-notes");
        std::fs::create_dir_all(&vault_path).expect("create the Vault directory");
        VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .create(create_request(
                "Local notes",
                VaultSource::Local { path: vault_path },
            ))
            .await
            .expect("create the Vault");

        let listed = VaultCollectionManagement::new(&state, VaultAccess::to_everything())
            .list()
            .expect("list the collection");
        let summary = listed.vaults.first().expect("the Local Vault");
        assert_eq!(summary.last_checked_at, None);
        assert_eq!(summary.next_attempt_at, None);
    }
}
