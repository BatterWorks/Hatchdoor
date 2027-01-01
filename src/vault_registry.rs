//! Authoritative, revisioned persistence and lifecycle management for Vault definitions.
//!
//! This boundary owns durable identity, tagged source definitions, validation,
//! credential redaction, optimistic lifecycle operations, atomicity, permissions,
//! and recovery behavior. Runtime reconciliation, Git lifecycle, migration, and
//! transport adapters remain outside this module.

use schemars::JsonSchema;
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

mod adding;
mod moving;
mod removed;
mod unfinished;

pub(crate) use adding::{AddUnderWay, AddedBy, FirstContent, MadeFolder};
pub(crate) use moving::{MoveUnderWay, Purpose};
pub(crate) use removed::HeldVault;
pub use removed::RemovedVault;

/// The on-disk `vaults.json` format version.
pub const REGISTRY_SCHEMA_VERSION: u32 = 1;
/// The authoritative Vault collection registry in persistent instance state.
pub const DEFAULT_VAULT_REGISTRY_PATH: &str = "/data/state/vaults.json";

/// Default `poll_interval_secs` for a managed-Git source: 24h, mirroring
/// `git::managed_task::DEFAULT_POLL_INTERVAL`. Kept as an independent
/// constant here rather than imported from `git::managed_task` so this
/// lower-level persistence boundary does not take on a reverse dependency
/// on the Git scheduling boundary that already consumes it (see
/// `docs/architecture/module-map.md`'s "Vault collection registry" versus
/// "Git synchronization" consumer direction) — this is the same tradeoff
/// `BACKOFF_MAX`-mirroring `MIN_MANAGED_GIT_POLL_INTERVAL_SECS` below makes.
pub(crate) const DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// The shortest allowed `poll_interval_secs`: mirrors
/// `git::managed_task::BACKOFF_MAX` (60s). A shorter "normal" schedule than
/// the bound meant to throttle repeated transient failures would make the
/// bound meaningless, and a near-zero interval would turn periodic polling
/// into a busy loop. Applies to both `ManagedGit` and a remote-backed
/// `ExistingGit` (`PullOnly`/`TwoWay`) source — both are scheduled by
/// `ManagedGitScheduler` and share its backoff bound.
const MIN_MANAGED_GIT_POLL_INTERVAL_SECS: u64 = 60;

/// Resolve the registry location from the value of
/// `HATCHDOOR_VAULT_REGISTRY_PATH`. A blank value is treated as unset so an
/// empty `.env` entry cannot silently point the registry at the process
/// working directory.
fn configured_registry_path(configured: Option<&str>) -> PathBuf {
    configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from(DEFAULT_VAULT_REGISTRY_PATH), PathBuf::from)
}

pub(crate) fn default_managed_git_poll_interval_secs() -> u64 {
    DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VaultId([u8; 16]);

impl VaultId {
    pub fn generate() -> Result<Self, VaultIdError> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes).map_err(|error| VaultIdError::Randomness(error.to_string()))?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Ok(Self(bytes))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultIdError {
    InvalidFormat,
    Randomness(String),
}

// Schemas describe the wire form (a canonical UUID string), not the internal
// 16 bytes.
impl JsonSchema for VaultId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "VaultId".into()
    }

    fn json_schema(_generator: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "format": "uuid",
            "description": "Canonical Vault ID."
        })
    }

    fn inline_schema() -> bool {
        true
    }
}

impl fmt::Display for VaultIdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat => formatter.write_str("Vault ID must be a canonical UUID v4"),
            Self::Randomness(error) => write!(formatter, "could not generate Vault ID: {error}"),
        }
    }
}

impl std::error::Error for VaultIdError {}

impl fmt::Display for VaultId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0;
        write!(
            formatter,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[4],
            bytes[5],
            bytes[6],
            bytes[7],
            bytes[8],
            bytes[9],
            bytes[10],
            bytes[11],
            bytes[12],
            bytes[13],
            bytes[14],
            bytes[15]
        )
    }
}

impl FromStr for VaultId {
    type Err = VaultIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != 36
            || !value.is_ascii()
            || [8, 13, 18, 23]
                .into_iter()
                .any(|index| value.as_bytes()[index] != b'-')
        {
            return Err(VaultIdError::InvalidFormat);
        }

        let mut bytes = [0_u8; 16];
        let mut output = 0;
        let encoded = value.as_bytes();
        let mut input = 0;
        while input < encoded.len() {
            if matches!(input, 8 | 13 | 18 | 23) {
                input += 1;
                continue;
            }
            let high = decode_hex(encoded[input]).ok_or(VaultIdError::InvalidFormat)?;
            let low = decode_hex(encoded[input + 1]).ok_or(VaultIdError::InvalidFormat)?;
            bytes[output] = (high << 4) | low;
            input += 2;
            output += 1;
        }

        if bytes[6] >> 4 != 4 || bytes[8] >> 6 != 2 {
            return Err(VaultIdError::InvalidFormat);
        }
        Ok(Self(bytes))
    }
}

impl Serialize for VaultId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for VaultId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(D::Error::custom)
    }
}

fn decode_hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum VaultSource {
    Local {
        path: PathBuf,
    },
    ExistingGit {
        repository_path: PathBuf,
        repository_url: Option<String>,
        branch: Option<String>,
        vault_subdirectory: Option<PathBuf>,
        mode: VaultGitMode,
        /// How often `ManagedGitScheduler` polls this Vault's remote absent
        /// a manual Sync/Retry or a backoff-triggering transient failure.
        /// Meaningless for `LocalHistory` (no remote to poll), but always
        /// present so a mode change to `PullOnly`/`TwoWay` needs no separate
        /// migration. Defaulted on deserialization so an on-disk registry
        /// written before this field existed keeps loading under the same
        /// `REGISTRY_SCHEMA_VERSION` (see `default_managed_git_poll_interval_secs`).
        #[serde(default = "default_managed_git_poll_interval_secs")]
        poll_interval_secs: u64,
    },
    ManagedGit {
        repository_url: String,
        branch: Option<String>,
        vault_subdirectory: Option<PathBuf>,
        mode: VaultGitMode,
        /// How often `ManagedGitScheduler` polls this Vault's remote absent
        /// a manual Sync/Retry or a backoff-triggering transient failure.
        /// Defaulted on deserialization so an on-disk registry written before
        /// this field existed keeps loading under the same
        /// `REGISTRY_SCHEMA_VERSION` (see `default_managed_git_poll_interval_secs`).
        #[serde(default = "default_managed_git_poll_interval_secs")]
        poll_interval_secs: u64,
    },
}

impl fmt::Debug for VaultSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local { path } => formatter.debug_struct("Local").field("path", path).finish(),
            Self::ExistingGit {
                repository_path,
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => formatter
                .debug_struct("ExistingGit")
                .field("repository_path", repository_path)
                .field(
                    "repository_url",
                    &repository_url.as_ref().map(|_| "[REDACTED]"),
                )
                .field("branch", branch)
                .field("vault_subdirectory", vault_subdirectory)
                .field("mode", mode)
                .field("poll_interval_secs", poll_interval_secs)
                .finish(),
            Self::ManagedGit {
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
                ..
            } => formatter
                .debug_struct("ManagedGit")
                .field("repository_url", &"[REDACTED]")
                .field("branch", branch)
                .field("vault_subdirectory", vault_subdirectory)
                .field("mode", mode)
                .field("poll_interval_secs", poll_interval_secs)
                .finish(),
        }
    }
}

impl VaultSource {
    /// The configured poll interval for a remote-backed, scheduler-tracked
    /// source, or `None` for any other source kind. `Local` never polls.
    /// `ExistingGit` polls only in `PullOnly`/`TwoWay` mode — `LocalHistory`
    /// has no remote and is never registered with `ManagedGitScheduler` (see
    /// `git::managed_task`'s module doc).
    pub fn managed_git_poll_interval(&self) -> Option<Duration> {
        match self {
            Self::ManagedGit {
                poll_interval_secs, ..
            } => Some(Duration::from_secs(*poll_interval_secs)),
            Self::ExistingGit {
                mode: VaultGitMode::PullOnly | VaultGitMode::TwoWay,
                poll_interval_secs,
                ..
            } => Some(Duration::from_secs(*poll_interval_secs)),
            Self::Local { .. }
            | Self::ExistingGit {
                mode: VaultGitMode::LocalHistory,
                ..
            } => None,
        }
    }

