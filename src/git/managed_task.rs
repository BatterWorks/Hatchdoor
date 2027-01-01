//! Per-Vault managed-Git scheduling: each Vault polls on its own configured
//! interval (defaulting to daily), plus manual Sync/Retry now, and bounded
//! exponential backoff on transient failure — plus the concrete
//! acquire-or-reuse-then-synchronize turn `VaultWorkKind::Git` executes.
//!
//! This boundary decides *when* to request a Git turn for a Vault and *what*
//! one turn does. It does not know about `VaultControlBlock`, the Vault
//! registry, or the coordinator's worker loop: the Vault work executor
//! (`src/vault_executor.rs`) resolves a Vault's current configuration, runs
//! the turn, and publishes the result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tracing::warn;

use crate::folder_move::Route;
use crate::vault_registry::{HttpsCredentials, VaultGitMode, VaultId};
use crate::vault_runtime_state::{GitTurnOutcome, GitTurnRecord, VaultRuntimeStateStore};
use crate::vault_work::{
    ScheduleResult, VaultWorkCoordinator, VaultWorkError, VaultWorkErrorDetail, VaultWorkKind,
};

use super::home_clone::{self, FirstDownload};
use super::managed_checkout::{
    ManagedCheckoutError, ManagedCheckoutLease, ManagedCheckoutRequest, ManagedHttpsCredentials,
    acquire_or_reuse, put_back_repository, reuse_existing_checkout, reuse_recorded_checkout,
    set_aside_checkout, set_aside_repository,
};
use super::managed_sync::{
    ManagedSyncConfig, ManagedSyncError, ManagedSyncMode, ManagedSyncOutcome, RecoveryPublication,
    bring_back_vault_folder, check_checkout_without_vault_folder, commit_managed_checkout,
    publish_recovery_branch, recovery_branch_name, synchronize_managed_checkout,
};
use super::message::WriteLedger;

/// The default interval a managed Vault waits before its next scheduled Git
/// turn after a success or non-retryable failure, absent an explicitly
/// configured `poll_interval_secs` (issue #97's reopening finding 2: the
/// interval is now per-Vault, carried by `VaultSource::ManagedGit` and set
/// on `ManagedGitScheduler` at [`ManagedGitScheduler::activate`] time — see
/// `vault_registry::DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS`, which mirrors
/// this same 24h value for the registry's own serde default).
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The longest interval this scheduler will actually arm.
///
/// `poll_interval_secs` has a minimum but no maximum (`vault_registry`), and
/// every deadline this module arms is `Instant::now() + interval`, which
/// panics rather than saturating. [`ManagedGitScheduler::record_outcome`] does
/// that addition *while holding the `entries` lock*, so a single absurd value
/// would not just kill one Vault: it would poison the mutex and stop polling
/// for every Vault in the process, and the value survives a restart to do it
/// again. [`ManagedGitScheduler::polling_clock`] then renders the armed
/// deadline as a timestamp, which panics past chrono's year ceiling.
///
/// Clamping at the one boundary every interval enters this module through
/// ([`ManagedGitScheduler::activate`], the only writer of
/// `VaultScheduleEntry::poll_interval`) is what lets all of those stay plain
/// additions. It is deliberately *not* validation: nothing is rejected, and
/// nothing persisted changes, so a registry already holding such a value still
/// loads and still reads back unchanged. Bounding the value at the registry —
/// which would reject that registry at load, a wire-contract change — remains
/// a separate decision.
///
/// Ten years is "never" for a poll schedule, while staying far inside what an
/// `Instant`, a `SystemTime`, and chrono can all represent.
const MAX_POLL_INTERVAL: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

/// Backoff bounds for re-attempting a turn that failed for a retryable
/// (transient) reason, loosely mirroring the retired single-Vault task's
/// bounds (30s base, 60s ceiling; deleted in #185) but capped by
/// `vault_registry::MIN_MANAGED_GIT_POLL_INTERVAL_SECS`: a "normal" schedule
/// shorter than this bound would make it meaningless (see that constant's
/// doc), so the two move together. `BACKOFF_MAX` must equal that floor.
const BACKOFF_BASE: Duration = Duration::from_secs(30);
const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// How often [`spawn_scheduler_tick`] checks for due Vaults in production.
/// Well below `BACKOFF_BASE`, so a transient failure's backoff resolves with
/// reasonable promptness rather than only on the next daily tick.
pub const DEFAULT_TICK_INTERVAL: Duration = Duration::from_secs(15);

/// The tick is a *sampling* interval: a deadline can only be noticed at its
/// resolution, so it has to be well under the shortest one the scheduler
/// arms, which is `BACKOFF_BASE`. At one sample per backoff base every
/// "30 second" retry would land at 60, collapsing `BACKOFF_BASE` into
/// `BACKOFF_MAX` and quietly making the distinction meaningless. Two samples
/// is the floor, and lowering either constant without the other is the
/// mistake this catches — the relationship was prose until it earned a
/// compile error.
const _: () = assert!(
    DEFAULT_TICK_INTERVAL.as_secs() * 2 <= BACKOFF_BASE.as_secs(),
    "the managed-Git scheduler tick must sample at least twice per backoff base"
);

/// Everything one managed-Git turn needs. Redaction-safe to hold and log:
/// `Debug` never reveals `repository_url` or `credentials`.
#[derive(Clone)]
pub struct ManagedGitTurnConfig {
    pub vault_id: VaultId,
    pub state_directory: PathBuf,
    pub repository_url: String,
    pub branch: Option<String>,
    pub vault_subdirectory: Option<PathBuf>,
    pub mode: VaultGitMode,
    pub credentials: Option<HttpsCredentials>,
    pub author_name: String,
    pub author_email: String,
}

impl std::fmt::Debug for ManagedGitTurnConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ManagedGitTurnConfig")
            .field("vault_id", &self.vault_id)
            .field("state_directory", &self.state_directory)
            .field("repository_url", &"[REDACTED]")
            .field("branch", &self.branch)
            .field("vault_subdirectory", &self.vault_subdirectory)
            .field("mode", &self.mode)
            .field(
                "credentials",
                &self.credentials.as_ref().map(|_| "[REDACTED]"),
            )
            .field("author_name", &self.author_name)
            .field("author_email", &self.author_email)
            .finish()
    }
}

/// The outcome of one successful managed-Git turn. Deliberately coarse: the
/// richer `ManagedSyncOutcome` distinctions (fast-forward vs. merge vs.
/// commit) are an implementation detail this seam does not need to publish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedGitOutcome {
    UpToDate,
    /// The turn committed or pushed, and left the working tree as it was.
    Synchronized,
    /// The turn brought the remote's commits into the working tree, whatever
    /// else it did. Kept apart from `Synchronized` because this is the one
    /// outcome that rewrites notes under a concurrent Index turn (#549).
    Pulled,
}

impl From<ManagedSyncOutcome> for ManagedGitOutcome {
    fn from(outcome: ManagedSyncOutcome) -> Self {
        match outcome {
            ManagedSyncOutcome::UpToDate => Self::UpToDate,
            ManagedSyncOutcome::PullOnlyFastForwarded
            | ManagedSyncOutcome::TwoWaySynchronized {
                integrated: true, ..
            } => Self::Pulled,
            ManagedSyncOutcome::TwoWaySynchronized {
                integrated: false, ..
            } => Self::Synchronized,
        }
    }
}

/// Run one acquire-or-reuse-then-synchronize turn for a managed-Git Vault.
///
/// This is the concrete operation `VaultWorkKind::Git` executes through the
/// coordinator. It performs blocking `git2`/filesystem I/O and must be run
/// from `spawn_blocking` by its async caller.
///
/// Takes `lease` rather than acquiring its own: the process-lifetime
/// ownership boundary this documents (see [`classify_checkout_error`]'s
/// `OwnershipUnavailable` arm) is held by the caller — in production,
/// [`super::managed_task::ManagedGitScheduler`] — across every turn for a
/// Vault for as long as it stays active in this process, not just for the
/// duration of one turn. This function only borrows it.
///
/// A reused checkout whose Vault folder is missing first takes in the remote's
/// commits, in case one of them puts the folder back (#898).
pub fn run_managed_git_turn(
    config: &ManagedGitTurnConfig,
    lease: &ManagedCheckoutLease,
    ledger: &WriteLedger,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    let sync_mode = match config.mode {
        VaultGitMode::PullOnly => ManagedSyncMode::PullOnly,
        VaultGitMode::TwoWay => ManagedSyncMode::TwoWay,
        VaultGitMode::LocalHistory => {
            // Local history has no remote; scheduling a managed turn for it
            // is a caller bug, not a transient condition worth retrying.
            return Err(VaultWorkError::new(
                "managed_git_not_remote",
                "managed Git turn requested for a Local history Vault",
                false,
            ));
        }
    };

    let credentials = config
        .credentials
        .as_ref()
        .map(|credentials| ManagedHttpsCredentials {
            username: credentials.username.clone(),
            token: credentials.token.clone(),
        });
    let request = ManagedCheckoutRequest {
        state_directory: config.state_directory.clone(),
        vault_id: config.vault_id,
        repository_url: config.repository_url.clone(),
        branch: config.branch.clone(),
        vault_subdirectory: config.vault_subdirectory.clone(),
        credentials: credentials.clone(),
    };
    let checkout = acquire_or_reuse(lease, &request).map_err(classify_checkout_error)?;
    let folder_was_missing = checkout.vault_folder_missing;

    let sync_config = ManagedSyncConfig {
        repository_path: checkout.repository_path,
        vault_path: checkout.vault_path,
        repository_url: config.repository_url.clone(),
        branch: checkout.resolved_branch,
        mode: sync_mode,
        credentials,
        author_name: config.author_name.clone(),
        author_email: config.author_email.clone(),
    };
    if folder_was_missing {
        bring_back_vault_folder(&sync_config).map_err(classify_sync_error)?;
    }
    let outcome =
        synchronize_managed_checkout(&sync_config, ledger).map_err(classify_sync_error)?;
    Ok(if folder_was_missing {
        ManagedGitOutcome::Pulled
    } else {
        outcome.into()
    })
}

/// What setting a managed checkout aside before an identity change kept
/// (#639). Reported to the caller of the edit, so the work the old checkout
/// held is never silently left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetiredCheckout {
    /// Where the old checkout now lives, relative to the instance state
    /// directory, such as `vaults/<id>/retired-checkouts/20261106T120000Z`.
    pub archive: PathBuf,
    /// Whether notes not yet committed were committed in the old checkout
    /// before it moved.
    pub committed: bool,
    /// Commits in the old checkout its remote branch does not have, the one
    /// just made included. They exist only in the archive.
    pub unpushed_commits: usize,
}

/// Set a managed Vault's checkout aside before its source identity changes
/// (#639): commit the Vault's pending notes in it (Two-way only, the one mode
/// that commits), count what its remote lacks, and move it into the Vault's
/// `retired-checkouts/` folder, so the next Git turn clones the new remote,
/// branch and folder afresh. `Ok(None)` when the Vault had no checkout yet.
///
/// A failure to commit refuses: the checkout stays where it is and the
/// caller must not save the change. So does a checkout that no longer
/// validates against its receipt, which cannot be committed in (#802): moving
/// it uncommitted would report nothing left behind when its notes were. A
/// checkout whose Vault folder is missing has no notes to commit, so it moves
/// without one (#898).
///
/// The Vault must be disabled, so no turn or write is using the checkout;
/// the lease taken here refuses with `managed_git_checkout_busy` otherwise.
/// Blocking: Git and filesystem work.
///
/// `note` is told the way the checkout goes before it moves. From then on the
/// caller ends the move, also after an error: with [`Route::clear_up`] once the
/// change is saved, and with [`put_clone_back`] when it is not.
pub fn retire_managed_checkout(
    state_directory: &Path,
    vault_id: VaultId,
    mode: VaultGitMode,
    author_name: &str,
    author_email: &str,
    note: impl FnOnce(&Route) -> std::io::Result<()>,
) -> Result<Option<RetiredCheckout>, VaultWorkError> {
    let lease = ManagedCheckoutLease::acquire(state_directory.to_path_buf(), vault_id)
        .map_err(classify_checkout_error)?;
    // A checkout that does not validate cannot be committed in, so it is
    // refused like a failed commit rather than set aside with its notes
    // uncommitted (#802). The way out is to move it by hand, which the
    // troubleshooting guide describes.
    let recorded = reuse_recorded_checkout(&lease, state_directory, vault_id)
        .map_err(classify_checkout_error)?;
    let mut kept = KeptInCheckout::default();
    if let Some((checkout, repository_url)) = recorded {
        let sync_config = ManagedSyncConfig {
            repository_path: checkout.repository_path,
            vault_path: checkout.vault_path,
            repository_url,
            branch: checkout.resolved_branch,
            mode: ManagedSyncMode::TwoWay,
            credentials: None,
            author_name: author_name.to_string(),
            author_email: author_email.to_string(),
        };
        kept = commit_before_retiring(&sync_config, mode, checkout.vault_folder_missing)?;
    }
    let archive = set_aside_checkout(&lease, note).map_err(classify_checkout_error)?;
    Ok(archive.map(|archive| kept.in_archive(archive, state_directory)))
}

/// What a checkout about to be set aside holds that its remote does not.
#[derive(Default)]
struct KeptInCheckout {
    committed: bool,
    unpushed_commits: usize,
}

impl KeptInCheckout {
    fn in_archive(self, archive: PathBuf, state_directory: &Path) -> RetiredCheckout {
        let archive = archive
            .strip_prefix(state_directory.canonicalize().unwrap_or_default())
            .map(Path::to_path_buf)
            .unwrap_or(archive);
        RetiredCheckout {
            archive,
            committed: self.committed,
            unpushed_commits: self.unpushed_commits,
        }
    }
}

fn commit_before_retiring(
    checkout: &ManagedSyncConfig,
    mode: VaultGitMode,
    vault_folder_missing: bool,
) -> Result<KeptInCheckout, VaultWorkError> {
    let mut committed = false;
    if mode == VaultGitMode::TwoWay {
        if vault_folder_missing {
            check_checkout_without_vault_folder(checkout).map_err(classify_sync_error)?;
        } else {
            committed = matches!(
                commit_managed_checkout(checkout, &WriteLedger::default())
                    .map_err(classify_sync_error)?,
                ManagedSyncOutcome::TwoWaySynchronized {
                    committed: true,
                    ..
                }
            );
        }
    }
    Ok(KeptInCheckout {
        committed,
        unpushed_commits: count_unpushed_commits(&checkout.repository_path, &checkout.branch),
    })
}

/// A clone Hatchdoor keeps in a home folder (ADR-60 decision 7).
pub struct HomeClone<'a> {
    pub repository: &'a Path,
    pub vault_subdirectory: Option<&'a Path>,
    /// Where in the next clone in its place the Vault is.
    pub next_subdirectory: Option<&'a Path>,
}

/// [`retire_managed_checkout`] for a clone in a home folder, whose place then
/// waits for the download of another remote. `mode` is the one it had, and
/// `None` when it had no remote. One that was never downloaded holds nothing
/// to keep, and `note` is told so with `false`: then only where the route comes
/// from means anything.
pub fn retire_home_clone(
    state_directory: &Path,
    vault_id: VaultId,
    clone: &HomeClone<'_>,
    mode: Option<VaultGitMode>,
    author_name: &str,
    author_email: &str,
    note: impl FnOnce(&Route, bool) -> std::io::Result<()>,
) -> Result<Option<RetiredCheckout>, VaultWorkError> {
    let failed = |error: std::io::Error| {
        classify_checkout_error(ManagedCheckoutError::SetAsideFailed(error.to_string()))
    };
    let repository = clone.repository;
    let lease = ManagedCheckoutLease::acquire(state_directory.to_path_buf(), vault_id)
        .map_err(classify_checkout_error)?;
    let mut retired = None;
    if home_clone::is_to_download(repository) || !repository.exists() {
        Route::new(repository, repository)
            .and_then(|route| note(&route, false))
            .map_err(failed)?;
        home_clone::discard(repository, clone.vault_subdirectory).map_err(failed)?;
    } else {
        let mode = mode.unwrap_or(VaultGitMode::PullOnly);
        let vault_path = clone.vault_subdirectory.map_or_else(
            || repository.to_path_buf(),
            |subdirectory| repository.join(subdirectory),
        );
        // Only a Two-way clone is committed in first, so only that one has to
        // say what it is a clone of. The rest moves away whole as it is.
        let (repository_url, branch) = match (
            home_clone::remote_of(repository),
            resolve_checked_out_branch(repository),
        ) {
            (Some(url), Ok(branch)) => (url, branch),
            _ if mode == VaultGitMode::TwoWay => {
                return Err(classify_checkout_error(
                    ManagedCheckoutError::ValidationFailed,
                ));
            }
            (url, branch) => (url.unwrap_or_default(), branch.unwrap_or_default()),
        };
        let checkout = ManagedSyncConfig {
            repository_path: repository.to_path_buf(),
            repository_url,
            branch,
            mode: ManagedSyncMode::TwoWay,
            credentials: None,
            author_name: author_name.to_string(),
            author_email: author_email.to_string(),
            vault_path: vault_path.clone(),
        };
        let kept = commit_before_retiring(&checkout, mode, !vault_path.is_dir())?;
        let archive = set_aside_repository(&lease, repository, |route| note(route, true))
            .map_err(classify_checkout_error)?;
        retired = archive.map(|archive| kept.in_archive(archive, state_directory));
    }
    if !repository.exists() {
        std::fs::create_dir(repository).map_err(failed)?;
    }
    home_clone::prepare(repository, clone.next_subdirectory).map_err(failed)?;
    Ok(retired)
}