    /// How this source uses Git, or `None` for a plain folder.
    pub fn git_mode(&self) -> Option<VaultGitMode> {
        match self {
            Self::Local { .. } => None,
            Self::ExistingGit { mode, .. } | Self::ManagedGit { mode, .. } => Some(*mode),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VaultGitMode {
    LocalHistory,
    PullOnly,
    TwoWay,
}

/// Username handed to `git2::Cred::userpass_plaintext` when a caller supplies
/// a token without a username. `git2` requires a non-empty username argument,
/// but HTTPS token authentication providers (GitHub, GitLab, Gitea, and
/// others) accept any non-empty value paired with the token as the password,
/// so the management UI and MCP callers no longer need to invent one.
pub const HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER: &str = "x-access-token";

#[derive(Clone, PartialEq, Eq)]
pub struct HttpsCredentials {
    pub username: String,
    pub token: String,
}

/// A Vault's own commit author identity, overriding the server-wide
/// `HATCHDOOR_GIT_AUTHOR_NAME`/`HATCHDOOR_GIT_AUTHOR_EMAIL` settings for every
/// commit the managed sync makes on its behalf. Not a secret: unlike
/// [`HttpsCredentials`], it is safe to read back and log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VaultCommitIdentity {
    pub name: String,
    pub email: String,
}

impl fmt::Debug for HttpsCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpsCredentials")
            .field("username", &"[REDACTED]")
            .field("token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredHttpsCredentials {
    username: String,
    token: String,
}

impl fmt::Debug for StoredHttpsCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StoredHttpsCredentials")
            .field("username", &"[REDACTED]")
            .field("token", &"[REDACTED]")
            .finish()
    }
}

impl From<HttpsCredentials> for StoredHttpsCredentials {
    fn from(credentials: HttpsCredentials) -> Self {
        Self {
            username: credentials.username,
            token: credentials.token,
        }
    }
}

impl From<StoredHttpsCredentials> for HttpsCredentials {
    fn from(credentials: StoredHttpsCredentials) -> Self {
        Self {
            username: credentials.username,
            token: credentials.token,
        }
    }
}

pub struct NewVaultDefinition {
    pub name: String,
    pub enabled: bool,
    pub source: VaultSource,
    pub exclude_patterns: Vec<String>,
    pub https_credentials: Option<HttpsCredentials>,
    /// Absent by default: the server-wide `HATCHDOOR_ARCHIVE_PREFIX` applies.
    pub archive_folder: Option<String>,
    /// Absent by default: the server-wide author identity applies.
    pub commit_identity: Option<VaultCommitIdentity>,
}

#[derive(Debug)]
pub enum HttpsCredentialUpdate {
    Keep,
    Remove,
    Replace(HttpsCredentials),
}

pub struct VaultDefinitionEdit {
    pub name: String,
    pub source: VaultSource,
    pub exclude_patterns: Vec<String>,
    pub https_credentials: HttpsCredentialUpdate,
    pub confirm_identity_change: bool,
    /// Absent means the server-wide `HATCHDOOR_ARCHIVE_PREFIX` applies.
    pub archive_folder: Option<String>,
    /// Absent means the server-wide author identity applies.
    pub commit_identity: Option<VaultCommitIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultDefinition {
    vault_id: VaultId,
    name: String,
    enabled: bool,
    source: VaultSource,
    exclude_patterns: Vec<String>,
    credential_configured: bool,
    archive_folder: Option<String>,
    commit_identity: Option<VaultCommitIdentity>,
}

impl VaultDefinition {
    pub fn vault_id(&self) -> VaultId {
        self.vault_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn source(&self) -> &VaultSource {
        &self.source
    }

    /// Whether it is on and syncs both ways, so that Hatchdoor pushes to its
    /// Git server.
    pub fn writes_to_git_server(&self) -> bool {
        let mode = match &self.source {
            VaultSource::ExistingGit { mode, .. } | VaultSource::ManagedGit { mode, .. } => {
                Some(*mode)
            }
            VaultSource::Local { .. } => None,
        };
        self.enabled && mode == Some(VaultGitMode::TwoWay)
    }

    pub fn exclude_patterns(&self) -> &[String] {
        &self.exclude_patterns
    }

    pub fn credential_configured(&self) -> bool {
        self.credential_configured
    }

    /// This Vault's own archive folder, normalized with a single trailing
    /// slash (e.g. `"Archive/"`). Absent means the server-wide
    /// `HATCHDOOR_ARCHIVE_PREFIX` applies.
    pub fn archive_folder(&self) -> Option<&str> {
        self.archive_folder.as_deref()
    }

    /// This Vault's own commit author identity. Absent means the server-wide
    /// `HATCHDOOR_GIT_AUTHOR_NAME`/`HATCHDOOR_GIT_AUTHOR_EMAIL` settings apply.
    pub fn commit_identity(&self) -> Option<&VaultCommitIdentity> {
        self.commit_identity.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultRecord {
    name: String,
    enabled: bool,
    source: VaultSource,
    exclude_patterns: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    https_credentials: Option<StoredHttpsCredentials>,
    /// Defaulted on deserialization so an on-disk registry written before
    /// this field existed keeps loading under the same
    /// `REGISTRY_SCHEMA_VERSION`, mirroring `VaultSource::ManagedGit`'s
    /// `poll_interval_secs` precedent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archive_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit_identity: Option<VaultCommitIdentity>,
}

impl VaultRecord {
    fn redacted(&self, vault_id: VaultId) -> VaultDefinition {
        VaultDefinition {
            vault_id,
            name: self.name.clone(),
            enabled: self.enabled,
            source: self.source.clone(),
            exclude_patterns: self.exclude_patterns.clone(),
            credential_configured: self.https_credentials.is_some(),
            archive_folder: self.archive_folder.clone(),
            commit_identity: self.commit_identity.clone(),
        }
    }

    #[cfg(test)]
    fn empty(vault_id: VaultId) -> Self {
        Self {
            name: format!("Test Vault {vault_id}"),
            enabled: true,
            source: VaultSource::Local {
                path: PathBuf::from("/tmp/test-vault").join(vault_id.to_string()),
            },
            exclude_patterns: Vec::new(),
            https_credentials: None,
            archive_folder: None,
            commit_identity: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultRegistrySnapshot {
    schema_version: u32,
    revision: u64,
    vaults: BTreeMap<VaultId, VaultRecord>,
}

impl VaultRegistrySnapshot {
    fn empty() -> Self {
        Self {
            schema_version: REGISTRY_SCHEMA_VERSION,
            revision: 0,
            vaults: BTreeMap::new(),
        }
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The empty list of [`VaultRegistryStore::initialize_empty`], with no change
    /// since.
    pub(crate) fn is_untouched(&self) -> bool {
        self.vaults.is_empty() && self.revision == 1
    }

    pub fn vault_ids(&self) -> impl ExactSizeIterator<Item = VaultId> + '_ {
        self.vaults.keys().copied()
    }

    pub fn definitions(&self) -> impl Iterator<Item = VaultDefinition> + '_ {
        self.vaults
            .iter()
            .map(|(vault_id, record)| record.redacted(*vault_id))
    }

    /// Plaintext credentials for one Vault, for internal Git authentication
    /// only. An absent Vault is indistinguishable from one with no configured
    /// credentials. Never expose this beyond a trusted internal caller: the
    /// redacted `VaultDefinition` projection is the only credential-adjacent
    /// view external surfaces may see.
    pub(crate) fn https_credentials(&self, vault_id: VaultId) -> Option<HttpsCredentials> {
        self.vaults
            .get(&vault_id)?
            .https_credentials
            .clone()
            .map(HttpsCredentials::from)
    }

    pub fn definition(&self, vault_id: VaultId) -> Option<VaultDefinition> {
        self.vaults
            .get(&vault_id)
            .map(|record| record.redacted(vault_id))
    }
}

/// How a refused Vault folder relates to the registered Vault it collides
/// with, read from the refused folder's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultPathRelation {
    Same,
    Inside,
    Contains,
}

/// The registered Vault a refused folder collides with. It carries that
/// Vault's name and never its folder: the refusal's message reaches every
/// surface, and another Vault's path is not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultPathOverlap {
    name: String,
    enabled: bool,
    relation: VaultPathRelation,
    /// Further colliding Vaults beyond the named one.
    others: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultDefinitionError {
    InvalidName,
    InvalidExclusionPattern,
    InvalidArchiveFolder,
    InvalidCommitIdentity,
    DuplicateName,
    PathOverlap(VaultPathOverlap),
    VaultNotFound,
    IdentityChangeRequiresDisabled,
    IdentityChangeRequiresConfirmation,
    /// The folder of the Vault is being moved or deleted right now.
    FolderOnTheMove,
    InvalidSource(String),
}

impl fmt::Display for VaultDefinitionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName => formatter.write_str("Vault name must be non-empty"),
            Self::InvalidExclusionPattern => {
                formatter.write_str("Vault exclusion patterns must not contain control characters")
            }
            Self::InvalidArchiveFolder => {
                formatter.write_str("Vault archive folder must be a non-empty relative path")
            }
            Self::InvalidCommitIdentity => formatter.write_str(
                "Vault commit identity must supply a non-empty name and email together",
            ),
            Self::DuplicateName => {
                formatter.write_str("Vault name is already used by another definition")
            }
            Self::PathOverlap(overlap) => {
                let vault = if overlap.enabled {
                    "Vault"
                } else {
                    "disabled Vault"
                };
                let (relation, remedy) = match overlap.relation {
                    VaultPathRelation::Same => ("is already", "choose another folder"),
                    VaultPathRelation::Inside => ("is inside", "choose a folder outside it"),
                    VaultPathRelation::Contains => {
                        ("contains", "choose a folder with no Vault in it")
                    }
                };
                write!(
                    formatter,
                    "This folder {relation} the {vault} \"{}\"",
                    overlap.name
                )?;
                match overlap.others {
                    0 => {}
                    1 => formatter.write_str(" and 1 other Vault")?,
                    others => write!(formatter, " and {others} other Vaults")?,
                }
                write!(
                    formatter,
                    ". Two Vaults cannot share notes, so {remedy}."
                )
            }
            Self::VaultNotFound => formatter.write_str("Vault definition was not found"),
            Self::IdentityChangeRequiresDisabled => formatter.write_str(
                "Vault source, repository, branch, subdirectory, or location may change only while disabled",
            ),
            Self::IdentityChangeRequiresConfirmation => formatter.write_str(
                "Vault identity-bearing changes require explicit confirmation that it is the same logical Vault",
            ),
            Self::FolderOnTheMove => formatter.write_str(
                "The folder of this Vault is being moved or deleted right now. Try again when that is done",
            ),
            Self::InvalidSource(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for VaultDefinitionError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultRegistryRecoveryKind {
    Corrupt,
    UnsupportedSchema { found: u64, supported: u32 },
    FutureSchema { found: u64, supported: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultRegistryRecovery {
    kind: VaultRegistryRecoveryKind,
    message: String,
}

impl VaultRegistryRecovery {
    pub fn kind(&self) -> VaultRegistryRecoveryKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultRegistryState {
    Ready(VaultRegistrySnapshot),
    Recovery(VaultRegistryRecovery),
}

/// An edit [`VaultRegistryStore::edit_prepared`] has validated and is about
/// to save: the source it replaces, and whether the edit changes the Vault's
/// source identity.
pub struct PendingEdit<'a> {
    pub previous: &'a VaultSource,
    /// The source as it is about to be saved.
    pub next: &'a VaultSource,
    /// The commit identity the Vault had before this edit, for work committed
    /// under its old definition.
    pub previous_commit_identity: Option<&'a VaultCommitIdentity>,
    pub identity_changed: bool,
    registry: &'a VaultRegistryStore,
}

impl PendingEdit<'_> {
    /// [`VaultRegistryStore::note_move`] for the edit itself, which has the
    /// write lock already.
    pub(crate) fn note_move(
        &self,
        vault_id: VaultId,
        under_way: MoveUnderWay,
    ) -> Result<(), VaultRegistryError> {
        self.registry.note_move_unlocked(vault_id, under_way)
    }
}

/// Why [`VaultRegistryStore::edit_prepared`] saved nothing: the registry
/// refused the edit, or the caller's preparation step did.
#[derive(Debug)]
pub enum PreparedEditError<E> {
    Registry(VaultRegistryError),
    Prepare(E),
}

impl<E> From<VaultRegistryError> for PreparedEditError<E> {
    fn from(error: VaultRegistryError) -> Self {
        Self::Registry(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultRegistryError {
    RevisionConflict { expected: u64, actual: u64 },
    RecoveryRequired,
    RevisionExhausted,
    LockPoisoned,
    InvalidDefinition(VaultDefinitionError),
    Storage(String),
}

impl fmt::Display for VaultRegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RevisionConflict { expected, actual } => write!(
                formatter,
                "Vault registry revision conflict: expected {expected}, current {actual}"
            ),
            Self::RecoveryRequired => {
                formatter.write_str("Vault registry requires recovery and will not be overwritten")
            }
            Self::RevisionExhausted => formatter.write_str("Vault registry revision is exhausted"),
            Self::LockPoisoned => formatter.write_str("Vault registry write lock was poisoned"),
            Self::InvalidDefinition(error) => error.fmt(formatter),
            Self::Storage(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for VaultRegistryError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredVaultRegistry {
    schema_version: u32,
    revision: u64,
    vaults: BTreeMap<VaultId, VaultRecord>,
}

#[derive(Clone)]
pub struct VaultRegistryStore {
    path: PathBuf,
    write_lock: Arc<Mutex<()>>,
    /// The Vaults whose folder is being moved or deleted (see [`HeldVault`]).
    held: removed::Held,
    /// Instance-owned directories no user-supplied Vault root may contain or
    /// sit inside, beyond this store's own state directory (which is always
    /// fenced): the cache and settings directories runtime composition names.
    reserved_directories: Arc<[PathBuf]>,
}

impl VaultRegistryStore {
    /// The container layout owns `/data`, but a bare `cargo run` on a
    /// developer host has no writable `/data`. `configured`, the value of
    /// `HATCHDOOR_VAULT_REGISTRY_PATH`, relocates the registry so local dev
    /// can exercise the Vault collection; unset (the deployed case) keeps
    /// `DEFAULT_VAULT_REGISTRY_PATH`.
    pub fn at_configured_path(configured: Option<&str>) -> Self {
        Self::new(configured_registry_path(configured))
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            write_lock: write_lock_for(&path),
            path,
            held: Arc::default(),
            reserved_directories: Arc::from(Vec::new()),
        }
    }

    /// Fence further instance-owned directories off user-supplied Vault
    /// roots, alongside the registry's own state directory. A Vault whose
    /// root contained (or sat inside) one of them would expose instance files
    /// such as the registry's plaintext credentials through the attachment
    /// read and write paths.
    pub fn with_reserved_directories(
        mut self,
        directories: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        self.reserved_directories = directories.into_iter().collect();
        self
    }

    pub fn load(&self) -> Result<VaultRegistryState, VaultRegistryError> {
        self.load_unlocked()
    }

    /// Remove the temporary registry copies an interrupted [`Self::persist`]
    /// left beside the registry, returning how many it removed. Each one is a
    /// full copy of the registry, HTTPS Git credentials included, that would
    /// otherwise outlive a credential rotation or a disconnect (#640). Called
    /// once at startup, before the registry is loaded, when no write of this
    /// process can be in flight. Only names [`temporary_path`] produces are
    /// touched.
    pub fn remove_stale_temporary_files(&self) -> usize {
        let Some(file_name) = self.path.file_name().and_then(|name| name.to_str()) else {
            return 0;
        };
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let entries = match fs::read_dir(parent) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return 0,
            Err(error) => {
                tracing::warn!(
                    directory = %parent.display(),
                    %error,
                    "could not look for stale temporary Vault registry files"
                );
                return 0;
            }
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let ours = [
                file_name,
                removed::REMOVED_FILE,
                moving::MOVING_FILE,
                adding::ADDING_FILE,
            ];
            if !ours
                .iter()
                .any(|written| is_temporary_registry_name(name, written))
            {
                continue;
            }
            let path = entry.path();
            match fs::remove_file(&path) {
                Ok(()) => {
                    removed += 1;
                    tracing::warn!(
                        path = %path.display(),
                        "removed a temporary Vault registry file an interrupted write left behind"
                    );
                }
                Err(error) => tracing::warn!(
                    path = %path.display(),
                    %error,
                    "could not remove a stale temporary Vault registry file"
                ),
            }
        }
        removed
    }

    /// Persist an intentionally empty registry: what a start with no registry
    /// writes (ADR-40).
    pub fn initialize_empty(
        &self,
        expected_revision: u64,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.commit(expected_revision, std::iter::empty())
    }

    pub fn add(
        &self,
        expected_revision: u64,
        definition: NewVaultDefinition,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.add_as(Self::new_vault_id()?, expected_revision, definition)
    }

    pub(crate) fn new_vault_id() -> Result<VaultId, VaultRegistryError> {
        VaultId::generate().map_err(|error| {
            VaultRegistryError::Storage(format!("could not generate Vault ID: {error}"))
        })
    }

    /// [`Self::add`] with an ID from [`Self::new_vault_id`], for whoever has to
    /// know it before the Vault is on the list.
    pub(crate) fn add_as(
        &self,
        vault_id: VaultId,
        expected_revision: u64,
        definition: NewVaultDefinition,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let VaultRegistryState::Ready(current) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired);
        };
        if current.vaults.contains_key(&vault_id) {
            return Err(VaultRegistryError::Storage(
                "the ID of a new Vault is in use".to_string(),
            ));
        }
        let name = normalize_vault_name(definition.name)?;
        ensure_free_name(&current.vaults, None, &name)?;
        refuse_a_git_folder(&definition.source)?;
        let source = normalize_source(definition.source)?;
        // Again, now that no link hides it.
        refuse_a_git_folder(&source)?;
        self.ensure_outside_instance_state(&source)?;
        let vault_path = canonical_or_normalized(&self.source_vault_path(vault_id, &source));
        self.ensure_no_path_overlap(&current.vaults, vault_id, &vault_path)?;
        let exclude_patterns = normalize_exclude_patterns(definition.exclude_patterns)?;
        let mut vaults = current.vaults;
        let https_credentials = normalize_credentials(&source, definition.https_credentials)?;
        let archive_folder = normalize_archive_folder(definition.archive_folder)?;
        let commit_identity = normalize_commit_identity(definition.commit_identity)?;
        vaults.insert(
            vault_id,
            VaultRecord {
                name,
                enabled: definition.enabled,
                source,
                exclude_patterns,
                https_credentials,
                archive_folder,
                commit_identity,
            },
        );
        let local_history = source_of(&vaults, vault_id);
        self.commit_with_local_history(expected_revision, vaults, &local_history)
    }

    /// Refuse `vault_path` when it equals, sits inside, or contains the folder
    /// of any registered Vault other than `vault_id` itself. Of several
    /// colliding Vaults the refusal names the first by name, so one collection
    /// always produces the same sentence, and counts the rest.
    fn ensure_no_path_overlap(
        &self,
        vaults: &BTreeMap<VaultId, VaultRecord>,
        vault_id: VaultId,
        vault_path: &Path,
    ) -> Result<(), VaultRegistryError> {
        let mut colliding = vaults
            .iter()
            .filter(|(other_id, _)| **other_id != vault_id)
            .filter_map(|(other_id, record)| {
                let other_path =
                    canonical_or_normalized(&self.source_vault_path(*other_id, &record.source));
                path_relation(vault_path, &other_path).map(|relation| (record, relation))
            })
            .collect::<Vec<_>>();
        colliding.sort_by_key(|(record, _)| (vault_name_key(&record.name), record.name.clone()));
        let Some((record, relation)) = colliding.first() else {
            return Ok(());
        };
        Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::PathOverlap(VaultPathOverlap {
                name: record.name.clone(),
                enabled: record.enabled,
                relation: *relation,
                others: colliding.len() - 1,
            }),
        ))
    }

    pub fn edit(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        edit: VaultDefinitionEdit,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.edit_prepared(expected_revision, vault_id, edit, |_| {
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(|error| match error {
            PreparedEditError::Registry(error) => error,
            PreparedEditError::Prepare(never) => match never {},
        })
    }

    /// [`Self::edit`], with `prepare` run once the edit has passed every
    /// check and just before it is saved. A refusal from `prepare` saves
    /// nothing. Vault collection management uses it to set a managed
    /// checkout aside before its identity changes, so a checkout whose work
    /// cannot be committed keeps the definition it belongs to (#639).
    pub fn edit_prepared<E>(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        edit: VaultDefinitionEdit,
        prepare: impl FnOnce(PendingEdit<'_>) -> Result<(), E>,
    ) -> Result<VaultRegistrySnapshot, PreparedEditError<E>> {
        self.edit_checked(expected_revision, vault_id, edit, normalize_source, prepare)
    }

    /// [`Self::edit_prepared`] for a clone Hatchdoor made in a home folder,
    /// when the edit makes it one of another repository. `prepare` puts what
    /// the Vault will be on in place of the old clone, so nothing on disk can
    /// be asked about it before.
    pub(crate) fn edit_replacing_clone<E>(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        edit: VaultDefinitionEdit,
        prepare: impl FnOnce(PendingEdit<'_>) -> Result<(), E>,
    ) -> Result<VaultRegistrySnapshot, PreparedEditError<E>> {
        self.edit_checked(
            expected_revision,
            vault_id,
            edit,
            normalize_structural_source,
            prepare,
        )
    }

    fn edit_checked<E>(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        edit: VaultDefinitionEdit,
        normalize: fn(VaultSource) -> Result<VaultSource, VaultRegistryError>,
        prepare: impl FnOnce(PendingEdit<'_>) -> Result<(), E>,
    ) -> Result<VaultRegistrySnapshot, PreparedEditError<E>> {
        let VaultRegistryState::Ready(current) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired.into());
        };
        ensure_revision(&current, expected_revision)?;
        let Some(existing) = current.vaults.get(&vault_id).cloned() else {
            return Err(
                VaultRegistryError::InvalidDefinition(VaultDefinitionError::VaultNotFound).into(),
            );
        };
        let name = normalize_vault_name(edit.name)?;
        if current.vaults.iter().any(|(other_id, record)| {
            *other_id != vault_id && vault_name_key(&record.name) == vault_name_key(&name)
        }) {
            return Err(
                VaultRegistryError::InvalidDefinition(VaultDefinitionError::DuplicateName).into(),
            );
        }
        let source = normalize_structural_source(edit.source)?;
        let source = if same_source_identity(&existing.source, &source) {
            source
        } else {
            refuse_a_git_folder(&source)?;
            let source = normalize(source)?;
            refuse_a_git_folder(&source)?;
            source
        };
        self.ensure_outside_instance_state(&source)?;
        let identity_changed = !same_source_identity(&existing.source, &source);
        if identity_changed && existing.enabled {
            return Err(VaultRegistryError::InvalidDefinition(
                VaultDefinitionError::IdentityChangeRequiresDisabled,
            )
            .into());
        }
        if identity_changed && !edit.confirm_identity_change {
            return Err(VaultRegistryError::InvalidDefinition(
                VaultDefinitionError::IdentityChangeRequiresConfirmation,
            )
            .into());
        }
        let vault_path = canonical_or_normalized(&self.source_vault_path(vault_id, &source));
        self.ensure_no_path_overlap(&current.vaults, vault_id, &vault_path)?;
        let https_credentials = match edit.https_credentials {
            HttpsCredentialUpdate::Keep
                if source_is_remote_backed(&source) && !identity_changed =>
            {
                existing.https_credentials
            }
            HttpsCredentialUpdate::Keep | HttpsCredentialUpdate::Remove => None,
            HttpsCredentialUpdate::Replace(credentials) => {
                normalize_credentials(&source, Some(credentials))?
            }
        };
        let mut vaults = current.vaults;
        vaults.insert(
            vault_id,
            VaultRecord {
                name,
                enabled: existing.enabled,
                source,
                exclude_patterns: normalize_exclude_patterns(edit.exclude_patterns)?,
                https_credentials,
                archive_folder: normalize_archive_folder(edit.archive_folder)?,
                commit_identity: normalize_commit_identity(edit.commit_identity)?,
            },
        );
        let next = source_of(&vaults, vault_id);
        // A Vault already on Local history at this folder gets no repository
        // from an edit: one that went missing was lost or is not mounted, and
        // `enable` refuses it for the same reason. Only switching to Local
        // history creates one.
        let switching_to_local_history = !matches!(
            (&existing.source, &next),
            (
                VaultSource::ExistingGit {
                    repository_path: before,
                    mode: VaultGitMode::LocalHistory,
                    ..
                },
                VaultSource::ExistingGit {
                    repository_path: after,
                    ..
                },
            ) if before == after
        );
        let local_history = switching_to_local_history.then_some(&next);
        self.commit_prepared(expected_revision, vaults, local_history, || {
            prepare(PendingEdit {
                previous: &existing.source,
                next: &next,
                previous_commit_identity: existing.commit_identity.as_ref(),
                identity_changed,
                registry: self,
            })
        })
    }

    pub fn enable(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.set_enabled(expected_revision, vault_id, true)
    }

    pub fn disable(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.set_enabled(expected_revision, vault_id, false)
    }

    /// Take a Vault off the list with no way back, which is for one that was
    /// never really added. [`Self::remove`] is what people do.
    pub fn disconnect(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let VaultRegistryState::Ready(current) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired);
        };
        ensure_revision(&current, expected_revision)?;
        let mut vaults = current.vaults;
        if vaults.remove(&vault_id).is_none() {
            return Err(VaultRegistryError::InvalidDefinition(
                VaultDefinitionError::VaultNotFound,
            ));
        }
        self.commit(expected_revision, vaults)
    }

    fn set_enabled(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        enabled: bool,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let VaultRegistryState::Ready(current) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired);
        };
        ensure_revision(&current, expected_revision)?;
        let mut vaults = current.vaults;
        let Some(existing) = vaults.get(&vault_id) else {
            return Err(VaultRegistryError::InvalidDefinition(
                VaultDefinitionError::VaultNotFound,
            ));
        };
        if existing.enabled == enabled {
            return Ok(VaultRegistrySnapshot {
                schema_version: REGISTRY_SCHEMA_VERSION,
                revision: expected_revision,
                vaults,
            });
        }
        if enabled {
            let source = normalize_source(existing.source.clone())?;
            self.ensure_outside_instance_state(&source)?;
            // Only adding a Vault or switching it to Local history creates a
            // repository (#639). One missing at enable was lost or is not
            // mounted, and starting it over empty would hide its history.
            if let VaultSource::ExistingGit {
                repository_path,
                mode: VaultGitMode::LocalHistory,
                ..
            } = &source
                && is_plain_folder(repository_path)
            {
                return Err(invalid_source(&format!(
                    "the Local history repository in '{}' is missing: restore its .git folder, or mount the drive it lives on, before turning this Vault on",
                    repository_path.display()
                )));
            }
        }
        let record = vaults
            .get_mut(&vault_id)
            .expect("record checked before enable transition");
        record.enabled = enabled;
        self.commit(expected_revision, vaults)
    }

    /// [`Self::commit`] for a change that may name a Local-history source on
    /// a plain folder, whose repository is created under the write lock.
    fn commit_with_local_history(
        &self,
        expected_revision: u64,
        vaults: BTreeMap<VaultId, VaultRecord>,
        source: &VaultSource,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.commit_prepared(expected_revision, vaults, Some(source), || {
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(|error| match error {
            PreparedEditError::Registry(error) => error,
            PreparedEditError::Prepare(never) => match never {},
        })
    }

    fn load_unlocked(&self) -> Result<VaultRegistryState, VaultRegistryError> {
        // Only a definite `NotFound` means "never initialized". Any other
        // failure (permission drift, I/O error, a symlink loop) is reported,
        // never read as an empty revision-0 registry a mutation could commit
        // over the real one.
        let encoded = match fs::read(&self.path) {
            Ok(encoded) => encoded,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(VaultRegistryState::Ready(VaultRegistrySnapshot::empty()));
            }
            Err(error) => {
                return Err(VaultRegistryError::Storage(format!(
                    "could not read Vault registry '{}': {error}",
                    self.path.display()
                )));
            }
        };
        let value: serde_json::Value = match serde_json::from_slice(&encoded) {
            Ok(value) => value,
            Err(_) => {
                return Ok(VaultRegistryState::Recovery(self.corrupt("invalid JSON")));
            }
        };
        let Some(schema_version) = value.get("schema_version").and_then(|value| value.as_u64())
        else {
            return Ok(VaultRegistryState::Recovery(
                self.corrupt("missing unsigned schema_version"),
            ));
        };
        if schema_version > u64::from(REGISTRY_SCHEMA_VERSION) {
            return Ok(VaultRegistryState::Recovery(VaultRegistryRecovery {
                kind: VaultRegistryRecoveryKind::FutureSchema {
                    found: schema_version,
                    supported: REGISTRY_SCHEMA_VERSION,
                },
                message: format!(
                    "Vault registry '{}' uses newer schema {schema_version}, but this Hatchdoor supports schema {}. Upgrade Hatchdoor or restore a compatible backup; Hatchdoor will not overwrite it.",
                    self.path.display(),
                    REGISTRY_SCHEMA_VERSION
                ),
            }));
        }
        if schema_version < u64::from(REGISTRY_SCHEMA_VERSION) {
            return Ok(VaultRegistryState::Recovery(VaultRegistryRecovery {
                kind: VaultRegistryRecoveryKind::UnsupportedSchema {
                    found: schema_version,
                    supported: REGISTRY_SCHEMA_VERSION,
                },
                message: format!(
                    "Vault registry '{}' uses unsupported schema {schema_version}, but this Hatchdoor supports schema {}. Restore a compatible backup; Hatchdoor will not overwrite it.",
                    self.path.display(),
                    REGISTRY_SCHEMA_VERSION
                ),
            }));
        }
        let stored: StoredVaultRegistry = match serde_json::from_value(value) {
            Ok(stored) => stored,
            Err(_) => {
                return Ok(VaultRegistryState::Recovery(
                    self.corrupt("invalid registry shape"),
                ));
            }
        };
        if let Err(detail) = self.validate_stored_definitions(&stored.vaults) {
            return Ok(VaultRegistryState::Recovery(self.corrupt(detail)));
        }
        Ok(VaultRegistryState::Ready(VaultRegistrySnapshot {
            schema_version: stored.schema_version,
            revision: stored.revision,
            vaults: stored.vaults,
        }))
    }

    fn commit(
        &self,
        expected_revision: u64,
        vaults: impl IntoIterator<Item = (VaultId, VaultRecord)>,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.commit_prepared(expected_revision, vaults, None, || {
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(|error| match error {
            PreparedEditError::Registry(error) => error,
            PreparedEditError::Prepare(never) => match never {},
        })
    }

    /// Keep everybody else from writing the list and the files beside it.
    fn lock_the_list(&self) -> Result<std::sync::MutexGuard<'_, ()>, VaultRegistryError> {
        self.write_lock
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)
    }

    /// [`Self::commit`], with the changes a definition makes on disk done
    /// under the write lock, after the revision check and before the save, so
    /// no other registry write can land between them (#639): creating the
    /// repository a Local-history source on a plain folder needs, then the
    /// caller's `prepare`. A refusal from either, or a failed save, removes
    /// the repository again. Undoing `prepare` after a failed save is the
    /// caller's part.
    fn commit_prepared<E>(
        &self,
        expected_revision: u64,
        vaults: impl IntoIterator<Item = (VaultId, VaultRecord)>,
        local_history: Option<&VaultSource>,
        prepare: impl FnOnce() -> Result<(), E>,
    ) -> Result<VaultRegistrySnapshot, PreparedEditError<E>> {
        self.commit_of(None, expected_revision, vaults, local_history, prepare)
    }

    /// [`Self::commit_prepared`], by whoever holds the Vault `by`.
    fn commit_of<E>(
        &self,
        by: Option<VaultId>,
        expected_revision: u64,
        vaults: impl IntoIterator<Item = (VaultId, VaultRecord)>,
        local_history: Option<&VaultSource>,
        prepare: impl FnOnce() -> Result<(), E>,
    ) -> Result<VaultRegistrySnapshot, PreparedEditError<E>> {
        let _guard = self
            .write_lock
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)?;
        let VaultRegistryState::Ready(current) = self.load_unlocked()? else {
            return Err(VaultRegistryError::RecoveryRequired.into());
        };
        if current.revision != expected_revision {
            return Err(VaultRegistryError::RevisionConflict {
                expected: expected_revision,
                actual: current.revision,
            }
            .into());
        }
        let revision = current
            .revision
            .checked_add(1)
            .ok_or(VaultRegistryError::RevisionExhausted)?;
        let next = VaultRegistrySnapshot {
            schema_version: REGISTRY_SCHEMA_VERSION,
            revision,
            vaults: vaults.into_iter().collect(),
        };
        if self.changes_a_held_vault(by, &current.vaults, &next.vaults)? {
            return Err(VaultRegistryError::InvalidDefinition(
                VaultDefinitionError::FolderOnTheMove,
            )
            .into());
        }
        let initialized = match local_history {
            Some(source) => initialize_local_history(source)?,
            None => None,
        };
        if let Err(error) = prepare() {
            undo_local_history_initialization(initialized);
            return Err(PreparedEditError::Prepare(error));
        }
        if let Err(error) = self.persist(&next) {
            undo_local_history_initialization(initialized);
            return Err(error.into());
        }
        Ok(next)
    }

    fn validate_stored_definitions(
        &self,
        vaults: &BTreeMap<VaultId, VaultRecord>,
    ) -> Result<(), &'static str> {
        validate_stored_names(vaults)?;
        for record in vaults.values() {
            if record.exclude_patterns.iter().any(|pattern| {
                pattern.is_empty()
                    || pattern.trim() != pattern
                    || pattern.chars().any(char::is_control)
            }) {
                return Err("Vault definition contains invalid exclusion patterns");
            }
            if !stored_source_is_valid(&record.source) {
                return Err("Vault definition contains an invalid or credential-bearing source");
            }
            if let Some(credentials) = &record.https_credentials
                && (!source_is_remote_backed(&record.source)
                    || credentials.username.is_empty()
                    || credentials.token.is_empty()
                    || credentials.username.trim() != credentials.username
                    || credentials.token.trim() != credentials.token)
            {
                return Err("Vault definition contains invalid HTTPS credentials");
            }
            if let Some(folder) = &record.archive_folder
                && (folder.trim_matches('/').is_empty()
                    || !folder.ends_with('/')
                    || folder.chars().any(char::is_control))
            {
                return Err("Vault definition contains an invalid archive folder");
            }
            if let Some(identity) = &record.commit_identity
                && (identity.name.trim().is_empty()
                    || identity.email.trim().is_empty()
                    || identity.name.trim() != identity.name
                    || identity.email.trim() != identity.email
                    || identity.name.chars().any(char::is_control)
                    || identity.email.chars().any(char::is_control))
            {
                return Err("Vault definition contains an invalid commit identity");
            }
        }
        let definitions = vaults.iter().collect::<Vec<_>>();
        for (index, (vault_id, record)) in definitions.iter().enumerate() {
            let path = canonical_or_normalized(&self.source_vault_path(**vault_id, &record.source));
            for (other_id, other) in definitions.iter().skip(index + 1) {
                let other_path =
                    canonical_or_normalized(&self.source_vault_path(**other_id, &other.source));
                if paths_overlap(&path, &other_path) {
                    return Err("Vault definitions contain overlapping canonical paths");
                }
            }
        }
        Ok(())
    }

    fn persist(&self, snapshot: &VaultRegistrySnapshot) -> Result<(), VaultRegistryError> {
        write_private(
            &self.path,
            &StoredVaultRegistry {
                schema_version: snapshot.schema_version,
                revision: snapshot.revision,
                vaults: snapshot.vaults.clone(),
            },
        )
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Plaintext credentials for one Vault, for internal Git authentication
    /// only. Returns `Ok(None)` both when the Vault has no configured
    /// credentials and when it does not exist, so a caller cannot use this to
    /// probe Vault existence. A registry in recovery has no readable Vaults.
    pub(crate) fn https_credentials(
        &self,
        vault_id: VaultId,
    ) -> Result<Option<HttpsCredentials>, VaultRegistryError> {
        Ok(match self.load()? {
            VaultRegistryState::Ready(snapshot) => snapshot.https_credentials(vault_id),
            VaultRegistryState::Recovery(_) => None,
        })
    }

    /// Resolve the local Markdown root owned by a persisted Vault definition.
    ///
    /// Managed checkouts are placed relative to this store's instance-state
    /// directory, so runtime consumers must use this method rather than
    /// reconstructing that persistent layout independently.
    pub fn vault_path(&self, definition: &VaultDefinition) -> PathBuf {
        self.source_vault_path(definition.vault_id(), definition.source())
    }

    pub(crate) fn source_vault_path(&self, vault_id: VaultId, source: &VaultSource) -> PathBuf {
        match source {
            VaultSource::Local { path } => path.clone(),
            VaultSource::ExistingGit {
                repository_path,
                vault_subdirectory,
                ..
            } => vault_subdirectory.as_ref().map_or_else(
                || repository_path.clone(),
                |subdirectory| repository_path.join(subdirectory),
            ),
            VaultSource::ManagedGit {
                vault_subdirectory, ..
            } => {
                let state_directory = self.path.parent().unwrap_or_else(|| Path::new("."));
                let repository = state_directory
                    .join("vaults")
                    .join(vault_id.to_string())
                    .join("repository");
                vault_subdirectory
                    .as_ref()
                    .map_or(repository.clone(), |subdirectory| {
                        repository.join(subdirectory)
                    })
            }
        }
    }

    /// Refuse a user-supplied Vault root that contains, or sits inside, an
    /// instance-owned directory: this store's state directory (the registry
    /// with its plaintext credentials, runtime state, and managed checkouts)
    /// or any directory named through [`Self::with_reserved_directories`].
    /// A managed-Git source is exempt: its checkout lives under the state
    /// directory by design, at a location this store alone chooses.
    pub(crate) fn ensure_outside_instance_state(
        &self,
        source: &VaultSource,
    ) -> Result<(), VaultRegistryError> {
        let roots = match source {
            VaultSource::Local { path } => vec![path.as_path()],
            VaultSource::ExistingGit {
                repository_path, ..
            } => vec![repository_path.as_path()],
            VaultSource::ManagedGit { .. } => return Ok(()),
        };
        let state_directory = match self.path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let reserved = std::iter::once(state_directory)
            .chain(self.reserved_directories.iter().map(PathBuf::as_path))
            .map(canonical_or_normalized)
            .collect::<Vec<_>>();
        for root in roots {
            let root = canonical_or_normalized(root);
            if reserved
                .iter()
                .any(|directory| paths_overlap(&root, directory))
            {
                return Err(invalid_source(
                    "Vault path overlaps a directory Hatchdoor keeps its own instance state in (Vault registry, cache, or settings); choose a location outside it",
                ));
            }
        }
        Ok(())
    }

    fn corrupt(&self, detail: impl fmt::Display) -> VaultRegistryRecovery {
        VaultRegistryRecovery {
            kind: VaultRegistryRecoveryKind::Corrupt,
            message: format!(
                "Vault registry '{}' is corrupt ({detail}). Restore a known-good backup or move the file aside explicitly; Hatchdoor will not overwrite it.",
                self.path.display()
            ),
        }
    }
}

/// Write `content` to `path` in one step, readable by this user alone.
fn write_private(path: &Path, content: &impl Serialize) -> Result<(), VaultRegistryError> {
    let failed = |step: &str, error: &dyn std::fmt::Display| {
        VaultRegistryError::Storage(format!("could not {step} '{}': {error}", path.display()))
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| failed("create the folder of", &error))?;
    let encoded = serde_json::to_vec_pretty(content).map_err(|error| failed("encode", &error))?;
    let temporary = temporary_path(path)?;
    let result = (|| {
        let mut file = create_private_file(&temporary)?;
        file.write_all(&encoded)
            .and_then(|()| file.write_all(b"\n"))
            .map_err(|error| failed("write", &error))?;
        file.sync_all().map_err(|error| failed("sync", &error))?;
        fs::rename(&temporary, path).map_err(|error| failed("replace", &error))?;
        sync_directory(parent)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Refuse a name another Vault than `vault_id` has, in other capitals too.
fn ensure_free_name(
    vaults: &BTreeMap<VaultId, VaultRecord>,
    vault_id: Option<VaultId>,
    name: &str,
) -> Result<(), VaultRegistryError> {
    let taken = vaults.iter().any(|(id, record)| {
        Some(*id) != vault_id && vault_name_key(&record.name) == vault_name_key(name)
    });
    if taken {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::DuplicateName,
        ));
    }
    Ok(())
}

fn normalize_vault_name(name: String) -> Result<String, VaultRegistryError> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidName,
        ));
    }
    Ok(name)
}

fn vault_name_key(name: &str) -> String {
    name.to_uppercase()
}

fn ensure_revision(
    snapshot: &VaultRegistrySnapshot,
    expected_revision: u64,
) -> Result<(), VaultRegistryError> {
    if snapshot.revision != expected_revision {
        return Err(VaultRegistryError::RevisionConflict {
            expected: expected_revision,
            actual: snapshot.revision,
        });
    }
    Ok(())
}

fn normalize_exclude_patterns(patterns: Vec<String>) -> Result<Vec<String>, VaultRegistryError> {
    let patterns = patterns
        .into_iter()
        .map(|pattern| pattern.trim().to_string())
        .filter(|pattern| !pattern.is_empty())
        .collect::<Vec<_>>();
    if patterns
        .iter()
        .any(|pattern| pattern.chars().any(char::is_control))
    {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidExclusionPattern,
        ));
    }
    Ok(patterns)
}