/// Undo [`retire_managed_checkout`], or [`retire_home_clone`] for the clone
/// `home`, for a change that was then not saved (#639), wherever it stopped.
/// The Vault keeps syncing its old remote with every commit it had. The commit
/// made while setting the clone aside stays; it is the Vault's own work, and
/// the next sync pushes it. `route` and `downloaded` are what `note` was told.
pub fn put_clone_back(
    state_directory: &Path,
    vault_id: VaultId,
    route: &Route,
    downloaded: bool,
    home: Option<&HomeClone<'_>>,
) -> Result<(), VaultWorkError> {
    let lease = ManagedCheckoutLease::acquire(state_directory.to_path_buf(), vault_id)
        .map_err(classify_checkout_error)?;
    let put_back = || -> std::io::Result<()> {
        let Some(home) = home else {
            return put_back_repository(&lease, route, route.found()?);
        };
        if !downloaded {
            return wait_for_the_old_remote(route, home);
        }
        let repository = home.repository;
        // A place for the next clone, which comes after the move.
        let folder = if home_clone::is_to_download(repository) {
            route.found_moved()?
        } else {
            route.found()?
        };
        if folder != repository {
            home_clone::discard(repository, home.next_subdirectory)?;
        }
        put_back_repository(&lease, route, folder)
    };
    put_back().map_err(|error| {
        classify_checkout_error(ManagedCheckoutError::SetAsideFailed(format!(
            "put the clone back: {error}"
        )))
    })
}

/// Make the place of a clone that was never downloaded wait for the remote it
/// had again. One that was downloaded since, or that was not there to begin
/// with, needs nothing.
fn wait_for_the_old_remote(route: &Route, home: &HomeClone<'_>) -> std::io::Result<()> {
    let repository = home.repository;
    // A start can have left this undone, and the Vault can have run since.
    if !home_clone::is_to_download(repository) && home_clone::has_a_repository(repository) {
        return Ok(());
    }
    home_clone::discard(repository, home.next_subdirectory)?;
    if route.is_of_a_folder() {
        // Not the folder around it, whose disk can be away.
        if !repository.exists() {
            std::fs::create_dir(repository)?;
        }
        return home_clone::prepare(repository, home.vault_subdirectory);
    }
    match std::fs::remove_dir(repository) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Commits on `branch` that its remote-tracking branch does not have, all of
/// them when the checkout never fetched it. Zero when Git cannot say, since
/// this only informs a report.
fn count_unpushed_commits(repository_path: &Path, branch: &str) -> usize {
    let count = || -> Result<usize, git2::Error> {
        let repository = git2::Repository::open(repository_path)?;
        let Some(head) = repository.head()?.target() else {
            return Ok(0);
        };
        let mut walk = repository.revwalk()?;
        walk.push(head)?;
        if let Ok(upstream) = repository.refname_to_id(&format!("refs/remotes/origin/{branch}")) {
            walk.hide(upstream)?;
        }
        Ok(walk.count())
    };
    count().unwrap_or(0)
}

/// Run one commit-only turn for a managed-Git Vault: commit whatever changed
/// in its Vault subtree, and never contact the remote (issue #267).
///
/// The one thing this does *not* share with [`run_managed_git_turn`] is the
/// acquisition: it reuses the checkout this Vault already has and reports
/// `UpToDate` when there is none, because cloning is a network operation and
/// a Vault whose first clone has not landed has no local change to commit
/// either. Everything else is the same local work: the ownership lease, the
/// receipt check, the commit itself.
///
/// Must run from `spawn_blocking`.
pub fn run_managed_git_commit_turn(
    config: &ManagedGitTurnConfig,
    lease: &ManagedCheckoutLease,
    ledger: &WriteLedger,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    if config.mode != VaultGitMode::TwoWay {
        return Err(commit_mode_error());
    }
    let request = ManagedCheckoutRequest {
        state_directory: config.state_directory.clone(),
        vault_id: config.vault_id,
        repository_url: config.repository_url.clone(),
        branch: config.branch.clone(),
        vault_subdirectory: config.vault_subdirectory.clone(),
        // A commit opens no connection, so it carries no credentials: the
        // reuse path below has nothing to authenticate against.
        credentials: None,
    };
    let Some(checkout) =
        reuse_existing_checkout(lease, &request).map_err(classify_checkout_error)?
    else {
        return Ok(ManagedGitOutcome::UpToDate);
    };
    // Only a sync can bring the folder back, and there is nothing in it to
    // commit (#898).
    if checkout.vault_folder_missing {
        return Err(classify_checkout_error(
            ManagedCheckoutError::ValidationFailed,
        ));
    }

    let sync_config = ManagedSyncConfig {
        repository_path: checkout.repository_path,
        vault_path: checkout.vault_path,
        repository_url: config.repository_url.clone(),
        branch: checkout.resolved_branch,
        mode: ManagedSyncMode::TwoWay,
        credentials: None,
        author_name: config.author_name.clone(),
        author_email: config.author_email.clone(),
    };
    commit_outcome(commit_managed_checkout(&sync_config, ledger))
}

/// Run one commit-only turn for an `ExistingGit` Vault in `TwoWay` mode
/// against the operator's own checkout at `repository_path`. The Local-history
/// commit turn is [`super::sync::run_local_history_git_turn`]; this is the
/// same operation for the mode that *also* has a remote, minus the remote.
///
/// Takes no `repository_url`, unlike [`run_existing_git_remote_turn`], and
/// leaves it blank in the shared [`ManagedSyncConfig`]: a commit opens no
/// connection, so there is no remote identity to agree with. `branch` is
/// carried through, because `commit_managed_checkout` does check it. An
/// `ExistingGit` Vault may genuinely have none configured, and `None` becomes
/// the empty string that means "follow whatever the operator has checked
/// out" — the branch is still required to *be* a branch either way, so a
/// commit never lands on a detached HEAD.
///
/// Must run from `spawn_blocking`.
pub fn run_existing_git_commit_turn(
    repository_path: PathBuf,
    vault_path: PathBuf,
    branch: Option<String>,
    mode: VaultGitMode,
    author_name: String,
    author_email: String,
    ledger: &WriteLedger,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    if mode != VaultGitMode::TwoWay {
        return Err(commit_mode_error());
    }
    let sync_config = ManagedSyncConfig {
        repository_path,
        vault_path,
        repository_url: String::new(),
        branch: branch.unwrap_or_default(),
        mode: ManagedSyncMode::TwoWay,
        credentials: None,
        author_name,
        author_email,
    };
    commit_outcome(commit_managed_checkout(&sync_config, ledger))
}

/// The failure both commit turns above report when they are handed a mode
/// that does not commit. A caller bug, not a transient condition: the
/// executor resolves the mode before requesting the turn.
fn commit_mode_error() -> VaultWorkError {
    VaultWorkError::new(
        "vault_commit_mode_does_not_commit",
        "commit turn requested for a Vault whose Git mode makes no local commits",
        false,
    )
}

fn commit_outcome(
    result: Result<ManagedSyncOutcome, ManagedSyncError>,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    result
        .map(ManagedGitOutcome::from)
        .map_err(classify_sync_error)
}

/// Run one remote-sync turn for an `ExistingGit` Vault in `PullOnly` or
/// `TwoWay` mode against its already-existing checkout at `repository_path`.
///
/// Unlike [`run_managed_git_turn`], there is no managed-checkout acquisition
/// here: `repository_path` is the operator's own pre-existing directory, not
/// a Hatchdoor-owned clone placed under a `state_directory`, so there is
/// nothing to clone, lease, or track via `ManagedCheckoutLease`'s receipt
/// file — that machinery exists specifically for Hatchdoor-managed clones
/// into Hatchdoor-owned state directories (see its own doc comments), and
/// `ExistingGit` was never routed through it even for its already-implemented
/// `LocalHistory` mode (`super::sync::run_local_history_git_turn` opens the
/// checkout directly, the same way this function does).
///
/// `branch` mirrors `ExistingGit`'s registry field: unlike `ManagedGit`,
/// which always has a resolved branch by the time it reaches a turn (either
/// operator-configured, or resolved once from the remote default and
/// persisted in the managed checkout's receipt file at first acquisition),
/// an `ExistingGit` Vault's `branch` may be genuinely unconfigured — the
/// registry does not require one for `PullOnly`/`TwoWay` (only
/// `repository_url` is required; see `vault_registry.rs`'s
/// `normalize_structural_source`). When `None`, this falls back to whatever
/// branch is currently checked out at `repository_path` — mirroring
/// `super::sync::validate_local_repo`'s Local-history policy ("local history
/// follows whatever branch the operator has checked out") extended to the
/// remote-sync target.
///
/// A clone in a home folder is an existing checkout too, apart from its first
/// turn: that one downloads it (see [`super::home_clone`]).
///
/// Must run from `spawn_blocking`.
#[allow(clippy::too_many_arguments)] // Existing checkout identity plus sync policy and commit identity.
pub fn run_existing_git_remote_turn(
    repository_path: PathBuf,
    vault_path: PathBuf,
    repository_url: Option<String>,
    branch: Option<String>,
    mode: VaultGitMode,
    credentials: Option<HttpsCredentials>,
    author_name: String,
    author_email: String,
    ledger: &WriteLedger,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    let Some(repository_url) = repository_url else {
        return Err(classify_sync_error(ManagedSyncError::Validation));
    };
    let sync_mode = match mode {
        VaultGitMode::PullOnly => ManagedSyncMode::PullOnly,
        VaultGitMode::TwoWay => ManagedSyncMode::TwoWay,
        VaultGitMode::LocalHistory => {
            // Defensive, mirroring `run_managed_git_turn`'s own defensive
            // rejection: callers only reach this function for `PullOnly`/
            // `TwoWay`, but this seam does not assume that holds forever.
            return Err(VaultWorkError::new(
                "managed_git_not_remote",
                "existing Git remote-sync turn requested for a Local history Vault",
                false,
            ));
        }
    };

    let credentials = credentials.map(|credentials| ManagedHttpsCredentials {
        username: credentials.username,
        token: credentials.token,
    });
    let first_download = home_clone::is_to_download(&repository_path);
    if first_download {
        let subdirectory = vault_path
            .strip_prefix(&repository_path)
            .map_err(|_| classify_checkout_error(ManagedCheckoutError::ValidationFailed))?;
        home_clone::download(&FirstDownload {
            repository: &repository_path,
            repository_url: &repository_url,
            branch: branch.as_deref(),
            vault_subdirectory: Some(subdirectory)
                .filter(|subdirectory| !subdirectory.as_os_str().is_empty()),
            credentials: credentials.as_ref(),
        })
        .map_err(classify_checkout_error)?;
    }

    let branch = match branch {
        Some(branch) => branch,
        None => resolve_checked_out_branch(&repository_path).map_err(|_| {
            // The path is for the operator's log only: the message below
            // reaches every client through the Vault's status (#323).
            warn!(
                repository_path = %repository_path.display(),
                "cannot determine the checked-out branch of an existing Git checkout"
            );
            VaultWorkError::new(
                "existing_git_branch_unresolved",
                "cannot determine the currently checked-out branch of this Vault's Git checkout",
                false,
            )
        })?,
    };

    let sync_config = ManagedSyncConfig {
        repository_path,
        vault_path,
        repository_url,
        branch,
        mode: sync_mode,
        credentials,
        author_name,
        author_email,
    };
    let outcome =
        synchronize_managed_checkout(&sync_config, ledger).map_err(classify_sync_error)?;
    Ok(if first_download {
        ManagedGitOutcome::Pulled
    } else {
        outcome.into()
    })
}

/// Why a recovery-branch publish published nothing, with the branch it was
/// for when the turn got far enough to know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryFailure {
    pub branch: Option<String>,
    pub error: VaultWorkError,
}

impl From<VaultWorkError> for RecoveryFailure {
    fn from(error: VaultWorkError) -> Self {
        Self {
            branch: None,
            error,
        }
    }
}

/// One recovery-branch publish, as the executor publishes it (ADR-30).
pub type RecoveryResult = Result<RecoveryPublication, RecoveryFailure>;

/// Publish a managed-Git Vault's side of a sync conflict to its recovery
/// branch (ADR-30).
///
/// Reuses the checkout that is already there, like
/// [`run_managed_git_commit_turn`], and never clones: a Vault that reached a
/// conflict has one. Carries the Vault's credentials, unlike a commit,
/// because the push talks to the remote.
///
/// Must run from `spawn_blocking`.
pub fn run_managed_recovery_turn(
    config: &ManagedGitTurnConfig,
    lease: &ManagedCheckoutLease,
    ledger: &WriteLedger,
) -> RecoveryResult {
    if config.mode != VaultGitMode::TwoWay {
        return Err(recovery_mode_error().into());
    }
    let credentials = config
        .credentials
        .as_ref()
        .map(|credentials| ManagedHttpsCredentials {
            username: credentials.username.clone(),
            token: credentials.token.clone(),
        });
    let request = ManagedCheckoutRequest {
        state_directory: config.state_directory.clone(),
        vault_id: config.vault_id,
        repository_url: config.repository_url.clone(),
        branch: config.branch.clone(),
        vault_subdirectory: config.vault_subdirectory.clone(),
        credentials: credentials.clone(),
    };
    let checkout = reuse_existing_checkout(lease, &request)
        .map_err(classify_checkout_error)?
        .ok_or_else(|| classify_sync_error(ManagedSyncError::Validation))?;
    publish(
        &ManagedSyncConfig {
            repository_path: checkout.repository_path,
            vault_path: checkout.vault_path,
            repository_url: config.repository_url.clone(),
            branch: checkout.resolved_branch,
            mode: ManagedSyncMode::TwoWay,
            credentials,
            author_name: config.author_name.clone(),
            author_email: config.author_email.clone(),
        },
        checkout.vault_folder_missing,
        config.vault_id,
        ledger,
    )
}

/// Publish an `ExistingGit` Two-way Vault's side of a sync conflict to its
/// recovery branch (ADR-30). The branch is resolved the way
/// [`run_existing_git_remote_turn`] resolves it, so the recovery branch is
/// named after the same branch the sync that conflicted used.
///
/// Must run from `spawn_blocking`.
#[allow(clippy::too_many_arguments)] // The remote turn's inputs plus the Vault ID.
pub fn run_existing_git_recovery_turn(
    repository_path: PathBuf,
    vault_path: PathBuf,
    repository_url: Option<String>,
    branch: Option<String>,
    credentials: Option<HttpsCredentials>,
    author_name: String,
    author_email: String,
    vault_id: VaultId,
    ledger: &WriteLedger,
) -> RecoveryResult {
    let Some(repository_url) = repository_url else {
        return Err(classify_sync_error(ManagedSyncError::Validation).into());
    };
    let branch = match branch {
        Some(branch) => branch,
        None => resolve_checked_out_branch(&repository_path).map_err(|_| {
            VaultWorkError::new(
                "existing_git_branch_unresolved",
                "cannot determine the currently checked-out branch of this Vault's Git checkout",
                false,
            )
        })?,
    };
    publish(
        &ManagedSyncConfig {
            repository_path,
            vault_path,
            repository_url,
            branch,
            mode: ManagedSyncMode::TwoWay,
            credentials: credentials.map(|credentials| ManagedHttpsCredentials {
                username: credentials.username,
                token: credentials.token,
            }),
            author_name,
            author_email,
        },
        false,
        vault_id,
        ledger,
    )
}

fn publish(
    config: &ManagedSyncConfig,
    vault_folder_missing: bool,
    vault_id: VaultId,
    ledger: &WriteLedger,
) -> RecoveryResult {
    publish_recovery_branch(config, vault_folder_missing, vault_id, ledger).map_err(|error| {
        RecoveryFailure {
            branch: Some(recovery_branch_name(&config.branch, vault_id)),
            error: classify_sync_error(error),
        }
    })
}

/// The failure [`run_managed_recovery_turn`] reports when handed a mode that
/// has no recovery branch. A caller bug: admission requires a Two-way Vault,
/// and the existing-checkout turn is only ever planned for one.
fn recovery_mode_error() -> VaultWorkError {
    VaultWorkError::new(
        "vault_recovery_mode_has_no_branch",
        "recovery branch requested for a Vault that is not in Two-way mode",
        false,
    )
}

/// The branch currently checked out at `repository_path`, used by
/// [`run_existing_git_remote_turn`] when an `ExistingGit` Vault has no
/// configured `branch`. Fails rather than guessing on a detached HEAD or an
/// unreadable repository — `repository_path` is a directory the operator
/// controls and could change at any time, not a Hatchdoor-owned clone whose
/// shape this process can assume.
fn resolve_checked_out_branch(repository_path: &Path) -> Result<String, ()> {
    let repository = git2::Repository::open(repository_path).map_err(|_| ())?;
    let head = repository.head().map_err(|_| ())?;
    if !head.is_branch() {
        return Err(());
    }
    head.shorthand().map(str::to_owned).map_err(|_| ())
}