fn normalize_optional_branch(branch: Option<String>) -> Result<Option<String>, VaultRegistryError> {
    let branch = branch
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty());
    if branch
        .as_ref()
        .is_some_and(|branch| branch.chars().any(char::is_control))
    {
        return Err(invalid_source(
            "Git branch must not contain control characters",
        ));
    }
    // Git's own rule, so a name no remote can hold (`a..b`, `x.lock`, a
    // trailing slash) is refused here instead of failing every clone (#638).
    if branch
        .as_ref()
        .is_some_and(|branch| !git2::Branch::name_is_valid(branch).unwrap_or(false))
    {
        return Err(invalid_source("Git branch is not a valid branch name"));
    }
    Ok(branch)
}

pub(crate) fn same_source_identity(first: &VaultSource, second: &VaultSource) -> bool {
    match (first, second) {
        (VaultSource::Local { path: first }, VaultSource::Local { path: second }) => {
            first == second
        }
        (
            VaultSource::ExistingGit {
                repository_path: first_path,
                repository_url: first_url,
                branch: first_branch,
                vault_subdirectory: first_subdirectory,
                ..
            },
            VaultSource::ExistingGit {
                repository_path: second_path,
                repository_url: second_url,
                branch: second_branch,
                vault_subdirectory: second_subdirectory,
                ..
            },
        ) => {
            first_path == second_path
                && first_url == second_url
                && first_branch == second_branch
                && first_subdirectory == second_subdirectory
        }
        (
            VaultSource::ManagedGit {
                repository_url: first_url,
                branch: first_branch,
                vault_subdirectory: first_subdirectory,
                ..
            },
            VaultSource::ManagedGit {
                repository_url: second_url,
                branch: second_branch,
                vault_subdirectory: second_subdirectory,
                ..
            },
        ) => {
            first_url == second_url
                && first_branch == second_branch
                && first_subdirectory == second_subdirectory
        }
        _ => false,
    }
}