/// Classify a checkout failure. `retryable` decides whether the scheduler
/// backs off and retries automatically or waits for the normal schedule, a
/// manual retry, a configuration change, or a restart.
///
/// `pub(crate)`: also used by `vault_executor::dispatch_git_turn_with`
/// to classify a lease-acquisition failure at dispatch time (before
/// `run_managed_git_turn` runs), so both classify the same
/// `ManagedCheckoutError` the same way instead of duplicating this table.
pub(crate) fn classify_checkout_error(error: ManagedCheckoutError) -> VaultWorkError {
    use ManagedCheckoutError::*;
    let (code, retryable) = match error {
        StateDirectoryUnavailable => ("managed_git_state_directory_unavailable", false),
        // Contention on the process-lifetime lock. `ManagedGitScheduler`
        // holds this Vault's lease for as long as it stays active in this
        // process (see `ManagedGitScheduler::take_or_acquire_checkout_lease`),
        // so reaching this from a normal turn means another process (or a
        // concurrent Hatchdoor instance) holds it; worth a bounded automatic
        // retry.
        OwnershipUnavailable => ("managed_git_checkout_busy", true),
        UnsafeRepositoryUrl => ("managed_git_unsafe_url", false),
        // A preserved-and-rejected structural mismatch (unknown directory,
        // escaping symlink, or leftovers the next acquisition could not
        // delete) — needs a human, not a blind retry. An ordinary
        // interrupted acquisition never reaches here: the next attempt
        // discards its own leftovers and clones again (#322).
        DestinationInvalid => ("managed_git_destination_invalid", false),
        CloneFailed => ("managed_git_remote_unreachable", true),
        AuthenticationFailed => ("managed_git_authentication_failed", false),
        // Only the remote or the Vault's settings can fix it, so retrying on
        // backoff would download the whole repository again each time (#638).
        BranchNotFound => ("managed_git_branch_not_found", false),
        // The same: only a change to the remote's history lets it through.
        FileTooLarge => ("managed_git_file_too_large", false),
        ValidationFailed => ("managed_git_validation_failed", false),
        AtomicInstallFailed(_) => ("managed_git_install_failed", false),
        SetAsideFailed(_) => ("managed_git_set_aside_failed", false),
    };
    VaultWorkError::new(code, error.to_string(), retryable)
}

/// The Git status code a sync that hit a merge conflict reports, and the one
/// state a recovery branch can be published from (ADR-30).
pub const CONFLICT_CODE: &str = "managed_git_conflict";

/// Classify a synchronization failure. See [`classify_checkout_error`] for
/// the retryable/non-retryable split rationale.
///
/// `message` is computed from `error` before the match below moves its
/// `DirtyWorkingCopy`/`Conflict`/`LocalCommits` fields out into structured
/// `detail` — `Display` renders the same text either way, so `message` is
/// unaffected by carrying the same data a second time as `detail`.
fn classify_sync_error(error: ManagedSyncError) -> VaultWorkError {
    use ManagedSyncError::*;
    let message = error.to_string();
    let left_files_out = matches!(
        error,
        LeftOutTooLarge { .. }
            | LeftOutUnreadable { .. }
            | LeftOutRepository { .. }
            | UnsupportedFileNames { .. }
    );
    let (code, retryable, detail) = match error {
        Validation => ("managed_git_validation_failed", false, None),
        DirtyWorkingCopy { files } => (
            "managed_git_dirty_working_copy",
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        LocalCommits { ahead } => (
            "managed_git_pull_only_local_commits",
            false,
            Some(VaultWorkErrorDetail::LocalCommitsAhead(ahead)),
        ),
        Conflict { files } => (
            CONFLICT_CODE,
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        // The bounded fetch-integrate-push replay inside
        // `synchronize_managed_checkout` already absorbed a couple of
        // immediate retries; reaching here means the race is still live,
        // which is exactly the kind of transient condition backoff exists
        // for.
        PushRace => ("managed_git_push_race_exhausted", true, None),
        // A protected branch or a hook says no on every attempt until
        // someone changes the remote's rules, so retrying is pointless.
        PushRejected { .. } => ("managed_git_push_rejected", false, None),
        OperationInProgress { files } => (
            "managed_git_operation_in_progress",
            false,
            (!files.is_empty()).then_some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        // Both come only from a recovery-branch publish (ADR-30), which
        // reports them on the Vault's recovery status, never as its Git
        // status: the conflict they are about stays the Vault's failure.
        RecoveryDiverged => ("managed_git_recovery_diverged", false, None),
        RecoveryRejected { .. } => ("managed_git_recovery_push_rejected", false, None),
        Authentication => ("managed_git_authentication_failed", false, None),
        Remote => ("managed_git_remote_unreachable", true, None),
        // The file stays too large on every attempt, and a refused fetch
        // would download everything ahead of it again each time (#863).
        FileTooLarge { files } => (
            "managed_git_file_too_large",
            false,
            (!files.is_empty()).then_some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        // Everything else committed and synchronized; these files wait for
        // someone to move, shrink (#890) or rename (#638) them, or to let
        // Hatchdoor open them (#969), which no retry can do.
        LeftOutTooLarge { files } => (
            "managed_git_file_too_large",
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        UnsupportedFileNames { files } => (
            "managed_git_unsupported_file_names",
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        LeftOutUnreadable { files } => (
            "managed_git_unreadable_files",
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(files)),
        ),
        LeftOutRepository { folders } => (
            "managed_git_nested_repository",
            false,
            Some(VaultWorkErrorDetail::AffectedPaths(folders)),
        ),
    };
    let mut work_error = VaultWorkError::new(code, message, retryable);
    if left_files_out {
        work_error = work_error.after_completing_the_rest();
    }
    match detail {
        Some(detail) => work_error.with_detail(detail),
        None => work_error,
    }
}

/// True for a published Git failure that only a turn talking to the remote
/// can clear: a successful commit turn proves the local checkout is healthy,
/// and says nothing about a conflict with the remote, a refused push, or a
/// remote that cannot be reached. The executor keeps such a failure
/// published across commit turns so it stays visible until a sync resolves
/// it (#323). Every code here is produced only by [`classify_sync_error`] or
/// [`classify_checkout_error`] for a remote operation, never by a commit turn,
/// with one exception: any turn reports `managed_git_file_too_large` for a
/// file it left out, which is no failure of the remote. The executor tells
/// that one by its message (#890).
pub(crate) fn is_remote_only_failure(code: &str) -> bool {
    matches!(
        code,
        "managed_git_conflict"
            | "managed_git_push_rejected"
            | "managed_git_push_race_exhausted"
            | "managed_git_remote_unreachable"
            | "managed_git_authentication_failed"
            | "managed_git_branch_not_found"
            | "managed_git_file_too_large"
            | "managed_git_pull_only_local_commits"
    )
}

#[derive(Clone, Copy)]
struct ScheduleState {
    next_attempt: Instant,
    backoff: Option<Duration>,
}

/// One tracked Vault's schedule and, once obtained, its held checkout
/// lease — kept in the *same* map entry, behind the *same* mutex, so a
/// removal ([`ManagedGitScheduler::deactivate`]) and a check-then-store of
/// the lease ([`ManagedGitScheduler::keep_checkout_lease`]) can never
/// interleave. Splitting these into two independently locked maps was
/// exactly issue #95's reopened race: a `deactivate` running between
/// `keep_checkout_lease`'s tracked-check and its insert could leave a
/// lease stored for a Vault `deactivate` had already stopped tracking,
/// leaking its OS-level lock indefinitely.
struct VaultScheduleEntry {
    schedule: ScheduleState,
    /// This Vault's own poll interval (issue #97's reopening finding 2),
    /// read from `VaultSource::ManagedGit::poll_interval_secs` at
    /// [`ManagedGitScheduler::activate`] time and clamped there to
    /// [`MAX_POLL_INTERVAL`] — that call is the only writer, which is what
    /// lets every `Instant::now() + poll_interval` in this module be a plain
    /// addition rather than a checked one.
    ///
    /// Mostly independent of `schedule`: an interval change never resets an
    /// in-progress backoff or a held checkout lease. It does reach
    /// `schedule.next_attempt`, but in one direction only — see
    /// [`ManagedGitScheduler::activate`] for why a shortened interval has to
    /// move the attempt already armed and a lengthened one must not.
    poll_interval: Duration,
    lease: Option<ManagedCheckoutLease>,
    /// This Vault's last interval-arming turn, restored from durable state at
    /// activation and refreshed by every later turn. Held here purely so a
    /// status read is a memory read: the file is consulted once per
    /// activation, never per request.
    last_completed: Option<GitTurnRecord>,
}

/// One Vault's polling clock, as wall-clock instants a status read can
/// render.
///
/// `last_checked_at` is when this Vault's last interval-arming turn
/// *finished*, whether it succeeded or failed — a failed check is still a
/// check, and the Vault's own Git status already says which it was. `None`
/// until the first one completes.
///
/// `next_attempt_at` is always known for a tracked Vault, because a Vault
/// that has never completed a turn is due immediately rather than
/// unscheduled. It is derived from the in-memory countdown, so it stays
/// honest for a manual sync or a backoff, neither of which is durable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitPollingClock {
    pub last_checked_at: Option<SystemTime>,
    pub next_attempt_at: SystemTime,
}

/// Decides *when* to request `VaultWorkKind::Git` for each active managed-Git
/// Vault: that Vault's own configured poll interval (see
/// [`Self::activate`]), an immediate manual Sync/Retry-now, or a bounded
/// exponential backoff after a transient failure.
///
/// One instance drives every managed-Git Vault in the process — mirroring
/// the coordinator's own single-worker design, this adds no per-Vault
/// execution lane (ADR-13).
///
/// Also owns each active Vault's [`ManagedCheckoutLease`] for the Vault's
/// entire active lifetime in this process (issue #95): the lease is
/// obtained lazily by the first turn that needs it
/// ([`Self::take_or_acquire_checkout_lease`]), handed back after every turn
/// ([`Self::keep_checkout_lease`]), and dropped — releasing the underlying
/// OS-level lock — only by [`Self::deactivate`]. This is what makes the
/// checkout ownership boundary process-lifetime rather than turn-scoped: a
/// second process (or a concurrent Hatchdoor instance) cannot acquire the
/// same lock in the gap between two scheduled turns. The schedule and the
/// lease share one [`VaultScheduleEntry`] behind one `Mutex`, so a
/// concurrent `deactivate` (the coordinator's own doc comment on
/// `drain_vault` confirms an in-flight turn is never force-cancelled, so
/// this is the designed-for case, not an edge case) can never race a turn
/// handing its lease back — see [`VaultScheduleEntry`].
pub struct ManagedGitScheduler {
    coordinator: VaultWorkCoordinator,
    entries: Mutex<BTreeMap<VaultId, VaultScheduleEntry>>,
    /// Where a Vault's last interval-arming turn is remembered across
    /// restarts. `None` is the process-local schedule
    /// [`Self::without_durable_state`] builds.
    state: Option<Arc<VaultRuntimeStateStore>>,
}

impl ManagedGitScheduler {
    /// A scheduler that forgets every schedule when the process ends, for
    /// callers with nowhere durable to write: every restart re-arms each
    /// Vault immediately, which is precisely the behavior
    /// [`Self::with_state_store`] exists to remove. Named so no call site can
    /// opt out of remembering without saying so.
    pub fn without_durable_state(coordinator: VaultWorkCoordinator) -> Self {
        Self {
            coordinator,
            entries: Mutex::new(BTreeMap::new()),
            state: None,
        }
    }

    /// The production constructor: schedules survive a restart because each
    /// interval-arming turn is remembered in `state`.
    pub fn with_state_store(
        coordinator: VaultWorkCoordinator,
        state: Arc<VaultRuntimeStateStore>,
    ) -> Self {
        Self {
            coordinator,
            entries: Mutex::new(BTreeMap::new()),
            state: Some(state),
        }
    }

    /// Register a Vault so it participates in scheduled polling, due
    /// immediately, using `poll_interval` for its daily-equivalent re-arm
    /// (see [`Self::record_outcome`]). Re-activating an already-tracked Vault
    /// preserves its schedule state — an in-progress backoff and any held
    /// checkout lease are never disturbed — but `poll_interval` is always
    /// applied, even to an already-tracked Vault (issue #97's reopening
    /// finding 2), so the interval update and schedule-state preservation are
    /// handled as two independent concerns rather than both being gated by
    /// "already tracked."
    ///
    /// The interval also reaches the attempt already armed, but only ever to
    /// bring it forward, and only when that attempt is the poll interval's
    /// rather than a backoff's — see the comment on the re-arm itself below
    /// for why each of those halves is there. In practice only a definition
    /// edit gets that far: `reconcile()` skips an unchanged Vault before
    /// calling this at all, so the already-tracked path is the edit path, not
    /// something every reconcile pass runs.
    ///
    /// Not *quite* idempotent on the armed attempt, and deliberately not
    /// claimed to be: `record_outcome` stamps `completed_at` before taking the
    /// lock and arms `next_attempt` after it, so re-activating at an unchanged
    /// interval re-derives a deadline earlier by that gap and `min` adopts it.
    /// The shift is the width of a lock acquisition, and `sync_now`/`retry_now`
    /// take this path on every call; nothing downstream can resolve it, since
    /// the tick samples at [`DEFAULT_TICK_INTERVAL`].
    pub fn activate(&self, vault_id: VaultId, poll_interval: Duration) {
        // Bound the interval once, here, rather than checking every addition
        // it later feeds. See [`MAX_POLL_INTERVAL`]: this call is the only
        // writer of `VaultScheduleEntry::poll_interval`, so clamping on the
        // way in is what makes the rest of the module's `Instant + interval`
        // arithmetic safe — including `record_outcome`'s, which runs under the
        // `entries` lock and would poison it for every Vault on overflow.
        let poll_interval = poll_interval.min(MAX_POLL_INTERVAL);
        // Read and parse the state file before taking the lock. `tick` takes
        // the same lock on every pass, and activating a collection of N
        // Vaults would otherwise hold it across N whole-file parses at
        // startup — the same reason `record_outcome` writes outside it.
        // Wasted for an already-tracked Vault, which is the rarer path and
        // costs one read of a file measured in Vaults, not notes.
        let restored = self.restored_schedule(vault_id, poll_interval);
        let mut entries = self.entries.lock().expect("managed Git scheduler poisoned");
        match entries.entry(vault_id) {
            std::collections::btree_map::Entry::Occupied(mut occupied) => {
                let entry = occupied.get_mut();
                entry.poll_interval = poll_interval;
                // A shortened interval has to reach the attempt already
                // armed, not just the one after it: an operator shortens the
                // interval *for* the next check, and a Vault that had a long
                // interval armed would otherwise serve the whole of it out
                // before the edit had any visible effect. `min` is what keeps
                // this to a shortening — a lengthened interval leaves the
                // nearer deadline where it is rather than pushing the Vault
                // out — and the backoff guard is what keeps an in-progress
                // transient retry, which is not on the interval at all, from
                // being re-armed as though it were.
                if entry.schedule.backoff.is_none()
                    && let Some(record) = &entry.last_completed
                    && let Some(wait) = remaining_wait(record.completed_at, poll_interval)
                {
                    entry.schedule.next_attempt =
                        entry.schedule.next_attempt.min(Instant::now() + wait);
                }
            }
            std::collections::btree_map::Entry::Vacant(vacant) => {
                let (next_attempt, last_completed) = restored;
                vacant.insert(VaultScheduleEntry {
                    schedule: ScheduleState {
                        next_attempt,
                        backoff: None,
                    },
                    poll_interval,
                    lease: None,
                    last_completed,
                });
            }
        }
    }

    /// When a newly tracked Vault's first turn is due: one poll interval
    /// after the last interval-arming turn this Vault is remembered to have
    /// completed, or immediately when there is no usable record — a Vault
    /// that has never synced, a lost or unreadable state file, or a build
    /// that cannot read the one it found.
    ///
    /// The remembered time is wall clock, because that is the only clock that
    /// survives a restart; the deadline it produces is then held as an
    /// `Instant`, so the countdown itself cannot be disturbed by the host
    /// clock moving while the process runs.
    fn restored_schedule(
        &self,
        vault_id: VaultId,
        poll_interval: Duration,
    ) -> (Instant, Option<GitTurnRecord>) {
        let now = Instant::now();
        let Some(state) = &self.state else {
            return (now, None);
        };
        let Some(record) = state.last_git_turn(vault_id) else {
            return (now, None);
        };
        // A record whose time cannot be reasoned from is no record: it is not
        // one to publish a `last_checked_at` from either, so the Vault comes
        // back as one that has never checked rather than one reporting a time
        // from a clock nobody trusts. (A stamp in the future means the host
        // clock moved; treating it as unknown is what keeps this Vault's next
        // turn from being delayed by the skew.)
        let Some(wait) = remaining_wait(record.completed_at, poll_interval) else {
            return (now, None);
        };
        (now + wait, Some(record))
    }

    /// This Vault's last remembered interval-arming turn, if any. Activation
    /// uses it to republish the Git status the previous process had reached,
    /// which a fresh process would otherwise report as a blank `pending`
    /// until the next scheduled turn.
    pub fn remembered_turn(&self, vault_id: VaultId) -> Option<GitTurnRecord> {
        self.entries
            .lock()
            .expect("managed Git scheduler poisoned")
            .get(&vault_id)
            .and_then(|entry| entry.last_completed.clone())
    }

    /// Whether the turn a restart or a resume would republish for this Vault
    /// is a failure. Read from the durable record, which a disabled Vault has
    /// too.
    pub(crate) fn remembers_a_failure(&self, vault_id: VaultId) -> bool {
        self.state
            .as_ref()
            .and_then(|state| state.last_git_turn(vault_id))
            .is_some_and(|record| matches!(record.outcome, GitTurnOutcome::Failed { .. }))
    }

    /// This Vault's polling clock, or `None` when it is not tracked (a
    /// `Local` Vault, or one that is disabled or disconnected).
    pub fn polling_clock(&self, vault_id: VaultId) -> Option<GitPollingClock> {
        let entries = self.entries.lock().expect("managed Git scheduler poisoned");
        let entry = entries.get(&vault_id)?;
        Some(GitPollingClock {
            last_checked_at: entry
                .last_completed
                .as_ref()
                .map(|record| record.completed_at),
            next_attempt_at: SystemTime::now()
                + entry
                    .schedule
                    .next_attempt
                    .saturating_duration_since(Instant::now()),
        })
    }

    /// Stop tracking a Vault (disabled, disconnected, or retired). Any
    /// coordinator-side pending work is discarded separately by
    /// `VaultWorkCoordinator::drain_vault`. Removing the entry also drops
    /// any checkout lease held for this Vault, releasing its OS-level lock
    /// immediately so a later re-acquisition — a genuine process restart, or
    /// this same process reconnecting the Vault — succeeds. Because removal
    /// happens in the same locked critical section
    /// [`Self::keep_checkout_lease`] uses to check-then-store a lease, a
    /// turn's in-flight `keep_checkout_lease` call can never race this: it
    /// either finds the entry gone (and drops the lease it was holding
    /// instead of storing it) or completes its store before this removal
    /// runs (and the lease it stored is removed, and dropped, right here).
    pub fn deactivate(&self, vault_id: VaultId) {
        self.entries
            .lock()
            .expect("managed Git scheduler poisoned")
            .remove(&vault_id);
    }

    /// Drop this Vault's durable record, for a Vault leaving the collection
    /// (see [`VaultRuntimeStateStore::forget`]) or one whose repository,
    /// branch or folder changed (#802), or whose Git mode changed so that its
    /// last sync says nothing about the new one, or whose last sync failed for
    /// a passing reason (#968). The next turn after a restart or a resume is
    /// then due at once. Distinct from [`Self::deactivate`], which also runs when a
    /// Vault is merely disabled and must keep its schedule.
    ///
    /// A failure is logged rather than propagated: pruning is housekeeping,
    /// and a disconnect that already succeeded must not be reported as failed
    /// because a disposable file could not be rewritten.
    pub fn forget_persisted_state(&self, vault_id: VaultId) {
        let Some(state) = &self.state else {
            return;
        };
        if let Err(message) = state.forget(vault_id) {
            warn!(%vault_id, %message, "could not forget a Vault's remembered Git turn");
        }
    }

    /// Obtain the checkout lease a turn for `vault_id` should use: the lease
    /// already held from a previous turn in this process, if any, or a
    /// freshly acquired one otherwise (the first turn since this Vault was
    /// activated, or since a previous acquisition failed and was never
    /// stored).
    ///
    /// Takes the lease out of the tracked entry for the duration of the
    /// caller's turn — pass it back with [`Self::keep_checkout_lease`] once
    /// the turn completes so it stays held across turns instead of being
    /// dropped (and its OS-level lock released) at the end of each one.
    ///
    /// Reusing an already-held lease is a fast, non-blocking `Mutex`
    /// operation. Only the fallback first acquisition for a newly activated
    /// (or previously-failed-and-never-stored) Vault performs blocking,
    /// local-filesystem-only I/O (directory creation, opening and
    /// `flock`-ing the lock file) — bounded and one-time per Vault
    /// activation, so production calls this directly from the async
    /// dispatch path rather than requiring `spawn_blocking`.
    pub(crate) fn take_or_acquire_checkout_lease(
        &self,
        state_directory: PathBuf,
        vault_id: VaultId,
    ) -> Result<ManagedCheckoutLease, ManagedCheckoutError> {
        let held = {
            let mut entries = self.entries.lock().expect("managed Git scheduler poisoned");
            entries
                .get_mut(&vault_id)
                .and_then(|entry| entry.lease.take())
        };
        match held {
            Some(lease) => Ok(lease),
            None => ManagedCheckoutLease::acquire(state_directory, vault_id),
        }
    }

    /// Return a lease obtained from [`Self::take_or_acquire_checkout_lease`]
    /// so it stays held — and its OS-level lock stays exclusive to this
    /// process — across turns.
    ///
    /// Looks up and stores into the tracked entry inside one lock
    /// acquisition, atomically with [`Self::deactivate`]'s removal (both
    /// operate on the same `entries` mutex): if `vault_id` was deactivated
    /// while the turn holding this lease was in flight, the entry is gone by
    /// the time this runs, so `lease` is dropped here instead of stored,
    /// releasing the lock right away rather than leaking it for the rest of
    /// the process's life. There is no window between "check tracked" and
    /// "store the lease" for a concurrent `deactivate` to land in.
    pub(crate) fn keep_checkout_lease(&self, vault_id: VaultId, lease: ManagedCheckoutLease) {
        let mut entries = self.entries.lock().expect("managed Git scheduler poisoned");
        if let Some(entry) = entries.get_mut(&vault_id) {
            entry.lease = Some(lease);
        }
        // else: `vault_id` is no longer tracked — `lease` is dropped here,
        // while still holding `entries`' lock, releasing the OS lock.
    }

    /// Test-only observation of a tracked Vault's currently stored interval.
    /// `entries` is private and behind a `Mutex`, so a cross-module
    /// end-to-end test (e.g. `handlers/vaults.rs`'s edit-path regression
    /// test for issue #97's reopening finding 2) has no other way to prove
    /// an edit actually reached the live scheduler without either
    /// duplicating this module's internal state or waiting on real
    /// wall-clock scheduling.
    #[cfg(test)]
    pub(crate) fn poll_interval_for_test(&self, vault_id: VaultId) -> Option<Duration> {
        self.entries
            .lock()
            .expect("managed Git scheduler poisoned")
            .get(&vault_id)
            .map(|entry| entry.poll_interval)
    }

    /// Test-only observation of a tracked Vault's currently armed
    /// `next_attempt`, so a cross-module test can prove an interval update
    /// left an in-progress backoff untouched. See
    /// [`Self::poll_interval_for_test`].
    #[cfg(test)]
    pub(crate) fn next_attempt_for_test(&self, vault_id: VaultId) -> Option<Instant> {
        self.entries
            .lock()
            .expect("managed Git scheduler poisoned")
            .get(&vault_id)
            .map(|entry| entry.schedule.next_attempt)
    }

    /// Request an immediate turn for exactly one Vault, bypassing its
    /// schedule. Registers the Vault if it was not already tracked, so a
    /// manual sync can never be silently dropped — `poll_interval` is the
    /// value that registration (or an already-tracked Vault's refreshed
    /// interval, per [`Self::activate`]) uses; callers already have the
    /// Vault's current definition in hand (e.g. `handlers/vaults.rs`'s
    /// manual control endpoint, which reads it off the same definition it
    /// just validated is `ManagedGit`). Coalesces with any already-pending
    /// Git turn for that Vault.
    pub fn sync_now(&self, vault_id: VaultId, poll_interval: Duration) -> ScheduleResult {
        self.activate(vault_id, poll_interval);
        self.coordinator.request(vault_id, VaultWorkKind::Git)
    }

    /// Same admitted operation as [`Self::sync_now`]; kept as a distinctly
    /// named entry point because "retry a failed Vault" and "sync a healthy
    /// one" are different user intents even though both resolve to the same
    /// coordinator request.
    pub fn retry_now(&self, vault_id: VaultId, poll_interval: Duration) -> ScheduleResult {
        self.sync_now(vault_id, poll_interval)
    }

    /// Record one Git turn's outcome and arm the next attempt: the daily
    /// interval after a success or a non-retryable failure (including
    /// authentication — it waits for a configuration change, a manual retry,
    /// a restart, or the normal schedule, never a blind backoff retry), or a
    /// bounded exponential backoff after a retryable (transient) failure.
    ///
    /// A no-op for a Vault no longer tracked (deactivated between request and
    /// outcome).
    pub fn record_outcome(
        &self,
        vault_id: VaultId,
        result: &Result<ManagedGitOutcome, VaultWorkError>,
    ) {
        let completed_at = SystemTime::now();
        // Built once, before the lock, and then used for both halves of
        // remembering this turn: the in-memory stamp a status read renders,
        // and the durable record a restart resumes from. The two must
        // describe the same turn.
        let record = remembered_record(result, completed_at);
        let arms_interval = {
            let mut entries = self.entries.lock().expect("managed Git scheduler poisoned");
            let Some(entry) = entries.get_mut(&vault_id) else {
                return;
            };
            let poll_interval = entry.poll_interval;
            // Whether this outcome armed the poll interval, as opposed to a
            // transient failure's backoff. Decided here, once, and then used
            // to gate both halves of remembering it.
            let arms_interval = {
                let schedule = &mut entry.schedule;
                match result {
                    Ok(_) => {
                        schedule.backoff = None;
                        schedule.next_attempt = Instant::now() + poll_interval;
                        true
                    }
                    Err(error) if error.retryable() => {
                        let next_backoff = schedule
                            .backoff
                            .map_or(BACKOFF_BASE, |previous| (previous * 2).min(BACKOFF_MAX));
                        schedule.backoff = Some(next_backoff);
                        schedule.next_attempt = Instant::now() + next_backoff;
                        false
                    }
                    Err(_) => {
                        schedule.backoff = None;
                        schedule.next_attempt = Instant::now() + poll_interval;
                        true
                    }
                }
            };
            if arms_interval {
                entry.last_completed = Some(record.clone());
            }
            arms_interval
        };
        // Outside the entries lock: this writes a file, and `tick` takes the
        // same lock on every pass.
        if arms_interval {
            self.remember(vault_id, record);
        } else {
            // What the record says is no longer this Vault's last sync: kept,
            // a restart or a resume would report an older healthy one and
            // wait out its interval (#968).
            self.forget_persisted_state(vault_id);
        }
    }

    /// Persist the outcome that just armed this Vault's interval, so a
    /// restart resumes the countdown instead of beginning a new one.
    ///
    /// Only interval-arming outcomes are remembered. A transient failure's
    /// backoff is deliberately process-local: it exists to throttle a
    /// condition that is usually gone by the next start, and a restart should
    /// retry at once rather than serve out a stale backoff it cannot verify.
    /// So such a failure also drops the record of the turn before it.
    ///
    /// A write failure is logged and dropped. The turn itself already
    /// happened, and the only cost of forgetting it is one extra turn after
    /// the next restart — never a reason to fail work that succeeded.
    fn remember(&self, vault_id: VaultId, record: GitTurnRecord) {
        let Some(state) = &self.state else {
            return;
        };
        if let Err(message) = state.record_git_turn(vault_id, record) {
            warn!(%vault_id, %message, "could not remember this Vault's Git turn; its schedule will restart from the next activation");
        }
    }

    /// Request a Git turn for every tracked Vault whose schedule is due as of
    /// `now`.
    ///
    /// Uses [`VaultWorkCoordinator::request_if_idle`] rather than
    /// [`VaultWorkCoordinator::request`], so a Vault whose Git turn is
    /// already active or already has a pending rerun queued is skipped.
    /// `request` only coalesces *duplicate* requests of an already-active
    /// turn into one guaranteed rerun — and that rerun would fire the instant
    /// the active turn's `execute` closure returns, before `record_outcome`
    /// (called from inside that same closure, once the turn's result is
    /// known) has a chance to arm backoff. A Git turn can easily outlast
    /// `DEFAULT_TICK_INTERVAL`, so an unconditional `request` here would
    /// pre-queue that zero-delay rerun on every tick during the active
    /// window, defeating backoff on every retryable failure. The skip is
    /// intentionally scoped to `tick()`'s own automatic due-check;
    /// [`Self::sync_now`]/[`Self::retry_now`] must still coalesce a manual
    /// request into the turn's one guaranteed rerun exactly as before — a
    /// user explicitly asking for a resync is not a case this skip should
    /// swallow.
    pub fn tick(&self, now: Instant) {
        let due = {
            let entries = self.entries.lock().expect("managed Git scheduler poisoned");
            entries
                .iter()
                .filter(|(_, entry)| entry.schedule.next_attempt <= now)
                .map(|(vault_id, _)| *vault_id)
                .collect::<Vec<_>>()
        };
        for vault_id in due {
            self.coordinator
                .request_if_idle(vault_id, VaultWorkKind::Git);
        }
    }

    /// The same due-check [`Self::tick`] applies, for exactly one Vault, run
    /// at the moment it is activated.
    ///
    /// Activation cannot simply wait for the next tick: a Vault that has
    /// never synced — one just added, or reconstructed with no remembered
    /// turn — would sit unsynced for up to `DEFAULT_TICK_INTERVAL` while the
    /// operator watches, and a newly created Vault has nothing to browse
    /// until its first turn lands. Nor can activation request
    /// unconditionally, which is what made every restart re-sync a Vault
    /// that was nowhere near due. Asking whether it is due answers both.
    ///
    /// Returns whether the turn was requested, so a caller can tell "started
    /// syncing" from "already up to date, waiting out its interval".
    pub fn request_if_due(&self, vault_id: VaultId) -> bool {
        let due = {
            let entries = self.entries.lock().expect("managed Git scheduler poisoned");
            entries
                .get(&vault_id)
                .is_some_and(|entry| entry.schedule.next_attempt <= Instant::now())
        };
        if due {
            self.coordinator
                .request_if_idle(vault_id, VaultWorkKind::Git);
        }
        due
    }
}

/// How long a Vault that last completed a turn at `completed_at` still has to
/// wait before its next one is due, under `poll_interval` — zero once the
/// interval has already elapsed.
///
/// The wall clock is the only clock that survives a restart or describes a
/// turn, so it is what the remembered record holds; a *deadline* held that way
/// would move with the host clock, so callers add this remaining wait to an
/// `Instant` instead. Returning the wait rather than the deadline is what lets
/// this bridge stay one function across both callers, which arm from different
/// `Instant`s: registration from the one it captured, the re-arm from `now`.
///
/// The addition itself is safe to leave unchecked because `poll_interval` is
/// clamped to [`MAX_POLL_INTERVAL`] on the way into the scheduler, and the
/// returned wait is never longer than the interval it came from.
///
/// `None` means `completed_at` is in the future, so the host clock moved and
/// the record's time cannot be reasoned from at all. Neither caller delays the
/// Vault by the skew: registration treats the record as unusable, and a
/// shortened interval leaves the armed attempt alone.
fn remaining_wait(completed_at: SystemTime, poll_interval: Duration) -> Option<Duration> {
    let elapsed = SystemTime::now().duration_since(completed_at).ok()?;
    Some(poll_interval.saturating_sub(elapsed))
}

/// One completed turn as it is remembered, in memory and on disk.
fn remembered_record(
    result: &Result<ManagedGitOutcome, VaultWorkError>,
    completed_at: SystemTime,
) -> GitTurnRecord {
    GitTurnRecord {
        completed_at,
        outcome: match result {
            Ok(ManagedGitOutcome::UpToDate) => GitTurnOutcome::UpToDate,
            Ok(ManagedGitOutcome::Synchronized | ManagedGitOutcome::Pulled) => {
                GitTurnOutcome::Synchronized
            }
            Err(error) => GitTurnOutcome::Failed {
                code: error.code().to_string(),
                message: error.message().to_string(),
            },
        },
    }
}

/// Spawn the periodic tick that keeps every tracked Vault's own configured
/// schedule (and any armed backoff) moving forward. `tick_interval` controls
/// how often the schedule is *checked*, not how often a Vault actually syncs
/// — keep it well below every Vault's own poll interval and `BACKOFF_BASE`.
/// Aborting the returned
/// handle is sufficient to stop it: the task holds no resources of its own
/// and issues no destructive operations, only coordinator requests, which
/// have their own independent shutdown draining.
pub fn spawn_scheduler_tick(
    scheduler: std::sync::Arc<ManagedGitScheduler>,
    tick_interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(tick_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            scheduler.tick(Instant::now());
        }
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use git2::{Repository, Signature};
    use tempfile::TempDir;
    use tokio::sync::Notify;

    use super::*;

    fn commit(repository: &Repository, path: &str, contents: &str) {
        let workdir = repository.workdir().expect("workdir");
        std::fs::write(workdir.join(path), contents).expect("write");
        let mut index = repository.index().expect("index");
        index.add_path(Path::new(path)).expect("stage");
        index.write().expect("write index");
        let tree = repository
            .find_tree(index.write_tree().expect("tree id"))
            .expect("tree");
        let signature = Signature::now("Test", "test@example.test").expect("signature");
        let parent = repository
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok());
        let parents = parent.iter().collect::<Vec<_>>();
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                "initial",
                &tree,
                &parents,
            )
            .expect("commit");
    }

    fn fixture(mode: VaultGitMode) -> (TempDir, ManagedGitTurnConfig) {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        let source_repository = Repository::init(&source).expect("source repository");
        std::fs::create_dir(source.join("vault")).expect("vault directory");
        commit(&source_repository, "vault/Home.md", "# Home\n");

        let remote = root.path().join("remote.git");
        Repository::init_bare(&remote).expect("bare remote");
        let mut origin = source_repository
            .remote("origin", remote.to_str().expect("remote path"))
            .expect("origin");
        origin
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("initial push");

        let state_directory = root.path().join("state");
        std::fs::create_dir(&state_directory).expect("state directory");
        (
            root,
            ManagedGitTurnConfig {
                vault_id: VaultId::generate().expect("Vault ID"),
                state_directory,
                repository_url: remote.to_string_lossy().into_owned(),
                branch: None,
                vault_subdirectory: Some(PathBuf::from("vault")),
                mode,
                credentials: None,
                author_name: "Hatchdoor".to_string(),
                author_email: "hatchdoor@example.test".to_string(),
            },
        )
    }

    #[test]
    fn run_managed_git_turn_acquires_then_synchronizes_a_fresh_pull_only_vault() {
        let (_root, config) = fixture(VaultGitMode::PullOnly);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");

        let outcome = run_managed_git_turn(&config, &lease, &WriteLedger::new())
            .expect("first turn acquires and syncs");

        assert_eq!(outcome, ManagedGitOutcome::UpToDate);
        assert!(
            config
                .state_directory
                .join("vaults")
                .join(config.vault_id.to_string())
                .join("repository")
                .join("vault/Home.md")
                .is_file()
        );
    }

    #[test]
    fn run_managed_git_turn_reuses_an_existing_checkout_on_a_later_turn() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        // The same held lease serves both turns, exactly like
        // `ManagedGitScheduler` reusing one lease across a Vault's turns in
        // production (issue #95) — `run_managed_git_turn` itself no longer
        // cares whether the lease it is lent is freshly acquired or already
        // held.
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first turn");

        let repository_root = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository");
        std::fs::write(repository_root.join("vault/Local.md"), "local\n").expect("local edit");

        let outcome = run_managed_git_turn(&config, &lease, &WriteLedger::new())
            .expect("second turn reuses the checkout");

        assert_eq!(outcome, ManagedGitOutcome::Synchronized);
    }

    fn checkout_folder(config: &ManagedGitTurnConfig) -> PathBuf {
        config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository")
    }

    fn remote_head(root: &TempDir) -> git2::Oid {
        Repository::open_bare(root.path().join("remote.git"))
            .expect("remote")
            .refname_to_id("refs/heads/master")
            .expect("remote head")
    }

    /// Commit whatever `change` does to the source repository's files, and
    /// push it.
    fn push_change(root: &TempDir, change: impl FnOnce(&Path)) {
        let source = root.path().join("source");
        change(&source);
        let repository = Repository::open(&source).expect("source");
        let mut index = repository.index().expect("index");
        index.update_all(["*"], None).expect("stage changes");
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .expect("stage additions");
        index.write().expect("write index");
        let tree = repository
            .find_tree(index.write_tree().expect("tree id"))
            .expect("tree");
        let signature = Signature::now("Test", "test@example.test").expect("signature");
        let parent = repository
            .head()
            .and_then(|head| head.peel_to_commit())
            .expect("parent");
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                "change",
                &tree,
                &[&parent],
            )
            .expect("commit");
        repository
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("push");
    }

    fn remove_vault_folder(source: &Path) {
        std::fs::write(source.join("Readme.md"), "elsewhere\n").expect("other file");
        std::fs::remove_dir_all(source.join("vault")).expect("remove the Vault folder");
    }

    fn put_vault_folder_back(source: &Path) {
        std::fs::create_dir(source.join("vault")).expect("Vault folder");
        std::fs::write(source.join("vault/Home.md"), "# Home again\n").expect("note");
    }

    /// #898: the commit that puts a removed subfolder back is pulled, and
    /// until then every turn reports the folder as it did before.
    #[test]
    fn a_sync_brings_back_a_vault_folder_an_earlier_sync_removed() {
        for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
            let (root, config) = fixture(mode);
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
            turn().expect("first turn");
            push_change(&root, remove_vault_folder);

            for sync in ["the one that removes it", "a later one"] {
                let error = turn().expect_err(sync);
                assert_eq!(error.code(), "managed_git_validation_failed", "{sync}");
                assert_eq!(error.message(), "managed checkout validation failed");
                assert!(!error.retryable());
            }
            let without_folder = remote_head(&root);
            push_change(&root, put_vault_folder_back);
            assert_ne!(remote_head(&root), without_folder);
            let restored = remote_head(&root);

            assert_eq!(
                turn().expect("the folder is back"),
                ManagedGitOutcome::Pulled,
                "{mode:?}"
            );
            assert_eq!(
                std::fs::read_to_string(checkout_folder(&config).join("vault/Home.md"))
                    .expect("note"),
                "# Home again\n"
            );
            assert_eq!(turn().expect("next turn"), ManagedGitOutcome::UpToDate);
            assert_eq!(remote_head(&root), restored, "nothing was pushed");
        }
    }

    /// #898: work made here before the folder went still reaches the remote,
    /// once the folder is back and not before.
    #[test]
    fn a_two_way_sync_pushes_nothing_until_the_vault_folder_is_back() {
        let (root, mut config) = fixture(VaultGitMode::TwoWay);
        config.vault_subdirectory = Some(PathBuf::from("vault/deep"));
        push_change(&root, |source| {
            std::fs::create_dir(source.join("vault/deep")).expect("deeper folder");
            std::fs::write(source.join("vault/deep/Note.md"), "note\n").expect("note");
        });
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
        turn().expect("first turn");
        // A commit the remote does not have, on a file that stays.
        let checkout = Repository::open(checkout_folder(&config)).expect("checkout");
        commit(&checkout, "vault/Home.md", "# Changed here\n");
        push_change(&root, |source| {
            std::fs::remove_dir_all(source.join("vault/deep")).expect("remove");
        });
        let without_folder = remote_head(&root);

        for _ in 0..2 {
            let error = turn().expect_err("the folder is gone");
            assert_eq!(error.code(), "managed_git_validation_failed");
            assert_eq!(remote_head(&root), without_folder, "nothing pushed");
        }

        push_change(&root, |source| {
            std::fs::create_dir(source.join("vault/deep")).expect("deeper folder");
            std::fs::write(source.join("vault/deep/Note.md"), "back\n").expect("note");
        });
        assert_eq!(turn().expect("back"), ManagedGitOutcome::Pulled);
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        let tree = remote
            .find_commit(remote_head(&root))
            .expect("pushed merge")
            .tree()
            .expect("tree");
        let read = |path: &str| {
            let entry = tree.get_path(Path::new(path)).expect("entry");
            remote
                .find_blob(entry.id())
                .expect("blob")
                .content()
                .to_vec()
        };
        assert_eq!(read("vault/Home.md"), b"# Changed here\n");
        assert_eq!(read("vault/deep/Note.md"), b"back\n");
    }

    /// #898: a folder deleted on this disk alone is no remote's doing. The
    /// turn neither records the deletion nor lets a remote commit bring the
    /// folder back with one file in it, which the next turn would commit as
    /// the deletion of all the others.
    #[test]
    fn a_vault_folder_deleted_here_is_never_committed_or_pushed_as_deletions() {
        for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
            let (root, config) = fixture(mode);
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
            turn().expect("first turn");
            std::fs::remove_dir_all(checkout_folder(&config).join("vault")).expect("delete");
            push_change(&root, |source| {
                std::fs::write(source.join("vault/New.md"), "new\n").expect("new note");
            });
            let remote = remote_head(&root);

            for _ in 0..2 {
                let error = turn().expect_err("the folder is gone");
                assert_eq!(error.code(), "managed_git_validation_failed");
            }
            assert_eq!(remote_head(&root), remote);
            assert!(!checkout_folder(&config).join("vault").exists());
        }
    }

    /// A commit can put a symbolic link in the place of the folder. It never
    /// lands, so the notes stay as they are and a later commit without the link
    /// comes in as usual (#1041).
    #[test]
    fn a_pulled_commit_that_makes_the_vault_folder_a_link_changes_nothing() {
        let (root, config) = fixture(VaultGitMode::TwoWay);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
        turn().expect("first turn");
        let target = root.path().join("elsewhere");
        std::fs::create_dir(&target).expect("outside folder");
        push_change(&root, |source| {
            remove_vault_folder(source);
            std::os::unix::fs::symlink(&target, source.join("vault")).expect("link");
        });
        let error = turn().expect_err("refused");
        assert_eq!(error.code(), "managed_git_validation_failed");
        let folder = checkout_folder(&config).join("vault");
        let there = std::fs::symlink_metadata(&folder).expect("still there");
        assert!(there.is_dir());
        push_change(&root, |source| {
            std::fs::remove_file(source.join("vault")).expect("remove link");
            put_vault_folder_back(source);
        });
        assert_eq!(turn(), Ok(ManagedGitOutcome::Pulled));
    }

    /// #898: only a missing folder is worth a fetch. A symbolic link that
    /// leaves the repository is refused before one, whether or not anything is
    /// at its other end.
    #[test]
    fn a_vault_folder_that_is_a_link_out_of_the_repository_is_refused_unfetched() {
        for target_exists in [true, false] {
            let (root, config) = fixture(VaultGitMode::TwoWay);
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
            turn().expect("first turn");
            let target = root.path().join("elsewhere");
            if target_exists {
                std::fs::create_dir(&target).expect("outside folder");
            }
            let folder = checkout_folder(&config).join("vault");
            std::fs::remove_dir_all(&folder).expect("remove the folder");
            std::os::unix::fs::symlink(&target, &folder).expect("link");
            let fetched = || {
                Repository::open(checkout_folder(&config))
                    .expect("checkout")
                    .refname_to_id("refs/remotes/origin/master")
                    .expect("fetched")
            };
            let before = fetched();
            push_change(&root, |source| {
                std::fs::write(source.join("README.md"), "changed").expect("change");
            });

            let error = turn().expect_err("refused");

            assert_eq!(error.code(), "managed_git_validation_failed");
            assert_eq!(fetched(), before, "nothing was fetched");
        }
    }

    /// #898: a commit can also remove the folder by putting a file in its
    /// place, or in its parent's.
    #[test]
    fn a_sync_brings_back_a_vault_folder_that_a_file_replaced() {
        for replaced in ["vault/deep", "vault"] {
            let (root, mut config) = fixture(VaultGitMode::TwoWay);
            config.vault_subdirectory = Some(PathBuf::from("vault/deep"));
            let add_folder = |source: &Path| {
                std::fs::create_dir_all(source.join("vault/deep")).expect("folder");
                std::fs::write(source.join("vault/deep/Note.md"), "note\n").expect("note");
            };
            push_change(&root, add_folder);
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
            turn().expect("first turn");
            push_change(&root, |source| {
                std::fs::remove_dir_all(source.join(replaced)).expect("remove");
                std::fs::write(source.join(replaced), "a file now\n").expect("file");
            });
            for _ in 0..2 {
                let error = turn().expect_err("no folder");
                assert_eq!(error.code(), "managed_git_validation_failed");
            }
            push_change(&root, |source| {
                std::fs::remove_file(source.join(replaced)).expect("remove file");
                add_folder(source);
            });

            assert_eq!(turn().expect("back"), ManagedGitOutcome::Pulled);
            assert!(
                checkout_folder(&config)
                    .join("vault/deep/Note.md")
                    .is_file()
            );
        }
    }

    /// #898: a conflict met while bringing the folder back is reported as one,
    /// and this Vault's side of it can be published like any other.
    #[test]
    fn a_conflict_while_the_vault_folder_is_missing_is_reported_and_recoverable() {
        let (root, config) = fixture(VaultGitMode::TwoWay);
        push_change(&root, |source| {
            std::fs::write(source.join("Shared.md"), "first\n").expect("shared file");
        });
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
        turn().expect("first turn");
        push_change(&root, remove_vault_folder);
        turn().expect_err("the folder is gone");
        let checkout = Repository::open(checkout_folder(&config)).expect("checkout");
        commit(&checkout, "Shared.md", "ours\n");
        push_change(&root, |source| {
            std::fs::write(source.join("Shared.md"), "theirs\n").expect("shared file");
            put_vault_folder_back(source);
        });
        let remote = remote_head(&root);

        for _ in 0..2 {
            let error = turn().expect_err("conflict");
            assert_eq!(error.code(), CONFLICT_CODE);
            assert_eq!(
                error.detail(),
                Some(&VaultWorkErrorDetail::AffectedPaths(vec![
                    "Shared.md".to_string()
                ]))
            );
            assert!(!checkout_folder(&config).join("vault").exists());
        }
        let published = run_managed_recovery_turn(&config, &lease, &WriteLedger::new())
            .expect("this side is published");

        assert_eq!(
            published.published_commit,
            checkout
                .head()
                .expect("HEAD")
                .target()
                .expect("commit")
                .to_string()
        );
        assert_eq!(remote_head(&root), remote, "the branch itself is untouched");
    }

    /// #898: a Pull-only Vault keeps commits made by hand, folder or not.
    #[test]
    fn a_pull_only_sync_without_its_vault_folder_still_refuses_local_commits() {
        let (root, config) = fixture(VaultGitMode::PullOnly);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
        turn().expect("first turn");
        push_change(&root, remove_vault_folder);
        turn().expect_err("the folder is gone");
        let checkout = Repository::open(checkout_folder(&config)).expect("checkout");
        commit(&checkout, "Mine.md", "mine\n");
        push_change(&root, put_vault_folder_back);

        let error = turn().expect_err("local commits");

        assert_eq!(
            error.detail(),
            Some(&VaultWorkErrorDetail::LocalCommitsAhead(1))
        );
    }

    /// #898: every other check still refuses a checkout with a missing folder
    /// before anything is fetched.
    #[test]
    fn a_missing_vault_folder_does_not_excuse_a_checkout_that_is_wrong_otherwise() {
        type Damage = fn(&Repository, &Path);
        let damages: [(&str, Damage); 3] = [
            ("branch", |checkout, _| {
                let head = checkout.head().expect("HEAD").target().expect("commit");
                checkout.set_head_detached(head).expect("detach HEAD");
            }),
            ("remote", |checkout, _| {
                checkout
                    .remote_set_url("origin", "https://example.test/other.git")
                    .expect("other remote");
            }),
            ("receipt", |_, vault_directory| {
                std::fs::remove_file(vault_directory.join(".hatchdoor-managed-checkout.json"))
                    .expect("remove receipt");
            }),
        ];
        for (what, damage) in damages {
            let (root, config) = fixture(VaultGitMode::TwoWay);
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            let turn = || run_managed_git_turn(&config, &lease, &WriteLedger::new());
            turn().expect("first turn");
            push_change(&root, remove_vault_folder);
            turn().expect_err("the folder is gone");
            let checkout = Repository::open(checkout_folder(&config)).expect("checkout");
            let fetched = || {
                checkout
                    .refname_to_id("refs/remotes/origin/master")
                    .expect("fetched")
            };
            let before = fetched();
            damage(
                &checkout,
                checkout_folder(&config).parent().expect("Vault directory"),
            );
            push_change(&root, put_vault_folder_back);

            let error = turn().expect_err(what);

            assert_eq!(error.code(), "managed_git_validation_failed", "{what}");
            assert_eq!(fetched(), before, "{what}: nothing was fetched");
        }
    }

    /// #898: with the folder missing there is nothing to commit, so a commit
    /// turn refuses, and an identity change sets the checkout aside as usual,
    /// unless it holds changes a commit there would refuse.
    #[test]
    fn a_checkout_without_its_vault_folder_can_be_set_aside() {
        for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
            let (root, mut config) = fixture(mode);
            {
                let lease =
                    ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                        .expect("lease");
                run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first turn");
                push_change(&root, |source| {
                    std::fs::rename(source.join("vault"), source.join("notes")).expect("rename");
                });
                run_managed_git_turn(&config, &lease, &WriteLedger::new())
                    .expect_err("the folder is gone");
                if mode == VaultGitMode::TwoWay {
                    let error = run_managed_git_commit_turn(&config, &lease, &WriteLedger::new())
                        .expect_err("nothing to commit in");
                    assert_eq!(error.code(), "managed_git_validation_failed");
                }
            }
            let retire = || {
                retire_managed_checkout(
                    &config.state_directory,
                    config.vault_id,
                    mode,
                    "Hatchdoor",
                    "hatchdoor@example.test",
                    |_| Ok(()),
                )
            };
            if mode == VaultGitMode::TwoWay {
                let outside = checkout_folder(&config).join("Outside.md");
                std::fs::write(&outside, "outside\n").expect("outside change");
                let error = retire().expect_err("work outside the folder is refused");
                assert_eq!(error.code(), "managed_git_dirty_working_copy");
                assert!(outside.is_file(), "nothing moved");
                std::fs::remove_file(outside).expect("remove");
            }

            let retired = retire().expect("set aside").expect("a checkout");

            assert!(!retired.committed);
            assert_eq!(retired.unpushed_commits, 0);
            assert!(!checkout_folder(&config).exists());
            config.vault_subdirectory = Some(PathBuf::from("notes"));
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("clones afresh");
            assert!(checkout_folder(&config).join("notes/Home.md").is_file());
        }
    }

    /// A managed Two-way Vault's commit turn commits the checkout's Vault
    /// drift and leaves the remote exactly where it was (#267). The remote is
    /// proved untouched from the far side: its own branch has not moved, and
    /// a commit pushed there before the turn is still absent locally.
    #[test]
    fn run_managed_git_commit_turn_commits_without_fetching_or_pushing() {
        let (root, config) = fixture(VaultGitMode::TwoWay);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("acquire the checkout");

        // Someone else pushes to the remote after the checkout exists.
        let actor = root.path().join("actor");
        let actor_repository =
            Repository::clone(&config.repository_url, &actor).expect("actor checkout");
        commit(&actor_repository, "vault/Theirs.md", "# theirs\n");
        actor_repository
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("actor push");
        let remote_head_before = Repository::open(root.path().join("remote.git"))
            .expect("open remote")
            .refname_to_id("refs/heads/master")
            .expect("remote master");

        let repository_root = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository");
        std::fs::write(repository_root.join("vault/Mine.md"), "mine\n").expect("local write");

        let outcome = run_managed_git_commit_turn(&config, &lease, &WriteLedger::new())
            .expect("the commit turn succeeds");
        assert_eq!(outcome, ManagedGitOutcome::Synchronized);

        let checkout = Repository::open(&repository_root).expect("open checkout");
        let head = checkout
            .head()
            .expect("HEAD")
            .peel_to_commit()
            .expect("HEAD commit");
        assert!(
            head.tree()
                .expect("tree")
                .get_path(Path::new("vault/Mine.md"))
                .is_ok(),
            "the local write is committed"
        );
        assert!(
            head.tree()
                .expect("tree")
                .get_path(Path::new("vault/Theirs.md"))
                .is_err(),
            "the commit turn never fetched"
        );
        assert_eq!(
            Repository::open(root.path().join("remote.git"))
                .expect("open remote")
                .refname_to_id("refs/heads/master")
                .expect("remote master"),
            remote_head_before,
            "the commit turn never pushed"
        );
    }

    /// An identity change sets the old checkout aside (#639): the note not yet
    /// committed is committed in it, the commit the remote lacks is counted,
    /// and the whole checkout moves under `retired-checkouts/`, so a turn
    /// for the new remote clones it afresh instead of failing validation.
    #[test]
    fn retiring_a_checkout_commits_its_notes_moves_it_aside_and_lets_a_new_remote_clone() {
        let (root, config) = fixture(VaultGitMode::TwoWay);
        let vault_directory = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string());
        {
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first clone");
        }
        std::fs::write(vault_directory.join("repository/vault/After.md"), "after\n")
            .expect("note not yet committed");

        let retired = retire_managed_checkout(
            &config.state_directory,
            config.vault_id,
            VaultGitMode::TwoWay,
            "Hatchdoor",
            "hatchdoor@example.test",
            |_| Ok(()),
        )
        .expect("set aside")
        .expect("there was a checkout");

        assert!(retired.committed);
        assert_eq!(retired.unpushed_commits, 1);
        assert!(
            retired.archive.starts_with(
                Path::new("vaults")
                    .join(config.vault_id.to_string())
                    .join("retired-checkouts")
            )
        );
        let state = config.state_directory.canonicalize().expect("state");
        let archived = Repository::open(state.join(&retired.archive).join("repository"))
            .expect("the archived checkout is a repository");
        let head = archived
            .head()
            .expect("HEAD")
            .peel_to_commit()
            .expect("commit");
        assert!(
            head.tree()
                .expect("tree")
                .get_path(Path::new("vault/After.md"))
                .is_ok(),
            "the note is committed in the archived checkout"
        );
        assert!(!vault_directory.join("repository").exists());
        assert!(
            !vault_directory
                .join(".hatchdoor-managed-checkout.json")
                .exists()
        );

        // The new identity: another remote holding the same history.
        let other_remote = root.path().join("other.git");
        git2::build::RepoBuilder::new()
            .bare(true)
            .clone(&config.repository_url, &other_remote)
            .expect("second remote");
        let next = ManagedGitTurnConfig {
            repository_url: other_remote.to_string_lossy().into_owned(),
            ..config.clone()
        };
        let lease = ManagedCheckoutLease::acquire(next.state_directory.clone(), next.vault_id)
            .expect("lease");
        run_managed_git_turn(&next, &lease, &WriteLedger::new())
            .expect("the new identity clones and syncs");
        std::fs::write(vault_directory.join("repository/vault/Next.md"), "next\n")
            .expect("next edit");
        assert_eq!(
            run_managed_git_turn(&next, &lease, &WriteLedger::new()).expect("next edit syncs"),
            ManagedGitOutcome::Synchronized
        );
    }

    /// An identity change whose save fails puts the set-aside checkout back,
    /// so the Vault keeps syncing the remote its definition still names.
    #[test]
    fn a_restored_checkout_is_back_in_place_and_still_syncs() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let checkout = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository");
        {
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first clone");
        }
        std::fs::write(checkout.join("vault/After.md"), "after\n").expect("note");
        let mut way = None;
        retire_managed_checkout(
            &config.state_directory,
            config.vault_id,
            VaultGitMode::TwoWay,
            "Hatchdoor",
            "hatchdoor@example.test",
            |route| {
                assert!(checkout.is_dir(), "noted before it moves");
                way = Some(route.clone());
                Ok(())
            },
        )
        .expect("set aside")
        .expect("there was a checkout");
        assert!(!checkout.exists());

        let way = way.expect("noted");
        put_clone_back(&config.state_directory, config.vault_id, &way, true, None)
            .expect("put back");

        let archives = checkout.with_file_name("retired-checkouts");
        assert_eq!(std::fs::read_dir(archives).expect("archives").count(), 0);
        assert!(checkout.join("vault/After.md").is_file());
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        assert_eq!(
            run_managed_git_turn(&config, &lease, &WriteLedger::new())
                .expect("the old identity still validates"),
            ManagedGitOutcome::Synchronized,
            "the commit made while setting it aside is pushed"
        );
    }

    /// A Vault whose first clone never landed has nothing to set aside.
    #[test]
    fn retiring_a_vault_without_a_checkout_does_nothing() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        assert_eq!(
            retire_managed_checkout(
                &config.state_directory,
                config.vault_id,
                VaultGitMode::TwoWay,
                "Hatchdoor",
                "hatchdoor@example.test",
                |_| Ok(()),
            )
            .expect("nothing to do"),
            None
        );
    }

    /// While a turn holds the Vault's lease, the checkout is in use, and
    /// setting it aside refuses with a retryable error, moving nothing.
    #[test]
    fn retiring_a_checkout_in_use_refuses_and_moves_nothing() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");
        run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first clone");

        let refused = retire_managed_checkout(
            &config.state_directory,
            config.vault_id,
            VaultGitMode::TwoWay,
            "Hatchdoor",
            "hatchdoor@example.test",
            |_| Ok(()),
        )
        .expect_err("the lease is held");

        assert_eq!(refused.code(), "managed_git_checkout_busy");
        assert!(refused.retryable());
        assert!(
            config
                .state_directory
                .join("vaults")
                .join(config.vault_id.to_string())
                .join("repository")
                .is_dir()
        );
    }

    /// When the old checkout's notes cannot be committed, nothing moves: the
    /// edit that asked for this must then be refused (#639).
    #[test]
    fn retiring_a_checkout_whose_notes_cannot_be_committed_moves_nothing() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let repository = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository");
        {
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first clone");
        }
        // A change outside the Vault folder is one a Vault commit refuses.
        std::fs::write(repository.join("Outside.md"), "outside\n").expect("outside change");

        let refused = retire_managed_checkout(
            &config.state_directory,
            config.vault_id,
            VaultGitMode::TwoWay,
            "Hatchdoor",
            "hatchdoor@example.test",
            |_| Ok(()),
        )
        .expect_err("the commit is refused");

        assert_eq!(refused.code(), "managed_git_dirty_working_copy");
        assert!(repository.join("Outside.md").is_file(), "nothing moved");
    }

    /// A checkout that no longer validates against its receipt cannot be
    /// committed in, so it is refused like one whose commit fails, instead
    /// of being set aside uncommitted with a report that reads as "nothing
    /// was left behind" (#802).
    #[test]
    fn retiring_a_checkout_that_does_not_validate_refuses_and_moves_nothing() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let vault_directory = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string());
        let repository = vault_directory.join("repository");
        {
            let lease =
                ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
                    .expect("lease");
            run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first clone");
        }
        std::fs::write(repository.join("vault/After.md"), "after\n").expect("pending note");
        let checkout = Repository::open(&repository).expect("checkout");
        let head = checkout.head().expect("HEAD").target().expect("commit");
        checkout.set_head_detached(head).expect("detach HEAD");

        let refused = retire_managed_checkout(
            &config.state_directory,
            config.vault_id,
            VaultGitMode::TwoWay,
            "Hatchdoor",
            "hatchdoor@example.test",
            |_| Ok(()),
        )
        .expect_err("a checkout that does not validate is refused");

        assert_eq!(refused.code(), "managed_git_validation_failed");
        assert!(!refused.retryable());
        assert!(repository.join("vault/After.md").is_file(), "nothing moved");
        assert!(
            vault_directory
                .join(".hatchdoor-managed-checkout.json")
                .is_file(),
            "the receipt stays with it"
        );
        assert!(!vault_directory.join("retired-checkouts").exists());
    }

    /// A managed Vault whose first clone has not landed has no Vault subtree
    /// to have changed, so its commit turn reports `UpToDate` rather than
    /// cloning one. Cloning is exactly the network call a commit turn must
    /// never make.
    #[test]
    fn run_managed_git_commit_turn_never_clones_a_missing_checkout() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");

        let outcome = run_managed_git_commit_turn(&config, &lease, &WriteLedger::new())
            .expect("a missing checkout is not a failure");

        assert_eq!(outcome, ManagedGitOutcome::UpToDate);
        assert!(
            !config
                .state_directory
                .join("vaults")
                .join(config.vault_id.to_string())
                .join("repository")
                .exists(),
            "nothing was cloned"
        );
    }

    /// A commit lands on `HEAD`, so a detached HEAD would put it on no branch
    /// at all and a HEAD other than the configured branch would put the
    /// Vault's history where the sync turn will never push from. Both are
    /// refused rather than committed onto.
    #[test]
    fn run_existing_git_commit_turn_refuses_a_head_that_is_not_the_vaults_branch() {
        let (root, _config) = fixture(VaultGitMode::TwoWay);
        let checkout = root.path().join("source");
        let vault_path = checkout.join("vault");
        std::fs::write(vault_path.join("Mine.md"), "mine\n").expect("local write");

        let wrong_branch = run_existing_git_commit_turn(
            checkout.clone(),
            vault_path.clone(),
            Some("release".to_string()),
            VaultGitMode::TwoWay,
            "Hatchdoor".to_string(),
            "hatchdoor@example.test".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("a checkout on another branch is not this Vault's history");
        assert_eq!(wrong_branch.code(), "managed_git_validation_failed");

        // Detach HEAD at the same commit and try again with no configured
        // branch, which is otherwise the "follow the operator" case.
        let repository = Repository::open(&checkout).expect("open checkout");
        let head = repository
            .head()
            .expect("HEAD")
            .peel_to_commit()
            .expect("HEAD commit")
            .id();
        repository.set_head_detached(head).expect("detach HEAD");

        let detached = run_existing_git_commit_turn(
            checkout,
            vault_path,
            None,
            VaultGitMode::TwoWay,
            "Hatchdoor".to_string(),
            "hatchdoor@example.test".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("a detached HEAD has no branch to commit onto");
        assert_eq!(detached.code(), "managed_git_validation_failed");
    }

    /// Pull-only never commits, so asking it to is a caller bug rather than a
    /// condition to retry.
    #[test]
    fn run_managed_git_commit_turn_refuses_a_mode_that_does_not_commit() {
        let (_root, config) = fixture(VaultGitMode::PullOnly);
        let lease = ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id)
            .expect("lease");

        let error = run_managed_git_commit_turn(&config, &lease, &WriteLedger::new())
            .expect_err("Pull-only makes no local commits");

        assert_eq!(error.code(), "vault_commit_mode_does_not_commit");
        assert!(!error.retryable());
    }

    #[test]
    fn run_managed_git_turn_rejects_local_history_mode_without_touching_the_filesystem() {
        let (_root, config) = fixture(VaultGitMode::LocalHistory);
        // The Local-history rejection is evaluated before the lease is
        // used at all, so a lease from an unrelated scratch state
        // directory proves this without ever touching `config.state_directory`
        // (asserted below).
        let scratch = tempfile::tempdir().expect("scratch state directory");
        let lease = ManagedCheckoutLease::acquire(scratch.path().to_path_buf(), config.vault_id)
            .expect("scratch lease");

        let error = run_managed_git_turn(&config, &lease, &WriteLedger::new())
            .expect_err("Local history has no remote");

        assert_eq!(error.code(), "managed_git_not_remote");
        assert!(!error.retryable());
        assert!(
            !config
                .state_directory
                .join("vaults")
                .join(config.vault_id.to_string())
                .exists()
        );
    }

    #[test]
    fn checkout_error_classification_matches_the_transient_retry_boundary() {
        let retryable = [
            ManagedCheckoutError::OwnershipUnavailable,
            ManagedCheckoutError::CloneFailed,
        ];
        for error in retryable {
            assert!(
                classify_checkout_error(error.clone()).retryable(),
                "{error:?} should be retryable"
            );
        }
        let non_retryable = [
            ManagedCheckoutError::StateDirectoryUnavailable,
            ManagedCheckoutError::UnsafeRepositoryUrl,
            ManagedCheckoutError::DestinationInvalid,
            ManagedCheckoutError::AuthenticationFailed,
            ManagedCheckoutError::FileTooLarge,
            ManagedCheckoutError::ValidationFailed,
            ManagedCheckoutError::AtomicInstallFailed("install refused".to_string()),
        ];
        for error in non_retryable {
            assert!(
                !classify_checkout_error(error.clone()).retryable(),
                "{error:?} should not be retryable"
            );
        }
        assert_eq!(
            classify_checkout_error(ManagedCheckoutError::AuthenticationFailed).code(),
            "managed_git_authentication_failed"
        );
    }

    #[test]
    fn sync_error_classification_matches_the_transient_retry_boundary() {
        let retryable = [ManagedSyncError::PushRace, ManagedSyncError::Remote];
        for error in retryable {
            assert!(
                classify_sync_error(error.clone()).retryable(),
                "{error:?} should be retryable"
            );
        }
        let non_retryable = [
            ManagedSyncError::Validation,
            ManagedSyncError::DirtyWorkingCopy {
                files: vec!["a.md".to_string()],
            },
            ManagedSyncError::LocalCommits { ahead: 1 },
            ManagedSyncError::Conflict {
                files: vec!["a.md".to_string()],
            },
            ManagedSyncError::Authentication,
        ];
        for error in non_retryable {
            assert!(
                !classify_sync_error(error.clone()).retryable(),
                "{error:?} should not be retryable"
            );
        }
        assert_eq!(
            classify_sync_error(ManagedSyncError::Authentication).code(),
            "managed_git_authentication_failed"
        );
    }

    /// Issue #132: `DirtyWorkingCopy`/`Conflict`/`LocalCommits` carry their
    /// affected-paths/count outward as structured `detail`, and `message`
    /// stays exactly what `Display` produces for those variants — the
    /// detail is additive, not a substitute.
    #[test]
    fn sync_error_classification_carries_structured_detail_for_select_codes() {
        let dirty = ManagedSyncError::DirtyWorkingCopy {
            files: vec!["a.md".to_string(), "b.md".to_string()],
        };
        let classified = classify_sync_error(dirty.clone());
        assert_eq!(classified.message(), dirty.to_string());
        assert_eq!(
            classified.detail(),
            Some(&VaultWorkErrorDetail::AffectedPaths(vec![
                "a.md".to_string(),
                "b.md".to_string()
            ]))
        );

        let conflict = ManagedSyncError::Conflict {
            files: vec!["c.md".to_string()],
        };
        assert_eq!(
            classify_sync_error(conflict).detail(),
            Some(&VaultWorkErrorDetail::AffectedPaths(vec![
                "c.md".to_string()
            ]))
        );

        let local_commits = ManagedSyncError::LocalCommits { ahead: 3 };
        assert_eq!(
            classify_sync_error(local_commits).detail(),
            Some(&VaultWorkErrorDetail::LocalCommitsAhead(3))
        );

        for error in [
            ManagedSyncError::Validation,
            ManagedSyncError::PushRace,
            ManagedSyncError::Authentication,
            ManagedSyncError::Remote,
        ] {
            assert_eq!(
                classify_sync_error(error.clone()).detail(),
                None,
                "{error:?} should carry no structured detail"
            );
        }
    }

    /// #863: a clone and a sync refused for size read the same, and no commit
    /// turn can clear either.
    #[test]
    fn a_file_over_the_size_limit_has_one_code_and_waits_for_a_human() {
        let clone = classify_checkout_error(ManagedCheckoutError::FileTooLarge);
        let fetch = classify_sync_error(ManagedSyncError::FileTooLarge { files: Vec::new() });
        let named = classify_sync_error(ManagedSyncError::FileTooLarge {
            files: vec!["video.mp4".to_string()],
        });
        for error in [&clone, &fetch, &named] {
            assert_eq!(error.code(), "managed_git_file_too_large");
            assert!(!error.retryable());
            assert!(is_remote_only_failure(error.code()));
        }
        let left_out = classify_sync_error(ManagedSyncError::LeftOutTooLarge {
            files: vec!["video.mp4".to_string()],
        });
        assert_eq!(left_out.code(), named.code());
        assert_eq!(left_out.detail(), named.detail());
        assert!(!left_out.retryable());
        assert!(left_out.message().contains("left out"));
        assert!(left_out.completed_the_rest() && !named.completed_the_rest());
        assert_eq!(clone.message(), fetch.message());
        assert_eq!(fetch.detail(), None);
        assert!(named.message().contains("video.mp4"));
        assert_eq!(
            named.detail(),
            Some(&VaultWorkErrorDetail::AffectedPaths(vec![
                "video.mp4".to_string()
            ]))
        );
    }

    /// #969: neither is dealt with by a retry, and the next turn that finds
    /// nothing left out clears the report, a commit turn included.
    #[test]
    fn what_a_turn_could_not_read_or_stage_waits_for_a_human() {
        let paths = vec!["vault/sub".to_string()];
        for (error, code, words) in [
            (
                ManagedSyncError::LeftOutUnreadable {
                    files: paths.clone(),
                },
                "managed_git_unreadable_files",
                "cannot open",
            ),
            (
                ManagedSyncError::LeftOutRepository {
                    folders: paths.clone(),
                },
                "managed_git_nested_repository",
                "a repository of its own",
            ),
        ] {
            let error = classify_sync_error(error);
            assert_eq!(error.code(), code);
            assert!(!error.retryable());
            assert!(error.completed_the_rest());
            assert!(!is_remote_only_failure(code));
            assert!(error.message().contains(words) && error.message().contains(&paths[0]));
            assert_eq!(
                error.detail(),
                Some(&VaultWorkErrorDetail::AffectedPaths(paths.clone()))
            );
        }
    }

    /// #323: the two failures this issue added are both non-retryable and
    /// structured, and only the remote-side ones outlive a commit turn.
    #[test]
    fn push_rejections_and_unfinished_operations_are_classified_for_a_human() {
        let rejected = classify_sync_error(ManagedSyncError::PushRejected {
            reason: "protected branch hook declined".to_string(),
        });
        assert_eq!(rejected.code(), "managed_git_push_rejected");
        assert!(!rejected.retryable());
        assert!(
            rejected
                .message()
                .contains("protected branch hook declined")
        );
        assert!(is_remote_only_failure(rejected.code()));

        let stranded = classify_sync_error(ManagedSyncError::OperationInProgress {
            files: vec!["vault/Home.md".to_string()],
        });
        assert_eq!(stranded.code(), "managed_git_operation_in_progress");
        assert!(!stranded.retryable());
        assert_eq!(
            stranded.detail(),
            Some(&VaultWorkErrorDetail::AffectedPaths(vec![
                "vault/Home.md".to_string()
            ]))
        );
        assert!(
            !is_remote_only_failure(stranded.code()),
            "a commit turn refuses the same state, so its success disproves it"
        );
        assert_eq!(
            classify_sync_error(ManagedSyncError::OperationInProgress { files: Vec::new() })
                .detail(),
            None
        );

        assert!(is_remote_only_failure("managed_git_conflict"));
        for commit_code in [
            "managed_git_dirty_working_copy",
            "managed_git_validation_failed",
            "existing_git_local_history_validation_failed",
            "existing_git_local_history_repository_missing",
            "vault_commit_mode_does_not_commit",
        ] {
            assert!(!is_remote_only_failure(commit_code), "{commit_code}");
        }
    }

    /// #323: this message reaches every client through the Vault's status,
    /// and used to embed the checkout's absolute host path.
    #[test]
    fn an_unresolvable_branch_is_reported_without_the_host_path() {
        let root = tempfile::tempdir().expect("tempdir");
        let repository_path = root.path().join("detached-checkout");
        let repository = git2::Repository::init(&repository_path).expect("repository");
        std::fs::create_dir(repository_path.join("vault")).expect("vault directory");
        std::fs::write(repository_path.join("vault/Home.md"), "# Home\n").expect("note");
        let mut index = repository.index().expect("index");
        index
            .add_path(Path::new("vault/Home.md"))
            .expect("stage note");
        let tree = repository
            .find_tree(index.write_tree().expect("tree id"))
            .expect("tree");
        let signature = git2::Signature::now("Test", "test@example.test").expect("signature");
        let commit = repository
            .commit(None, &signature, &signature, "initial", &tree, &[])
            .expect("commit");
        repository.set_head_detached(commit).expect("detach HEAD");

        let error = run_existing_git_remote_turn(
            repository_path.clone(),
            repository_path.join("vault"),
            Some("https://example.test/vault.git".to_string()),
            None,
            VaultGitMode::TwoWay,
            None,
            "Hatchdoor".to_string(),
            "hatchdoor@example.test".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("detached HEAD has no branch");

        assert_eq!(error.code(), "existing_git_branch_unresolved");
        let root_text = root.path().to_string_lossy().into_owned();
        assert!(
            !error.message().contains(&root_text) && !error.message().contains('/'),
            "client-visible message leaks a host path: {}",
            error.message()
        );
    }

    /// A test-only stand-in for a Vault's configured poll interval. Shorter
    /// than `DEFAULT_POLL_INTERVAL` so interval-independent assertions stay
    /// easy to reason about; tests that specifically exercise per-Vault
    /// interval differences (issue #97's reopening finding 2) use their own
    /// explicit values instead.
    const TEST_POLL_INTERVAL: Duration = Duration::from_secs(3600);

    fn scheduler() -> (VaultWorkCoordinator, ManagedGitScheduler) {
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::without_durable_state(coordinator.clone());
        (coordinator, scheduler)
    }

    fn vault_id(value: &str) -> VaultId {
        value.parse().expect("valid test Vault ID")
    }

    #[test]
    fn activate_requests_an_immediate_turn_on_the_next_tick() {
        let (coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        scheduler.activate(vault, TEST_POLL_INTERVAL);
        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "tick() must already have queued this Vault's Git turn"
        );
    }

    #[test]
    fn tick_does_not_request_work_for_a_vault_not_yet_due() {
        let (coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        // A recorded success re-arms the daily interval, so this Vault is no
        // longer due at `Instant::now()`.
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));

        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Queued,
            "a Vault not yet due must not have been requested by tick()"
        );
    }

    #[test]
    fn reactivating_a_tracked_vault_does_not_reset_an_armed_backoff() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "x",
                true,
            )),
        );
        let armed_backoff = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };

        scheduler.activate(vault, TEST_POLL_INTERVAL);

        let after_reactivate = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };
        assert_eq!(armed_backoff, after_reactivate);
    }

    /// Closes issue #97's reopening finding 2: a definition change that only
    /// updates a Vault's configured `poll_interval_secs` must take effect —
    /// `activate()` must update an already-tracked Vault's interval in
    /// place — without disturbing an in-progress backoff, which is a
    /// completely independent concern (see the doc comment on
    /// `ManagedGitScheduler::activate`).
    #[test]
    fn reactivating_with_a_changed_interval_updates_it_without_resetting_an_armed_backoff() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "x",
                true,
            )),
        );
        let armed_backoff = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };

        let new_interval = TEST_POLL_INTERVAL * 2;
        scheduler.activate(vault, new_interval);

        let (after_reactivate, stored_interval) = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            (
                entries[&vault].schedule.next_attempt,
                entries[&vault].poll_interval,
            )
        };
        assert_eq!(
            armed_backoff, after_reactivate,
            "an interval change must not reset an in-progress backoff"
        );
        assert_eq!(
            stored_interval, new_interval,
            "activate() must update the tracked interval even for an already-tracked Vault"
        );

        // The *new* interval, not the original one, is what actually gets
        // used once the in-progress backoff resolves and a success re-arms
        // the daily-equivalent schedule.
        let before = Instant::now();
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
        let next_attempt = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };
        assert!(next_attempt >= before + new_interval - Duration::from_secs(1));
        assert!(next_attempt < before + new_interval + Duration::from_secs(5));
    }

    /// The companion to the test above, for the direction it does not cover:
    /// *shortening* an interval does reach the armed attempt (that is the
    /// whole point of the change), so the backoff is no longer protected by
    /// `activate` leaving every deadline alone — it is protected by an
    /// explicit guard, and this is the case that proves the guard is load
    /// bearing.
    ///
    /// The Vault here has both a remembered success (so a deadline can be
    /// computed from it at all) and a later transient failure's backoff,
    /// which is the only combination that can go wrong: a backoff is
    /// deliberately *not* on the poll interval, so re-deriving the attempt
    /// from the last interval-arming turn would discard the throttle on a
    /// remote that is currently failing — and the shorter the operator makes
    /// the interval, the harder the retry storm.
    #[test]
    fn shortening_the_interval_does_not_re_arm_a_vault_that_is_mid_backoff() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        // A success first, so the Vault carries a remembered interval-arming
        // turn; then a transient failure, which arms a backoff and leaves
        // that remembered turn in place.
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "x",
                true,
            )),
        );
        let armed_backoff = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };

        // Far shorter than BACKOFF_BASE, so a deadline re-derived from the
        // remembered success would land well before the armed backoff and
        // visibly replace it.
        let shortened = Duration::from_secs(1);
        assert!(
            shortened < BACKOFF_BASE,
            "the shortened interval must be able to undercut the backoff for this test to discriminate"
        );
        scheduler.activate(vault, shortened);

        let (after_reactivate, stored_interval) = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            (
                entries[&vault].schedule.next_attempt,
                entries[&vault].poll_interval,
            )
        };
        assert_eq!(
            armed_backoff, after_reactivate,
            "shortening the interval must not cut an in-progress backoff short"
        );
        assert_eq!(
            stored_interval, shortened,
            "the shortened interval must still be stored, for the re-arm after the backoff resolves"
        );
    }

    /// The other half of "only forward". A shortened interval reaches the
    /// armed attempt; a *lengthened* one must not, or an operator moving a
    /// Vault from hourly to daily fifty minutes into the hour would push the
    /// check that was ten minutes away out by a further day — the same
    /// surprise this whole change exists to remove, in the opposite
    /// direction. `min` is what makes the re-arm one-directional, and this is
    /// the only test that holds it: replacing it with a plain assignment
    /// passes every other test in the suite.
    #[test]
    fn lengthening_the_interval_leaves_a_nearer_armed_attempt_alone() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
        let armed_interval = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };

        let lengthened = TEST_POLL_INTERVAL * 24;
        scheduler.activate(vault, lengthened);

        let (after_reactivate, stored_interval) = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            (
                entries[&vault].schedule.next_attempt,
                entries[&vault].poll_interval,
            )
        };
        assert_eq!(
            armed_interval, after_reactivate,
            "lengthening the interval must not push an already-armed attempt further out"
        );
        assert_eq!(
            stored_interval, lengthened,
            "the lengthened interval must still be stored, for the re-arm after that attempt"
        );
    }

    /// `poll_interval_secs` has a minimum but no maximum, so a registry can
    /// hand the scheduler an interval whose deadline is not representable.
    /// Every `Instant + interval` in this module panics rather than saturating
    /// on that, and `record_outcome` does it *under the `entries` lock*, so
    /// one such Vault would poison the mutex and stop polling for every other
    /// Vault in the process — then do it again after a restart, because the
    /// value is durable.
    ///
    /// `activate` clamping to `MAX_POLL_INTERVAL` is what disarms all of it at
    /// once. This drives the whole lifecycle at `Duration::MAX` — register,
    /// re-activate, succeed, fail transiently, fail permanently — because the
    /// point is not any single addition but that no path can reach an
    /// unclamped one.
    #[test]
    fn an_interval_too_large_to_arm_is_clamped_rather_than_panicking() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        scheduler.activate(vault, Duration::MAX);
        // Re-activation takes the Occupied arm, which re-derives a deadline
        // from the remembered turn — a second, distinct addition.
        scheduler.activate(vault, Duration::MAX);
        // Each of these arms `next_attempt` while holding the lock.
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
        scheduler.activate(vault, Duration::MAX);
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "x",
                true,
            )),
        );
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new("managed_git_auth_failed", "x", false)),
        );

        let stored_interval = {
            let entries = scheduler
                .entries
                .lock()
                .expect("the entries lock must not have been poisoned by an overflowing deadline");
            entries[&vault].poll_interval
        };
        assert_eq!(
            stored_interval, MAX_POLL_INTERVAL,
            "an interval past the ceiling must be stored clamped, not as given"
        );
    }

    /// The clamp has to leave the *reported* clock representable too, not just
    /// the internal arithmetic. `polling_clock` converts the armed `Instant`
    /// back to a `SystemTime`, and `vault_management` renders that through
    /// `format_timestamp`, whose chrono conversion panics past year 262143 —
    /// so an unclamped interval would move the panic from the scheduler into
    /// `GET /api/v1/vaults` instead of removing it.
    #[test]
    fn a_clamped_interval_still_reports_a_renderable_next_attempt() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, Duration::MAX);
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));

        let clock = scheduler.polling_clock(vault).expect("a tracked Vault");
        let rendered = crate::vault_runtime_state::format_timestamp(clock.next_attempt_at);
        assert!(
            chrono::DateTime::parse_from_rfc3339(&rendered).is_ok(),
            "the clamped next attempt must render as a parseable timestamp, got {rendered}"
        );
    }

    /// Closes issue #97's reopening finding 2: before this fix,
    /// `ManagedGitScheduler` had exactly one `poll_interval` shared by every
    /// tracked Vault. Proves two Vaults activated with different intervals
    /// re-arm and become due independently.
    #[test]
    fn two_vaults_with_different_poll_intervals_get_independent_schedules() {
        let (coordinator, scheduler) = scheduler();
        let short_vault = vault_id("00000000-0000-4000-8000-000000000001");
        let long_vault = vault_id("00000000-0000-4000-8000-000000000002");
        let short_interval = Duration::from_secs(3600);
        let long_interval = Duration::from_secs(6 * 3600);
        scheduler.activate(short_vault, short_interval);
        scheduler.activate(long_vault, long_interval);
        scheduler.record_outcome(short_vault, &Ok(ManagedGitOutcome::UpToDate));
        scheduler.record_outcome(long_vault, &Ok(ManagedGitOutcome::UpToDate));

        let (short_next, long_next) = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            (
                entries[&short_vault].schedule.next_attempt,
                entries[&long_vault].schedule.next_attempt,
            )
        };
        assert!(
            long_next > short_next,
            "a Vault configured with a longer poll interval must re-arm further out than one with a shorter interval"
        );

        // A tick at a time past only the short Vault's re-arm point must
        // request just that Vault, leaving the long-interval Vault alone.
        scheduler.tick(short_next + Duration::from_millis(1));
        assert_eq!(
            coordinator.request(short_vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "the short-interval Vault must already be due and requested by tick()"
        );
        assert_eq!(
            coordinator.request(long_vault, VaultWorkKind::Git),
            ScheduleResult::Queued,
            "the long-interval Vault must not yet be due"
        );
    }

    #[test]
    fn deactivate_stops_tracking_so_a_later_tick_does_not_request_it() {
        let (coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);

        scheduler.deactivate(vault);
        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Queued,
            "a real request after an untracked tick must be Queued, not Coalesced"
        );
    }

    #[test]
    fn sync_now_and_retry_now_request_immediately_and_track_the_vault() {
        let (coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        assert_eq!(
            scheduler.sync_now(vault, TEST_POLL_INTERVAL),
            ScheduleResult::Queued
        );
        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "sync_now already queued this Vault's Git turn"
        );
        // record_outcome now finds the Vault tracked (activated by sync_now).
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
    }

    /// Closes issue #97's reopening finding 1: `tick()` used to call
    /// `coordinator.request()` unconditionally for every due Vault, even one
    /// whose turn was already active. Because `request()` treats a duplicate
    /// of active work as "queue exactly one guaranteed rerun," a tick landing
    /// mid-turn pre-queued a rerun that would fire the instant the active
    /// turn completed — before `record_outcome` (called from inside that same
    /// turn, once its result is known) had a chance to arm backoff. A
    /// retryable failure's backoff was therefore defeated: the Vault retried
    /// immediately instead of waiting.
    ///
    /// Drives the coordinator and scheduler directly, without a real
    /// `VaultWorkWorker::run_next` loop consuming turns automatically
    /// (mirroring `vault_work.rs`'s own `repeated_active_requests_coalesce_to_one_required_rerun`
    /// pattern), so a turn can be held "active" under direct control while
    /// `tick()` runs against it.
    #[tokio::test]
    async fn tick_does_not_pre_queue_a_zero_delay_rerun_for_an_already_active_turn() {
        let (coordinator, mut worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::without_durable_state(coordinator);
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        assert_eq!(
            scheduler.sync_now(vault, TEST_POLL_INTERVAL),
            ScheduleResult::Queued
        );

        // Take the turn active under direct control (no automatic worker
        // loop), mirroring `vault_work.rs`'s own
        // `repeated_active_requests_coalesce_to_one_required_rerun` pattern.
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let running = tokio::spawn({
            let started = started.clone();
            let release = release.clone();
            async move {
                let outcome = worker
                    .run_next(move |request| {
                        let started = started.clone();
                        let release = release.clone();
                        async move {
                            started.notify_one();
                            release.notified().await;
                            let _ = request;
                            Ok::<(), VaultWorkError>(())
                        }
                    })
                    .await
                    .expect("active turn");
                (worker, outcome)
            }
        });
        started.notified().await;

        // The turn is now active. A tick landing here, before the fix, would
        // pre-queue a guaranteed immediate rerun regardless of what backoff
        // the turn's own outcome is about to arm.
        scheduler.tick(Instant::now());

        // The turn fails for a retryable reason. Production calls
        // `record_outcome` from inside the `execute` closure — i.e. before
        // `run_next` clears `active` — so this call is placed the same way
        // here, between the tick above and the turn's completion below.
        let transient = Err(VaultWorkError::new(
            "managed_git_remote_unreachable",
            "x",
            true,
        ));
        scheduler.record_outcome(vault, &transient);
        let armed_next_attempt = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt
        };
        assert!(
            armed_next_attempt > Instant::now(),
            "a retryable failure must arm a future backoff, not an immediate retry"
        );

        release.notify_one();
        let (mut worker, outcome) = running.await.expect("worker task");
        assert_eq!(outcome.request.vault_id(), vault);

        // If `tick()` had pre-queued a rerun, it would be ready here
        // immediately — proving backoff was defeated. With the fix, no
        // rerun exists yet: the next turn only becomes available once
        // `armed_next_attempt` actually elapses and a later `tick()` finds
        // it due.
        assert!(
            tokio::time::timeout(
                Duration::from_millis(25),
                worker.run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            )
            .await
            .is_err(),
            "tick() must not have queued an immediate rerun for a Vault whose turn was still active"
        );
    }

    #[test]
    fn a_retryable_failure_backs_off_exponentially_and_a_success_resets_it() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        let transient = Err(VaultWorkError::new(
            "managed_git_remote_unreachable",
            "x",
            true,
        ));

        let before = Instant::now();
        scheduler.record_outcome(vault, &transient);
        let first_backoff = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt.duration_since(before)
        };
        scheduler.record_outcome(vault, &transient);
        let second_backoff = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule.next_attempt.duration_since(before)
        };
        assert!(
            second_backoff > first_backoff,
            "a repeated transient failure must back off further: {first_backoff:?} -> {second_backoff:?}"
        );

        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));
        let after_success = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule
        };
        assert!(after_success.backoff.is_none());
        assert!(after_success.next_attempt >= before + TEST_POLL_INTERVAL - Duration::from_secs(1));
    }

    /// Issue #132's second acceptance criterion: a transient failure on a
    /// one-minute Vault "backs off and recovers on a scale proportionate to
    /// its schedule, not the old one-hour cap." Reads the raw `backoff`
    /// field (not `next_attempt`, which is also offset by wall-clock elapsed
    /// time between calls) so the plateau value is exact.
    #[test]
    fn repeated_transient_failures_plateau_at_the_new_backoff_max_not_the_old_one_hour_cap() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, Duration::from_secs(60));
        let transient = Err(VaultWorkError::new(
            "managed_git_remote_unreachable",
            "x",
            true,
        ));

        let mut last_backoff = None;
        for _ in 0..10 {
            scheduler.record_outcome(vault, &transient);
            last_backoff = {
                let entries = scheduler.entries.lock().expect("scheduler entries");
                entries[&vault].schedule.backoff
            };
        }

        assert_eq!(
            last_backoff,
            Some(BACKOFF_MAX),
            "ten consecutive transient failures must plateau at BACKOFF_MAX, not keep doubling"
        );
        assert!(
            BACKOFF_MAX < Duration::from_secs(60 * 60),
            "the cap itself must be well under the pre-#132 one-hour bound"
        );
    }

    #[test]
    fn a_non_retryable_failure_including_authentication_waits_for_the_normal_schedule_not_backoff()
    {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        let auth_failure = Err(VaultWorkError::new(
            "managed_git_authentication_failed",
            "bad credentials",
            false,
        ));

        let before = Instant::now();
        scheduler.record_outcome(vault, &auth_failure);

        let schedule = {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            entries[&vault].schedule
        };
        assert!(
            schedule.backoff.is_none(),
            "authentication failures must not arm exponential backoff"
        );
        assert!(schedule.next_attempt >= before + TEST_POLL_INTERVAL - Duration::from_secs(1));
    }

    #[test]
    fn record_outcome_is_a_no_op_for_an_untracked_vault() {
        let (_coordinator, scheduler) = scheduler();
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        // No panic, no tracked entry created.
        scheduler.record_outcome(vault, &Ok(ManagedGitOutcome::UpToDate));

        let entries = scheduler.entries.lock().expect("scheduler entries");
        assert!(!entries.contains_key(&vault));
    }

    /// Closes issue #95's reopening finding: `run_managed_git_turn` used to
    /// acquire its own `ManagedCheckoutLease` and drop it (releasing the
    /// OS-level lock) the instant one turn returned, so a second process
    /// could acquire the same lock in the gap between two scheduled turns —
    /// contradicting the documented process-lifetime ownership lease. This
    /// proves the fix: across two consecutive turns for the same Vault
    /// driven through `ManagedGitScheduler`'s lease-holding methods (the
    /// same ones `dispatch_git_turn_with` uses in production), a
    /// second process's `ManagedCheckoutLease::acquire` for the same
    /// `(state_directory, vault_id)` fails with `OwnershipUnavailable`
    /// *during the gap between those two turns* — the lock is held
    /// continuously, not just while each turn executes.
    ///
    /// Before this fix, the equivalent probe (two direct
    /// `run_managed_git_turn(&config)` calls with an interleaved
    /// contention check) failed: the interleaved acquire attempt succeeded
    /// where it should have been refused.
    #[test]
    fn scheduler_holds_the_checkout_lease_across_turns_until_deactivated() {
        let (_root, config) = fixture(VaultGitMode::TwoWay);
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::without_durable_state(coordinator);
        scheduler.activate(config.vault_id, TEST_POLL_INTERVAL);

        // First turn: no lease held yet, so one is acquired fresh and then
        // handed back to the scheduler instead of being dropped.
        let lease = scheduler
            .take_or_acquire_checkout_lease(config.state_directory.clone(), config.vault_id)
            .expect("first turn acquires a fresh lease");
        run_managed_git_turn(&config, &lease, &WriteLedger::new()).expect("first turn");
        scheduler.keep_checkout_lease(config.vault_id, lease);

        // Between turns — exactly the gap the old, turn-scoped lease used
        // to release the lock in — a second process attempting the same
        // (state_directory, vault_id) must be refused: the scheduler is
        // still holding the OS-level lock from the first turn.
        match ManagedCheckoutLease::acquire(config.state_directory.clone(), config.vault_id) {
            Err(ManagedCheckoutError::OwnershipUnavailable) => {}
            other => panic!(
                "a second process must not acquire the lock between turns, got {:?}",
                other.map(|_| "Ok(lease)")
            ),
        }

        // Second turn: the scheduler reuses the held lease (a fresh acquire
        // would itself fail — the OS lock is still open from the first
        // turn) and proves the checkout is genuinely reused, not
        // re-cloned.
        let repository_root = config
            .state_directory
            .join("vaults")
            .join(config.vault_id.to_string())
            .join("repository");
        std::fs::write(repository_root.join("vault/Local.md"), "local\n").expect("local edit");
        let lease = scheduler
            .take_or_acquire_checkout_lease(config.state_directory.clone(), config.vault_id)
            .expect("second turn reuses the held lease");
        let outcome = run_managed_git_turn(&config, &lease, &WriteLedger::new())
            .expect("second turn reuses the checkout");
        assert_eq!(outcome, ManagedGitOutcome::Synchronized);
        scheduler.keep_checkout_lease(config.vault_id, lease);

        // Deactivating the Vault (retirement, disable, disconnect) must
        // release the held lock: a later acquisition — a genuine process
        // restart, or this same process reconnecting the Vault — succeeds
        // again. This is the existing "drop/reacquire models restart"
        // guarantee from `managed_checkout.rs`'s own tests, now proven at
        // the point where the fix actually changed *when* the drop
        // happens: at deactivation instead of at end-of-turn.
        scheduler.deactivate(config.vault_id);
        ManagedCheckoutLease::acquire(config.state_directory, config.vault_id)
            .expect("deactivate must release the held lock so re-acquisition succeeds");
    }

    /// Closes the race an independent Standards review found in the
    /// previous version of this fix: `deactivate` and `keep_checkout_lease`
    /// used to touch two *separate* mutexes (`state` and, formerly,
    /// `leases`) with independent lock/unlock cycles, so a
    /// `keep_checkout_lease` that had already read "this Vault is still
    /// tracked" from `state` could still insert its lease into `leases`
    /// after a concurrent `deactivate` removed the Vault from both maps —
    /// leaking the OS-level lock past deactivation.
    /// `VaultWorkCoordinator::drain_vault`'s own doc comment ("a currently
    /// active turn is never force-cancelled ... retains the worker until it
    /// returns at its own safe operation boundary") confirms a `deactivate`
    /// racing an in-flight turn's `keep_checkout_lease` is the designed-for
    /// case, not an edge case.
    ///
    /// Deterministically reproduces the scenario for that contract —
    /// `deactivate` landing while a turn is holding the lease, before it is
    /// handed back — without relying on real thread-timing luck: obtain the
    /// lease, deactivate the Vault, *then* hand the lease back, and assert
    /// it is not retained (no resurrected tracking entry) and its OS-level
    /// lock is genuinely released (a fresh `ManagedCheckoutLease::acquire`
    /// for the same Vault succeeds immediately afterward).
    ///
    /// `entries` now being one `Mutex<BTreeMap<VaultId, VaultScheduleEntry>>`
    /// — the same lock both `deactivate`'s removal and
    /// `keep_checkout_lease`'s check-then-store acquire — makes the two
    /// operations mutually exclusive by construction: there is no longer
    /// any window, real or reordered, in which `keep_checkout_lease` can
    /// observe "still tracked" and then store into an entry `deactivate`
    /// has already removed. (The original defect required a real interleaving
    /// *inside* the old `keep_checkout_lease`'s two separate lock
    /// acquisitions — genuine thread parallelism, not reorderable top-level
    /// calls — so this test encodes the now-guaranteed contract rather than
    /// a call sequence that would necessarily have failed against the old,
    /// two-mutex code.)
    #[test]
    fn keep_checkout_lease_does_not_resurrect_or_leak_a_lease_after_a_concurrent_deactivate() {
        let (_root, config) = fixture(VaultGitMode::PullOnly);
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::without_durable_state(coordinator);
        scheduler.activate(config.vault_id, TEST_POLL_INTERVAL);

        // A turn takes the lease to run with — exactly what a real
        // in-flight Git turn does before `spawn_blocking`.
        let lease = scheduler
            .take_or_acquire_checkout_lease(config.state_directory.clone(), config.vault_id)
            .expect("turn acquires a fresh lease");

        // While that turn is still in flight (holding `lease`, not yet
        // handed back), the Vault is deactivated — the coordinator's
        // documented "never force-cancelled" behavior means this is
        // expected, not exceptional.
        scheduler.deactivate(config.vault_id);

        // The turn completes and hands its lease back, unaware the Vault
        // was deactivated while it ran.
        scheduler.keep_checkout_lease(config.vault_id, lease);

        // The lease must not have been resurrected into a tracked entry:
        // no schedule, no held lease, for this Vault.
        {
            let entries = scheduler.entries.lock().expect("scheduler entries");
            assert!(
                !entries.contains_key(&config.vault_id),
                "keep_checkout_lease must not resurrect a deactivated Vault's tracking entry"
            );
        }

        // And the OS-level lock must be genuinely released, not leaked: a
        // fresh acquisition for the same (state_directory, vault_id)
        // succeeds immediately, with nothing still holding the old file
        // descriptor open.
        ManagedCheckoutLease::acquire(config.state_directory, config.vault_id).expect(
            "a lease handed back after a concurrent deactivate must not leak the OS-level lock",
        );
    }

    /// The spawned tick task is what actually drives every scheduled Git
    /// turn in production, and nothing covered it: the tests above all call
    /// `tick()` directly, so a scheduler that never got its timer — or a
    /// timer that never reached `tick()` — would have looked entirely
    /// healthy here while no Vault ever polled. Runs on a paused clock, so
    /// it asserts on elapsed tick intervals rather than wall-clock waiting.
    #[tokio::test(start_paused = true)]
    async fn the_spawned_tick_task_requests_a_due_vaults_git_turn_on_its_own() {
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = Arc::new(ManagedGitScheduler::without_durable_state(
            coordinator.clone(),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        scheduler.activate(vault, TEST_POLL_INTERVAL);

        let handle = spawn_scheduler_tick(scheduler.clone(), DEFAULT_TICK_INTERVAL);
        tokio::time::sleep(DEFAULT_TICK_INTERVAL * 3).await;
        tokio::task::yield_now().await;

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "the spawned tick must have requested the due Vault"
        );
        handle.abort();
    }
    /// The regression this whole change exists for: a Vault redeployed more
    /// often than its poll interval used to restart its countdown on every
    /// start, so a scheduled turn never came due — every observed Git turn on
    /// a daily-polling deployment was an activation or a manual sync. A
    /// reconstructed Vault must resume the interval its last turn armed,
    /// not begin a fresh one.
    #[test]
    fn a_restart_resumes_a_vaults_poll_interval_instead_of_restarting_it() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        let poll_interval = Duration::from_secs(24 * 60 * 60);
        store
            .record_git_turn(
                vault,
                crate::vault_runtime_state::GitTurnRecord {
                    completed_at: std::time::SystemTime::now() - Duration::from_secs(23 * 60 * 60),
                    outcome: crate::vault_runtime_state::GitTurnOutcome::UpToDate,
                },
            )
            .expect("record the previous process's turn");

        // A fresh process over the same file.
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
        scheduler.activate(vault, poll_interval);
        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Queued,
            "a Vault an hour short of its interval must not be due just because Hatchdoor restarted"
        );
    }

    /// The other half of durability: recording an outcome has to leave
    /// something behind for the next process to resume from. Observed the way
    /// a restart would see it — through a second scheduler over the same
    /// file — rather than by inspecting the file, so the test survives any
    /// change to how the record is stored.
    #[test]
    fn a_completed_turn_is_remembered_so_the_next_process_keeps_counting() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        let poll_interval = Duration::from_secs(24 * 60 * 60);

        let before_restart =
            ManagedGitScheduler::with_state_store(VaultWorkCoordinator::new().0, store.clone());
        before_restart.activate(vault, poll_interval);
        before_restart.record_outcome(vault, &Ok(ManagedGitOutcome::Synchronized));

        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let after_restart = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
        after_restart.activate(vault, poll_interval);
        after_restart.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Queued,
            "a turn that just completed must leave the next process counting down, not due"
        );
    }

    /// A transient failure's backoff stays process-local on purpose: it
    /// throttles a condition that is usually gone by the next start, and a
    /// restart carries no way to verify it is still true. So a restart must
    /// retry at once rather than serve out a backoff it inherited.
    #[test]
    fn a_transient_failure_is_not_remembered_so_a_restart_retries_at_once() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        let before_restart =
            ManagedGitScheduler::with_state_store(VaultWorkCoordinator::new().0, store.clone());
        before_restart.activate(vault, TEST_POLL_INTERVAL);
        before_restart.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_remote_unreachable",
                "the remote went away",
                true,
            )),
        );

        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let after_restart = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
        after_restart.activate(vault, TEST_POLL_INTERVAL);
        after_restart.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "a restart must retry a transiently failed Vault immediately"
        );
    }

    /// A non-retryable failure still arms the interval (it waits for a
    /// configuration change, a manual retry, or the normal schedule), so it
    /// is remembered like a success — and carries its code, which is what
    /// lets a restarted instance say *why* a Vault is not synced before its
    /// next turn runs.
    #[test]
    fn a_permanent_failure_is_remembered_with_its_code() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");

        let scheduler =
            ManagedGitScheduler::with_state_store(VaultWorkCoordinator::new().0, store.clone());
        scheduler.activate(vault, TEST_POLL_INTERVAL);
        scheduler.record_outcome(
            vault,
            &Err(VaultWorkError::new(
                "managed_git_authentication_failed",
                "the token was rejected",
                false,
            )),
        );

        let remembered = store.last_git_turn(vault).expect("a remembered turn");
        let crate::vault_runtime_state::GitTurnOutcome::Failed { code, .. } = remembered.outcome
        else {
            panic!("a non-retryable failure must be remembered as one");
        };
        assert_eq!(code, "managed_git_authentication_failed");
    }

    /// A Vault already past its interval when Hatchdoor starts — the machine
    /// was off over the weekend, or the file predates a long outage — must
    /// sync immediately rather than wait out another full interval.
    #[test]
    fn a_vault_overdue_at_startup_is_due_immediately() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        store
            .record_git_turn(
                vault,
                crate::vault_runtime_state::GitTurnRecord {
                    completed_at: std::time::SystemTime::now() - Duration::from_secs(25 * 60 * 60),
                    outcome: crate::vault_runtime_state::GitTurnOutcome::UpToDate,
                },
            )
            .expect("record an old turn");

        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
        scheduler.activate(vault, Duration::from_secs(24 * 60 * 60));
        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "an overdue Vault must sync at startup"
        );
    }

    /// The stored record anchors the *last turn*, never the next deadline, so
    /// an interval edited while Hatchdoor was down takes effect on the next
    /// start. Storing a computed deadline instead would silently serve out
    /// the interval that was configured when it was written.
    #[test]
    fn an_interval_shortened_while_shut_down_takes_effect_on_the_next_start() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let store = Arc::new(VaultRuntimeStateStore::new(
            directory.path().join("vault-runtime.json"),
        ));
        let vault = vault_id("00000000-0000-4000-8000-000000000001");
        store
            .record_git_turn(
                vault,
                crate::vault_runtime_state::GitTurnRecord {
                    completed_at: std::time::SystemTime::now() - Duration::from_secs(2 * 60 * 60),
                    outcome: crate::vault_runtime_state::GitTurnOutcome::UpToDate,
                },
            )
            .expect("record a turn two hours ago");

        // The definition now says one hour, so two hours ago is already due.
        let (coordinator, _worker) = VaultWorkCoordinator::new();
        let scheduler = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
        scheduler.activate(vault, Duration::from_secs(60 * 60));
        scheduler.tick(Instant::now());

        assert_eq!(
            coordinator.request(vault, VaultWorkKind::Git),
            ScheduleResult::Coalesced,
            "the interval in force now decides the deadline, not the one that was in force when the turn ran"
        );
    }
}