fn normalize_source(source: VaultSource) -> Result<VaultSource, VaultRegistryError> {
    let source = normalize_structural_source(source)?;
    match source {
        VaultSource::Local { path } => {
            let path = path.canonicalize().map_err(|error| {
                VaultRegistryError::InvalidDefinition(VaultDefinitionError::InvalidSource(format!(
                    "local Vault path '{}' is not readable: {error}",
                    path.display()
                )))
            })?;
            let metadata = fs::metadata(&path).map_err(|error| {
                VaultRegistryError::InvalidDefinition(VaultDefinitionError::InvalidSource(format!(
                    "local Vault path '{}' is not readable: {error}",
                    path.display()
                )))
            })?;
            if !metadata.is_dir() {
                return Err(VaultRegistryError::InvalidDefinition(
                    VaultDefinitionError::InvalidSource(format!(
                        "local Vault path '{}' is not a directory",
                        path.display()
                    )),
                ));
            }
            fs::read_dir(&path).map_err(|error| {
                VaultRegistryError::InvalidDefinition(VaultDefinitionError::InvalidSource(format!(
                    "local Vault path '{}' is not readable: {error}",
                    path.display()
                )))
            })?;
            Ok(VaultSource::Local { path })
        }
        VaultSource::ManagedGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } => Ok(VaultSource::ManagedGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        }),
        VaultSource::ExistingGit {
            repository_path,
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } => {
            let repository_path = repository_path.canonicalize().map_err(|error| {
                invalid_source(&format!(
                    "existing Git location '{}' is not readable: {error}",
                    repository_path.display()
                ))
            })?;
            // A plain folder chosen for Local history is valid: Hatchdoor
            // creates its repository just before saving (#639).
            if !(mode == VaultGitMode::LocalHistory && is_plain_folder(&repository_path)) {
                let repository = git2::Repository::open(&repository_path).map_err(|_| {
                    invalid_source("existing Git location must be a readable working checkout")
                })?;
                if repository.is_bare() || repository.workdir().is_none() {
                    return Err(invalid_source(
                        "existing Git location must be a readable working checkout",
                    ));
                }
                let workdir = repository
                    .workdir()
                    .expect("non-bare repository checked above")
                    .canonicalize()
                    .map_err(|_| {
                        invalid_source("existing Git location must be a readable working checkout")
                    })?;
                if workdir != repository_path {
                    return Err(invalid_source(
                        "existing Git location must be the working checkout root",
                    ));
                }
            }
            let vault_path = vault_subdirectory.as_ref().map_or_else(
                || repository_path.clone(),
                |subdirectory| repository_path.join(subdirectory),
            );
            let canonical_vault_path = vault_path.canonicalize().map_err(|error| {
                invalid_source(&format!(
                    "existing Git Vault path '{}' is not readable: {error}",
                    vault_path.display()
                ))
            })?;
            if !canonical_vault_path.starts_with(&repository_path) {
                return Err(invalid_source(
                    "existing Git Vault subdirectory must stay inside its repository",
                ));
            }
            fs::read_dir(&canonical_vault_path).map_err(|error| {
                invalid_source(&format!(
                    "existing Git Vault path '{}' is not readable: {error}",
                    canonical_vault_path.display()
                ))
            })?;
            let canonical_subdirectory = canonical_vault_path
                .strip_prefix(&repository_path)
                .expect("contained Vault path checked above");
            let vault_subdirectory = if canonical_subdirectory.as_os_str().is_empty() {
                None
            } else {
                Some(canonical_subdirectory.to_path_buf())
            };
            Ok(VaultSource::ExistingGit {
                repository_path,
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            })
        }
    }
}

pub(crate) fn normalize_structural_source(
    source: VaultSource,
) -> Result<VaultSource, VaultRegistryError> {
    match source {
        VaultSource::Local { path } => Ok(VaultSource::Local { path }),
        VaultSource::ManagedGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } => {
            if mode == VaultGitMode::LocalHistory {
                return Err(invalid_source(
                    "managed Git requires pull_only or two_way mode",
                ));
            }
            if poll_interval_secs < MIN_MANAGED_GIT_POLL_INTERVAL_SECS {
                return Err(invalid_source(&format!(
                    "managed Git poll interval must be at least {MIN_MANAGED_GIT_POLL_INTERVAL_SECS} seconds"
                )));
            }
            Ok(VaultSource::ManagedGit {
                repository_url: normalize_https_repository_url(repository_url)?,
                branch: normalize_optional_branch(branch)?,
                vault_subdirectory: vault_subdirectory
                    .map(normalize_relative_subdirectory)
                    .transpose()?,
                mode,
                poll_interval_secs,
            })
        }
        VaultSource::ExistingGit {
            repository_path,
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } => {
            let repository_url = match repository_url {
                Some(repository_url) => Some(normalize_https_repository_url(repository_url)?),
                None if mode == VaultGitMode::LocalHistory => None,
                None => {
                    return Err(invalid_source(
                        "pull_only and two_way existing Git modes require a repository URL",
                    ));
                }
            };
            if mode != VaultGitMode::LocalHistory
                && poll_interval_secs < MIN_MANAGED_GIT_POLL_INTERVAL_SECS
            {
                return Err(invalid_source(&format!(
                    "existing Git poll interval must be at least {MIN_MANAGED_GIT_POLL_INTERVAL_SECS} seconds"
                )));
            }
            Ok(VaultSource::ExistingGit {
                repository_path,
                repository_url,
                branch: normalize_optional_branch(branch)?,
                vault_subdirectory: vault_subdirectory
                    .map(normalize_relative_subdirectory)
                    .transpose()?,
                mode,
                poll_interval_secs,
            })
        }
    }
}

fn normalize_credentials(
    source: &VaultSource,
    credentials: Option<HttpsCredentials>,
) -> Result<Option<StoredHttpsCredentials>, VaultRegistryError> {
    let Some(credentials) = credentials else {
        return Ok(None);
    };
    if !source_is_remote_backed(source) {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidSource(
                "HTTPS credentials are valid only for a remote-backed Vault".to_string(),
            ),
        ));
    }
    let token = credentials.token.trim().to_string();
    if token.is_empty() {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidSource(
                "HTTPS credential token must be non-empty".to_string(),
            ),
        ));
    }
    let username = credentials.username.trim().to_string();
    let username = if username.is_empty() {
        HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER.to_string()
    } else {
        username
    };
    Ok(Some(StoredHttpsCredentials { username, token }))
}

/// Normalize a per-Vault archive folder to a single-trailing-slash form
/// (e.g. `"Archive/"`), matching the shape the server-wide
/// `HATCHDOOR_ARCHIVE_PREFIX` setting already uses — so either value can be
/// used interchangeably by every archive-prefix call site.
fn normalize_archive_folder(folder: Option<String>) -> Result<Option<String>, VaultRegistryError> {
    let Some(folder) = folder else {
        return Ok(None);
    };
    let trimmed = folder.trim().trim_matches('/');
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidArchiveFolder,
        ));
    }
    Ok(Some(format!("{trimmed}/")))
}

fn normalize_commit_identity(
    identity: Option<VaultCommitIdentity>,
) -> Result<Option<VaultCommitIdentity>, VaultRegistryError> {
    let Some(identity) = identity else {
        return Ok(None);
    };
    let name = identity.name.trim().to_string();
    let email = identity.email.trim().to_string();
    if name.is_empty()
        || email.is_empty()
        || name.chars().any(char::is_control)
        || email.chars().any(char::is_control)
    {
        return Err(VaultRegistryError::InvalidDefinition(
            VaultDefinitionError::InvalidCommitIdentity,
        ));
    }
    Ok(Some(VaultCommitIdentity { name, email }))
}

fn source_is_remote_backed(source: &VaultSource) -> bool {
    matches!(
        source,
        VaultSource::ManagedGit { .. }
            | VaultSource::ExistingGit {
                repository_url: Some(_),
                ..
            }
    )
}

fn normalize_https_repository_url(repository_url: String) -> Result<String, VaultRegistryError> {
    let repository_url = repository_url.trim().to_string();
    if !is_safe_https_repository_url(&repository_url) {
        return Err(invalid_source(
            "Git repository URL must be valid credential-free HTTPS with a repository path",
        ));
    }
    Ok(repository_url)
}

/// Shared managed-Git input validation. Callers must never accept a broader
/// URL syntax than the persisted Vault source contract.
///
/// Deliberately has no `#[cfg(test)]` local-path allowance, unlike
/// `git::managed_checkout::is_safe_managed_repository_url` and
/// `git::managed_sync::safe_managed_remote_url`, which each carry one so
/// their own tests can drive real `git2` clone/fetch/push against a local
/// bare repository. This validator gates the persisted registry itself — a
/// non-`https://` `ManagedGit` source is corruption at both write time
/// (`add`/`edit`) and read time (`load`), with no exception. A test that
/// needs a `VaultDefinition`/`VaultControlBlock` wired to a real local `git2`
/// fixture cannot get one through `VaultRegistryStore` and should not try;
/// either exercise the git2 layer directly (as `managed_checkout.rs`/
/// `managed_sync.rs`/`managed_task.rs` do), or inject a fake turn executor at
/// the `vault_executor::dispatch_git_turn_with` seam to drive a
/// fabricated result through the full async/status-publishing path instead.
pub(crate) fn is_safe_https_repository_url(repository_url: &str) -> bool {
    let Some(remainder) = repository_url.strip_prefix("https://") else {
        return false;
    };
    let Some((authority, path)) = remainder.split_once('/') else {
        return false;
    };
    !(authority.is_empty()
        || authority.contains('@')
        || path.is_empty()
        || repository_url.contains(['?', '#', '\\'])
        || repository_url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control()))
        && valid_https_authority(authority)
        && valid_percent_encoding(repository_url)
}

fn valid_https_authority(authority: &str) -> bool {
    if let Some(ipv6) = authority.strip_prefix('[') {
        let Some((address, suffix)) = ipv6.split_once(']') else {
            return false;
        };
        return address.parse::<std::net::Ipv6Addr>().is_ok() && valid_port_suffix(suffix);
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    !host.is_empty()
        && !host.contains(':')
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        && port.is_none_or(valid_port)
}

fn valid_port_suffix(suffix: &str) -> bool {
    suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port)
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

fn valid_percent_encoding(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}

/// Refuse a Vault inside the `.git` of its own repository. What is there says
/// what Git runs. Not asked of a Vault that is on the list already, which would
/// stop the whole list from being read.
fn refuse_a_git_folder(source: &VaultSource) -> Result<(), VaultRegistryError> {
    let (VaultSource::ExistingGit {
        vault_subdirectory: Some(subdirectory),
        ..
    }
    | VaultSource::ManagedGit {
        vault_subdirectory: Some(subdirectory),
        ..
    }) = source
    else {
        return Ok(());
    };
    let is_git = |component: Component<'_>| component.as_os_str().eq_ignore_ascii_case(".git");
    if subdirectory.components().any(is_git) {
        return Err(invalid_source(
            "Vault subdirectory must not be Git's own .git folder",
        ));
    }
    Ok(())
}

fn normalize_relative_subdirectory(path: PathBuf) -> Result<PathBuf, VaultRegistryError> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => normalized.push(value),
            _ => {
                return Err(invalid_source(
                    "Vault subdirectory must be a contained relative path",
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(invalid_source(
            "Vault subdirectory must be a contained relative path",
        ));
    }
    Ok(normalized)
}

/// A readable directory with no Git repository of its own: no `.git` entry
/// of any kind, and nothing `git2` can open there.
fn is_plain_folder(path: &Path) -> bool {
    let no_git_entry = matches!(
        fs::symlink_metadata(path.join(".git")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    );
    // `open` does not search parent folders, so a folder inside another
    // repository, a home folder kept in a dotfiles repository for one, is
    // plain too, and gets a repository of its own nested in that one.
    no_git_entry
        && fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
        && matches!(
            git2::Repository::open(path),
            Err(error) if error.code() == git2::ErrorCode::NotFound
        )
}

fn source_of(vaults: &BTreeMap<VaultId, VaultRecord>, vault_id: VaultId) -> VaultSource {
    vaults
        .get(&vault_id)
        .expect("record inserted before it is read back")
        .source
        .clone()
}

/// Create the Git repository a Local-history source on a plain folder needs,
/// and return its `.git` directory so a change that is not saved can remove
/// it again. Nothing else is written: no commit, no `.gitignore`. The
/// generated files `init_local_repo` ignores (the cache and settings files)
/// can never sit inside a registered Vault, because
/// `ensure_outside_instance_state` refuses one that holds them.
fn initialize_local_history(source: &VaultSource) -> Result<Option<PathBuf>, VaultRegistryError> {
    let VaultSource::ExistingGit {
        repository_path,
        mode: VaultGitMode::LocalHistory,
        ..
    } = source
    else {
        return Ok(None);
    };
    if !is_plain_folder(repository_path) {
        return Ok(None);
    }
    git2::Repository::init(repository_path).map_err(|error| {
        invalid_source(&format!(
            "could not create the Local history repository in '{}': {}",
            repository_path.display(),
            error.message()
        ))
    })?;
    Ok(Some(repository_path.join(".git")))
}

/// Remove a `.git` directory [`initialize_local_history`] created for a change
/// that was then not saved. It holds no commits, so nothing is lost.
fn undo_local_history_initialization(initialized: Option<PathBuf>) {
    let Some(git_directory) = initialized else {
        return;
    };
    if let Err(error) = fs::remove_dir_all(&git_directory) {
        tracing::warn!(
            path = %git_directory.display(),
            %error,
            "could not remove the Local history repository created for a refused Vault change"
        );
    }
}

fn invalid_source(message: &str) -> VaultRegistryError {
    VaultRegistryError::InvalidDefinition(VaultDefinitionError::InvalidSource(message.to_string()))
}

/// How `path` relates to `other`, or `None` when neither holds the other.
fn path_relation(path: &Path, other: &Path) -> Option<VaultPathRelation> {
    if path == other {
        Some(VaultPathRelation::Same)
    } else if path.starts_with(other) {
        Some(VaultPathRelation::Inside)
    } else if other.starts_with(path) {
        Some(VaultPathRelation::Contains)
    } else {
        None
    }
}

/// Whether either folder equals or holds the other: the registry's overlap
/// rule, which the runtime also applies to Vaults no longer registered whose
/// old turn may still write (#745).
pub(crate) fn paths_overlap(first: &Path, second: &Path) -> bool {
    path_relation(first, second).is_some()
}

fn validate_stored_names(vaults: &BTreeMap<VaultId, VaultRecord>) -> Result<(), &'static str> {
    let mut names = std::collections::BTreeSet::new();
    for record in vaults.values() {
        if record.name.trim().is_empty()
            || record.name.trim() != record.name
            || record.name.chars().any(char::is_control)
        {
            return Err("Vault definition contains an invalid name");
        }
        if !names.insert(vault_name_key(&record.name)) {
            return Err("Vault definitions contain duplicate case-insensitive names");
        }
    }
    Ok(())
}

fn stored_source_is_valid(source: &VaultSource) -> bool {
    if normalize_structural_source(source.clone()).as_ref() != Ok(source) {
        return false;
    }
    match source {
        VaultSource::Local { path } => {
            path.is_absolute() && normalized_absolute_path(path) == *path
        }
        VaultSource::ExistingGit {
            repository_path, ..
        } => {
            repository_path.is_absolute()
                && normalized_absolute_path(repository_path) == *repository_path
        }
        VaultSource::ManagedGit { .. } => true,
    }
}

fn write_lock_for(path: &Path) -> Arc<Mutex<()>> {
    static WRITE_LOCKS: OnceLock<Mutex<BTreeMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();

    let path = normalized_absolute_path(path);
    let mut locks = WRITE_LOCKS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(path)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn normalized_absolute_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

pub(crate) fn canonical_or_normalized(path: &Path) -> PathBuf {
    let normalized = normalized_absolute_path(path);
    let mut existing_ancestor = normalized.as_path();
    let mut missing_suffix = Vec::new();

    loop {
        if let Ok(mut canonical) = existing_ancestor.canonicalize() {
            for component in missing_suffix.iter().rev() {
                canonical.push(component);
            }
            return canonical;
        }
        let Some(file_name) = existing_ancestor.file_name() else {
            return normalized;
        };
        missing_suffix.push(file_name.to_os_string());
        let Some(parent) = existing_ancestor.parent() else {
            return normalized;
        };
        existing_ancestor = parent;
    }
}

/// Whether `name` is one [`temporary_path`] produces for a registry file
/// called `registry_file_name`: `.<file name>.<pid>.<nonce>.tmp`.
fn is_temporary_registry_name(name: &str, registry_file_name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix('.')
        .and_then(|rest| rest.strip_prefix(registry_file_name))
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = rest.split('.');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    numeric(parts.next()) && numeric(parts.next()) && parts.next().is_none()
}

fn temporary_path(path: &Path) -> Result<PathBuf, VaultRegistryError> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            VaultRegistryError::Storage(format!(
                "Vault registry path '{}' has no file name",
                path.display()
            ))
        })?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for nonce in 0..100_u32 {
        let candidate = parent.join(format!(".{file_name}.{}.{}.tmp", std::process::id(), nonce));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(VaultRegistryError::Storage(format!(
        "could not create a unique temporary Vault registry beside '{}'",
        path.display()
    )))
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> Result<std::fs::File, VaultRegistryError> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| {
            VaultRegistryError::Storage(format!(
                "could not create temporary Vault registry '{}': {error}",
                path.display()
            ))
        })
}

#[cfg(not(unix))]
fn create_private_file(path: &Path) -> Result<std::fs::File, VaultRegistryError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            VaultRegistryError::Storage(format!(
                "could not create temporary Vault registry '{}': {error}",
                path.display()
            ))
        })
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), VaultRegistryError> {
    let directory = std::fs::File::open(path).map_err(|error| {
        VaultRegistryError::Storage(format!(
            "could not open Vault registry directory '{}': {error}",
            path.display()
        ))
    })?;
    directory.sync_all().map_err(|error| {
        VaultRegistryError::Storage(format!(
            "could not sync Vault registry directory '{}': {error}",
            path.display()
        ))
    })
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), VaultRegistryError> {
    Ok(())
}

#[cfg(test)]
mod tests;
