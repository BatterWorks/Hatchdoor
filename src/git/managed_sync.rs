//! Synchronization graphs for a validated, Vault-ID-owned managed checkout.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use git2::{FetchOptions, PushOptions, RemoteCallbacks, Repository, Signature};

use super::changes::{
    LeftOut, OnDisk, holds_a_repository, is_too_large, look_at, not_seen_by_git, read_changes,
    stage_vault_drift, too_large_on_disk, unreadable_at,
};
use super::managed_checkout::ManagedHttpsCredentials;
use super::message::WriteLedger;
use super::sync::{
    SKIP_WORKTREE, Staging, catch_up_index, forget_index_base, index_entry, is_locked,
    is_only_announced, note_index_base, refresh_index, restore_skip_worktree, seed_index,
    set_entries, skip_worktree_paths, staging, update_index, wait_for_index,
};
use super::{escaped_paths, path_from_bytes};
use crate::vault_registry::VaultId;

/// The two managed remote behaviors that share checkout synchronization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedSyncMode {
    PullOnly,
    TwoWay,
}

/// Credential-safe input for one synchronization attempt of a checkout that
/// was already acquired and validated by the managed-checkout boundary.
#[derive(Clone, PartialEq, Eq)]
pub struct ManagedSyncConfig {
    pub repository_path: PathBuf,
    pub vault_path: PathBuf,
    pub repository_url: String,
    pub branch: String,
    pub mode: ManagedSyncMode,
    pub credentials: Option<ManagedHttpsCredentials>,
    pub author_name: String,
    pub author_email: String,
}

impl std::fmt::Debug for ManagedSyncConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ManagedSyncConfig")
            .field("repository_path", &self.repository_path)
            .field("vault_path", &self.vault_path)
            .field("repository_url", &self.repository_url)
            .field("branch", &self.branch)
            .field("mode", &self.mode)
            .field("credentials", &self.credentials)
            .field("author_name", &self.author_name)
            .field("author_email", &self.author_email)
            .finish()
    }
}

/// The graph outcome of one managed synchronization attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedSyncOutcome {
    UpToDate,
    PullOnlyFastForwarded,
    TwoWaySynchronized { committed: bool, integrated: bool },
}

/// A redacted, non-destructive managed synchronization failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManagedSyncError {
    Validation,
    DirtyWorkingCopy {
        files: Vec<String>,
    },
    LocalCommits {
        ahead: usize,
    },
    Conflict {
        files: Vec<String>,
    },
    PushRace,
    /// The remote accepted the push connection but refused to update the
    /// branch: a protected branch, a pre-receive hook, a quota. Carries the
    /// remote's own one-line reason. Nothing landed on the remote, so a turn
    /// that ends here must never read as synchronized (#323).
    PushRejected {
        reason: String,
    },
    /// The checkout is part-way through a merge, rebase, cherry-pick or
    /// revert, or its index still holds unresolved conflict entries.
    /// Committing that state would record whatever conflict markers are on
    /// disk and drop the operation's other parent, so every turn refuses it
    /// and leaves the checkout exactly as found for a human to finish or
    /// abort (#323). `files` lists the conflicted paths, when there are any.
    OperationInProgress {
        files: Vec<String>,
    },
    /// The remote's recovery branch holds commits the local head does not,
    /// usually because someone started resolving the conflict on it. A
    /// publish is a fast-forward or nothing, so it refuses rather than
    /// overwrite that work (ADR-30).
    RecoveryDiverged,
    /// The remote refused to create or update the recovery branch: a token
    /// that may not create branches, a hook, a protected pattern. Carries the
    /// remote's own one-line reason, sanitized like [`Self::PushRejected`].
    RecoveryRejected {
        reason: String,
    },
    /// The remote rejected the supplied (or absent) credentials. Distinct from
    /// `Remote` so a caller can wait for a credential change or manual retry
    /// rather than backing off and retrying blindly.
    Authentication,
    Remote,
    /// The turn met a file over [`super::MAX_OBJECT_BYTES`], which libgit2
    /// refuses to download or to read back out of a pack. Raised before a
    /// checkout that would need the file starts, or by a push, whose commits
    /// stay local. `files` is empty when a fetch was refused, because the
    /// library does not say which file it was (#863).
    FileTooLarge {
        files: Vec<String>,
    },
    /// The turn committed and synchronized everything else, but left out
    /// these changed files inside the Vault because they are over
    /// [`super::MAX_OBJECT_BYTES`]: once pushed, no Hatchdoor could download
    /// them again (#890).
    LeftOutTooLarge {
        files: Vec<String>,
    },
    /// The turn committed and synchronized everything else, but left out
    /// these files inside the Vault because their names are not valid UTF-8.
    /// Each name is written with its undecodable bytes as `\xNN` (#638).
    UnsupportedFileNames {
        files: Vec<String>,
    },
    /// The turn committed and synchronized everything else, but could not open
    /// these files and folders inside the Vault, which stay as they were last
    /// committed (#969).
    LeftOutUnreadable {
        files: Vec<String>,
    },
    /// The turn committed and synchronized everything else, but left out these
    /// folders inside the Vault because Git treats each as a repository of its
    /// own (#969).
    LeftOutRepository {
        folders: Vec<String>,
    },
}

impl std::fmt::Display for ManagedSyncError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Validation => formatter.write_str("managed checkout validation failed"),
            Self::DirtyWorkingCopy { files } => {
                write!(
                    formatter,
                    "managed checkout has unsupported local work: {}",
                    files.join(", ")
                )
            }
            Self::LocalCommits { ahead } => {
                write!(formatter, "pull-only checkout has {ahead} local commits")
            }
            Self::Conflict { files } => {
                write!(
                    formatter,
                    "managed checkout merge conflict: {}",
                    files.join(", ")
                )
            }
            Self::PushRace => {
                formatter.write_str("managed checkout push raced with a remote update")
            }
            Self::PushRejected { reason } => {
                write!(
                    formatter,
                    "managed checkout push was rejected by the remote: {reason}"
                )
            }
            Self::OperationInProgress { files } if files.is_empty() => formatter
                .write_str("managed checkout has an unfinished merge or other Git operation"),
            Self::OperationInProgress { files } => write!(
                formatter,
                "managed checkout has an unfinished merge with conflicts in: {}",
                files.join(", ")
            ),
            Self::RecoveryDiverged => formatter.write_str(
                "the recovery branch on the remote has commits this Vault does not; \
                 Hatchdoor will not overwrite them",
            ),
            Self::RecoveryRejected { reason } => {
                write!(
                    formatter,
                    "the remote refused the recovery branch: {reason}"
                )
            }
            Self::Authentication => formatter.write_str("managed checkout authentication failed"),
            Self::Remote => formatter.write_str("managed checkout remote operation failed"),
            Self::FileTooLarge { files } => {
                formatter.write_str(&super::file_too_large_message(files))
            }
            Self::LeftOutTooLarge { files } => {
                formatter.write_str(&super::left_out_too_large_message(files))
            }
            Self::UnsupportedFileNames { files } => {
                formatter.write_str(&super::undecodable_message(files))
            }
            Self::LeftOutUnreadable { files } => {
                formatter.write_str(&super::unreadable_message(files))
            }
            Self::LeftOutRepository { folders } => {
                formatter.write_str(&super::nested_repository_message(folders))
            }
        }
    }
}

impl std::error::Error for ManagedSyncError {}

const MAX_PUSH_RACE_ATTEMPTS: usize = 2;

/// Synchronize one previously validated managed checkout.
///
/// The caller retains the checkout lease and serializes this function with
/// Vault writes. This boundary neither acquires a checkout nor schedules,
/// polls, retries later, persists status, or repairs a failed checkout.
///
/// `ledger` is the Vault's pending batch of write records (issue #249). Only
/// the Two-way graph ever commits, and it takes the batch at the moment it
/// builds a commit message; a Pull-only checkout leaves it alone.
pub fn synchronize_managed_checkout(
    config: &ManagedSyncConfig,
    ledger: &WriteLedger,
) -> Result<ManagedSyncOutcome, ManagedSyncError> {
    let repository = open_validated_repository(config)?;
    match config.mode {
        ManagedSyncMode::PullOnly => synchronize_pull_only(&repository, config),
        ManagedSyncMode::TwoWay => synchronize_two_way(&repository, config, ledger),
    }
}

/// Take in the remote's commits for a checkout whose Vault folder is missing,
/// so that a commit which puts the folder back is seen (#898). Succeeds only
/// once the folder is there again, and leaves the rest of the turn, pushing
/// included, to [`synchronize_managed_checkout`].
///
/// Never commits changes found on disk. A folder missing from the disk alone, which the checked-out
/// commit still holds, is refused as [`ManagedSyncError::Validation`] before
/// anything is fetched: a remote commit that adds one file to it would bring
/// back a folder with that file only, and the next Two-way commit would then
/// record all the others as deleted.
pub fn bring_back_vault_folder(config: &ManagedSyncConfig) -> Result<(), ManagedSyncError> {
    let repository = open_repository(config)?;
    managed_remote_name(&repository, config)?;
    changes_around_missing_folder(&repository, config)?.refuse_all()?;
    fetch(&repository, config)?;
    let repository = reopen_after_fetch(&repository, config)?;
    changes_around_missing_folder(&repository, config)?.refuse_all()?;

    let relation = graph(&repository, config)?;
    if config.mode == ManagedSyncMode::PullOnly && relation.ahead > 0 {
        return Err(ManagedSyncError::LocalCommits {
            ahead: relation.ahead,
        });
    }
    if relation.behind > 0 {
        reject_marked_files_in_the_way(&repository, relation.remote_oid)?;
        integrate(&repository, config, &relation)?;
    }
    open_validated_repository(config).map(|_| ())
}

/// Refuse a checkout whose Vault folder is missing when a commit there would
/// be refused too: an unfinished Git operation, or changes outside the Vault
/// folder. There is nothing to commit in the folder itself (#898).
pub fn check_checkout_without_vault_folder(
    config: &ManagedSyncConfig,
) -> Result<(), ManagedSyncError> {
    let repository = open_repository(config)?;
    let changes = changes_around_missing_folder(&repository, config)?;
    changes.refuse_outside()
}

/// The changes Git reports in a checkout whose Vault folder is missing. One
/// inside the folder says that the checked-out commit or the index still holds
/// it, so that it went missing on this disk alone.
struct ChangesAroundMissingFolder {
    inside: Vec<Vec<u8>>,
    outside: Vec<Vec<u8>>,
}

impl ChangesAroundMissingFolder {
    fn refuse_outside(&self) -> Result<(), ManagedSyncError> {
        if self.outside.is_empty() {
            Ok(())
        } else {
            Err(dirty_worktree_error(&self.outside))
        }
    }

    fn refuse_all(&self) -> Result<(), ManagedSyncError> {
        self.refuse_outside()?;
        if self.inside.is_empty() {
            Ok(())
        } else {
            Err(ManagedSyncError::Validation)
        }
    }
}

fn changes_around_missing_folder(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<ChangesAroundMissingFolder, ManagedSyncError> {
    // The folder cannot be resolved while it is missing. The checkout boundary
    // already gave it as a path under the resolved repository.
    let vault_relative = config
        .vault_path
        .strip_prefix(&config.repository_path)
        .map_err(|_| ManagedSyncError::Validation)?;
    let (inside, outside) = changed_paths(repository)?
        .into_iter()
        .partition(|path| super::status_bytes_in_vault(path, vault_relative));
    Ok(ChangesAroundMissingFolder { inside, outside })
}

/// Commit whatever has changed in one previously validated checkout's Vault
/// subtree, and stop there. No fetch, no merge, no push, no remote of any
/// kind. See [`VaultWorkKind::Commit`](crate::vault_work::VaultWorkKind).
///
/// Shares [`prepare_two_way_worktree`] with the Two-way graph rather than
/// carrying a second commit implementation, so the two agree on what counts
/// as the Vault's subtree, on refusing drift outside it, and on how the
/// commit message is built from `ledger`.
///
/// Only a mode that commits reaches this: `PullOnly` refuses writes and has
/// nothing of its own to commit, and a folder its operator dirtied by hand is
/// exactly what its turn is supposed to leave alone.
pub fn commit_managed_checkout(
    config: &ManagedSyncConfig,
    ledger: &WriteLedger,
) -> Result<ManagedSyncOutcome, ManagedSyncError> {
    if config.mode != ManagedSyncMode::TwoWay {
        return Err(ManagedSyncError::Validation);
    }
    let repository = open_commit_repository(config)?;
    let prepared = prepare_two_way_worktree(&repository, config, ledger)?;
    prepared.report_left_out()?;
    Ok(if prepared.committed {
        ManagedSyncOutcome::TwoWaySynchronized {
            committed: true,
            integrated: false,
        }
    } else {
        ManagedSyncOutcome::UpToDate
    })
}

/// What one recovery-branch publish pushed (ADR-30).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryPublication {
    /// The branch on the remote, without `refs/heads/`.
    pub branch: String,
    /// The local commit the recovery branch now points at.
    pub published_commit: String,
    /// The configured branch's tip as last fetched: the remote side of the
    /// conflict. Absent when this checkout has never fetched it.
    pub conflicting_commit: Option<String>,
}

/// The recovery branch a Vault publishes to: one per Vault and configured
/// branch, named by the immutable Vault ID so Vaults and instances sharing a
/// repository never collide and a rename changes nothing (ADR-30).
pub fn recovery_branch_name(branch: &str, vault_id: VaultId) -> String {
    format!("hatchdoor-recovery/{branch}/{vault_id}")
}

/// Publish this checkout's local head to the Vault's recovery branch on the
/// remote, so a conflict can be resolved on the Git host (ADR-30).
///
/// Commits the Vault's pending drift first, exactly as a sync would, so the
/// branch carries every save made so far. The push is a fast-forward of the
/// recovery branch and nothing else: it never force-pushes, never names the
/// configured branch, and never deletes a remote branch. A recovery branch
/// someone has added to is refused as [`ManagedSyncError::RecoveryDiverged`].
///
/// With `vault_folder_missing` there is no drift to commit, and the commits
/// already made are published as they are: a conflict met while bringing the
/// folder back is resolved the same way (#898).
///
/// Like [`synchronize_managed_checkout`], the caller holds the checkout
/// lease and serializes this with Vault writes.
pub fn publish_recovery_branch(
    config: &ManagedSyncConfig,
    vault_folder_missing: bool,
    vault_id: VaultId,
    ledger: &WriteLedger,
) -> Result<RecoveryPublication, ManagedSyncError> {
    if config.mode != ManagedSyncMode::TwoWay {
        return Err(ManagedSyncError::Validation);
    }
    let repository = if vault_folder_missing {
        let repository = open_repository(config)?;
        changes_around_missing_folder(&repository, config)?.refuse_all()?;
        repository
    } else {
        let repository = open_validated_repository(config)?;
        prepare_two_way_worktree(&repository, config, ledger)?;
        repository
    };

    let branch = recovery_branch_name(&config.branch, vault_id);
    if !git2::Reference::is_valid_name(&format!("refs/heads/{branch}")) {
        return Err(ManagedSyncError::Validation);
    }
    let published = repository
        .refname_to_id(&format!("refs/heads/{}", config.branch))
        .map_err(|_| ManagedSyncError::Validation)?;
    let remote_name = managed_remote_name(&repository, config)?;
    let conflicting = repository
        .refname_to_id(&format!("refs/remotes/{remote_name}/{}", config.branch))
        .ok();

    push_refspec(
        &repository,
        config,
        &format!("refs/heads/{}:refs/heads/{branch}", config.branch),
    )
    .map_err(|error| match error {
        ManagedSyncError::PushRace => ManagedSyncError::RecoveryDiverged,
        ManagedSyncError::PushRejected { reason } => ManagedSyncError::RecoveryRejected { reason },
        other => other,
    })?;

    Ok(RecoveryPublication {
        branch,
        published_commit: published.to_string(),
        conflicting_commit: conflicting.map(|oid| oid.to_string()),
    })
}

fn synchronize_pull_only(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<ManagedSyncOutcome, ManagedSyncError> {
    reject_dirty_worktree(repository)?;
    fetch(repository, config)?;
    let repository = &reopen_after_fetch(repository, config)?;
    reject_dirty_worktree(repository)?;

    let relation = graph(repository, config)?;
    if relation.ahead > 0 {
        return Err(ManagedSyncError::LocalCommits {
            ahead: relation.ahead,
        });
    }
    if relation.behind == 0 {
        return Ok(ManagedSyncOutcome::UpToDate);
    }

    reject_marked_files_in_the_way(repository, relation.remote_oid)?;
    integrate(repository, config, &relation)?;
    open_validated_repository(config)?;
    Ok(ManagedSyncOutcome::PullOnlyFastForwarded)
}

fn synchronize_two_way(
    repository: &Repository,
    config: &ManagedSyncConfig,
    ledger: &WriteLedger,
) -> Result<ManagedSyncOutcome, ManagedSyncError> {
    synchronize_two_way_with_push(repository, config, ledger, push)
}

fn synchronize_two_way_with_push<F>(
    repository: &Repository,
    config: &ManagedSyncConfig,
    ledger: &WriteLedger,
    mut push_operation: F,
) -> Result<ManagedSyncOutcome, ManagedSyncError>
where
    F: FnMut(&Repository, &ManagedSyncConfig) -> Result<(), ManagedSyncError>,
{
    let prepared = prepare_two_way_worktree(repository, config, ledger)?;
    let mut committed = prepared.committed;
    let mut integrated = false;

    for attempt in 0..MAX_PUSH_RACE_ATTEMPTS {
        fetch(repository, config)?;
        let repository = &reopen_after_fetch(repository, config)?;
        let prepared = prepare_two_way_worktree(repository, config, ledger)?;
        committed |= prepared.committed;
        let relation = graph(repository, config)?;

        if relation.behind > 0 {
            reject_too_large_files_in_the_way(
                repository,
                config,
                &prepared.left_out.too_large,
                relation.remote_oid,
            )?;
            reject_marked_files_in_the_way(repository, relation.remote_oid)?;
            integrate(repository, config, &relation)?;
            open_validated_repository(config)?;
            integrated = true;
        }

        if graph(repository, config)?.ahead == 0 {
            prepared.report_left_out()?;
            return Ok(if committed || integrated {
                ManagedSyncOutcome::TwoWaySynchronized {
                    committed,
                    integrated,
                }
            } else {
                ManagedSyncOutcome::UpToDate
            });
        }

        match push_operation(repository, config) {
            Ok(()) => {
                prepared.report_left_out()?;
                return Ok(ManagedSyncOutcome::TwoWaySynchronized {
                    committed,
                    integrated,
                });
            }
            Err(ManagedSyncError::PushRace) if attempt + 1 < MAX_PUSH_RACE_ATTEMPTS => continue,
            Err(error) => return Err(error),
        }
    }

    Err(ManagedSyncError::PushRace)
}

/// Open the checkout and prove it is the one this config describes: a
/// non-bare repository whose working directory *is* `repository_path`, with
/// `vault_path` a real directory inside it, and with a branch checked out.
///
/// The branch matters to a commit and not only to a fetch or a push, because
/// `commit_vault_drift` commits to `HEAD`: on a detached HEAD that leaves the
/// commit on no branch at all, and on the wrong branch it puts the Vault's
/// history somewhere the sync turn will never push from. So a configured
/// `branch` is required to be the one checked out, exactly as
/// [`open_validated_repository`] requires. An empty `branch` means the Vault
/// has none configured, and then any branch will do, which extends
/// `super::sync::validate_local_repo`'s Local-history policy of following
/// whatever the operator has checked out (#267).
///
/// What this does *not* check is the remote, which only an operation that
/// talks to one needs. That is [`open_validated_repository`]'s to add.
fn open_commit_repository(config: &ManagedSyncConfig) -> Result<Repository, ManagedSyncError> {
    let repository = open_repository(config)?;
    let repository_path = config
        .repository_path
        .canonicalize()
        .map_err(|_| ManagedSyncError::Validation)?;
    let vault_path = config
        .vault_path
        .canonicalize()
        .map_err(|_| ManagedSyncError::Validation)?;
    if !vault_path.starts_with(&repository_path)
        || !std::fs::metadata(&vault_path)
            .map_err(|_| ManagedSyncError::Validation)?
            .is_dir()
    {
        return Err(ManagedSyncError::Validation);
    }
    Ok(repository)
}

/// [`open_commit_repository`] without its look at the Vault folder, for a
/// checkout whose folder is missing (#898). Also brings up an index an earlier
/// turn could not write, see [`catch_up_index`].
fn open_repository(config: &ManagedSyncConfig) -> Result<Repository, ManagedSyncError> {
    let repository_path = config
        .repository_path
        .canonicalize()
        .map_err(|_| ManagedSyncError::Validation)?;
    let repository =
        Repository::open(&repository_path).map_err(|_| ManagedSyncError::Validation)?;
    let workdir = repository
        .workdir()
        .ok_or(ManagedSyncError::Validation)?
        .canonicalize()
        .map_err(|_| ManagedSyncError::Validation)?;
    if workdir != repository_path {
        return Err(ManagedSyncError::Validation);
    }
    let head = repository
        .head()
        .map_err(|_| ManagedSyncError::Validation)?;
    if !head.is_branch() {
        return Err(ManagedSyncError::Validation);
    }
    if !config.branch.is_empty()
        && head.shorthand().map_err(|_| ManagedSyncError::Validation)? != config.branch
    {
        return Err(ManagedSyncError::Validation);
    }
    drop(head);
    catch_up_index(&repository).map_err(|_| ManagedSyncError::Validation)?;
    reject_unfinished_operation(&repository)?;
    Ok(repository)
}

/// Refuse a checkout that is mid-merge (or mid-rebase, cherry-pick, revert)
/// or whose index still carries conflict entries. An operator is resolving a
/// merge in it, or Hatchdoor stopped while it wrote one. Either way the working
/// tree may hold conflict markers or notes cut short, and committing it as ordinary drift would publish
/// them and silently drop the merge's second parent, so it is reported and
/// never repaired (#323).
fn reject_unfinished_operation(repository: &Repository) -> Result<(), ManagedSyncError> {
    let index = repository
        .index()
        .map_err(|_| ManagedSyncError::Validation)?;
    if repository.state() == git2::RepositoryState::Clean && !index.has_conflicts() {
        return Ok(());
    }
    Err(unfinished_operation_error(repository))
}

fn unfinished_operation_error(repository: &Repository) -> ManagedSyncError {
    ManagedSyncError::OperationInProgress {
        files: repository
            .index()
            .map(|mut index| conflict_paths(&mut index))
            .unwrap_or_default(),
    }
}

fn open_validated_repository(config: &ManagedSyncConfig) -> Result<Repository, ManagedSyncError> {
    let repository = open_commit_repository(config)?;
    managed_remote_name(&repository, config)?;
    Ok(repository)
}

fn managed_remote_name(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<String, ManagedSyncError> {
    let remote_names = repository
        .remotes()
        .map_err(|_| ManagedSyncError::Validation)?;
    let mut matching = Vec::new();
    #[cfg(test)]
    let mut test_local = Vec::new();
    for name in remote_names.iter().flatten().flatten() {
        let remote = repository
            .find_remote(name)
            .map_err(|_| ManagedSyncError::Validation)?;
        let url = remote.url().map_err(|_| ManagedSyncError::Validation)?;
        if url != config.repository_url {
            #[cfg(test)]
            if url.starts_with('/') && !url.contains(['?', '#']) {
                test_local.push(name.to_string());
            }
            continue;
        }
        if !safe_managed_remote_url(url) {
            return Err(ManagedSyncError::Validation);
        }
        match remote.pushurl() {
            Ok(Some(url)) if url != config.repository_url || !safe_managed_remote_url(url) => {
                return Err(ManagedSyncError::Validation);
            }
            Ok(_) => {}
            Err(error) if error.code() == git2::ErrorCode::NotFound => {}
            Err(_) => return Err(ManagedSyncError::Validation),
        }
        matching.push(name.to_string());
    }
    // Registry integration tests cannot persist local filesystem URLs because
    // the production registry correctly accepts HTTPS only. Preserve the
    // existing test-only local-remote allowance when there is one unambiguous
    // fixture remote; production builds compile out this branch entirely.
    #[cfg(test)]
    if matching.is_empty() && test_local.len() == 1 {
        return test_local.pop().ok_or(ManagedSyncError::Validation);
    }
    match matching.as_slice() {
        [name] => Ok(name.clone()),
        _ => Err(ManagedSyncError::Validation),
    }
}

fn safe_managed_remote_url(url: &str) -> bool {
    crate::vault_registry::is_safe_https_repository_url(url)
        || (cfg!(test) && url.starts_with('/') && !url.contains(['?', '#']))
        // The credential tests' plain-HTTP server (`git::test_http`).
        || (cfg!(test) && url.starts_with("http://127.0.0.1:"))
}

fn reject_dirty_worktree(repository: &Repository) -> Result<(), ManagedSyncError> {
    let files = changed_paths(repository)?;
    if files.is_empty() {
        Ok(())
    } else {
        Err(dirty_worktree_error(&files))
    }
}

fn dirty_worktree_error(files: &[Vec<u8>]) -> ManagedSyncError {
    ManagedSyncError::DirtyWorkingCopy {
        files: escaped_paths(files),
    }
}

/// What [`prepare_two_way_worktree`] did: whether it committed, and the
/// files inside the Vault it had to leave out, as repository-relative paths.
#[derive(Default)]
struct PreparedWorktree {
    committed: bool,
    left_out: LeftOut,
}

impl PreparedWorktree {
    /// Report what was left out once the rest of the turn has gone through, so
    /// none of it holds back the other notes (#638, #890, #969). A turn has one
    /// error, so each kind waits until the ones before it are dealt with.
    fn report_left_out(&self) -> Result<(), ManagedSyncError> {
        let LeftOut {
            too_large,
            unreadable,
            repositories,
            undecodable,
        } = &self.left_out;
        if !too_large.is_empty() {
            Err(ManagedSyncError::LeftOutTooLarge {
                files: escaped_paths(too_large),
            })
        } else if !unreadable.is_empty() {
            Err(ManagedSyncError::LeftOutUnreadable {
                files: escaped_paths(unreadable),
            })
        } else if !repositories.is_empty() {
            Err(ManagedSyncError::LeftOutRepository {
                folders: escaped_paths(repositories),
            })
        } else if !undecodable.is_empty() {
            Err(ManagedSyncError::UnsupportedFileNames {
                files: escaped_paths(undecodable),
            })
        } else {
            Ok(())
        }
    }
}

fn prepare_two_way_worktree(
    repository: &Repository,
    config: &ManagedSyncConfig,
    ledger: &WriteLedger,
) -> Result<PreparedWorktree, ManagedSyncError> {
    let vault_relative = vault_relative_path(repository, config)?;
    let files = changed_paths(repository)?;
    let outside = files
        .iter()
        .filter(|path| !super::status_bytes_in_vault(path, &vault_relative))
        .cloned()
        .collect::<Vec<_>>();
    if !outside.is_empty() {
        return Err(dirty_worktree_error(&outside));
    }
    if files.is_empty() {
        let index = repository
            .index()
            .map_err(|_| ManagedSyncError::Validation)?;
        let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
        return Ok(PreparedWorktree {
            committed: false,
            left_out: not_seen_by_git(&index, workdir, &vault_relative),
        });
    }
    commit_vault_drift(repository, config, &vault_relative, ledger)
}

/// Every path Git reports as changed, in the index as it is on disk.
fn changed_paths(repository: &Repository) -> Result<Vec<Vec<u8>>, ManagedSyncError> {
    repository
        .index()
        .and_then(|mut index| index.read(false))
        .and_then(|()| read_changes(repository))
        .map(|changes| changes.into_iter().map(|change| change.path).collect())
        .map_err(|_| ManagedSyncError::Validation)
}

fn vault_relative_path(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<PathBuf, ManagedSyncError> {
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    config
        .vault_path
        .canonicalize()
        .map_err(|_| ManagedSyncError::Validation)?
        .strip_prefix(
            workdir
                .canonicalize()
                .map_err(|_| ManagedSyncError::Validation)?,
        )
        .map(Path::to_path_buf)
        .map_err(|_| ManagedSyncError::Validation)
}

fn commit_vault_drift(
    repository: &Repository,
    config: &ManagedSyncConfig,
    vault_relative: &Path,
    ledger: &WriteLedger,
) -> Result<PreparedWorktree, ManagedSyncError> {
    let parent = repository
        .head()
        .ok()
        .and_then(|head| head.peel_to_commit().ok());
    // The repository hands out one shared index, so what is seeded here goes
    // back to what the disk holds before the rest of the turn reads it.
    let mut index = repository
        .index()
        .map_err(|_| ManagedSyncError::Validation)?;
    let parent_tree = parent
        .as_ref()
        .map(|parent| parent.tree())
        .transpose()
        .map_err(|_| ManagedSyncError::Validation)?;
    let marked =
        seed_index(&mut index, parent_tree.as_ref()).map_err(|_| ManagedSyncError::Validation)?;
    let (changed, left_out) =
        stage_vault_drift(repository, &mut index, vault_relative, &marked, true)
            .map_err(|_| ManagedSyncError::Validation)?;
    let tree = repository
        .find_tree(
            index
                .write_tree_to(repository)
                .map_err(|_| ManagedSyncError::Validation)?,
        )
        .map_err(|_| ManagedSyncError::Validation)?;
    if parent_tree
        .as_ref()
        .is_some_and(|parent_tree| parent_tree.id() == tree.id())
    {
        catch_up_index(repository).map_err(|_| ManagedSyncError::Validation)?;
        return Ok(PreparedWorktree {
            committed: false,
            left_out,
        });
    }

    let signature = signature(config)?;
    let parents = parent.iter().collect::<Vec<_>>();
    note_index_base(repository, parent_tree.as_ref());
    // Reached only once this commit is certain, so a turn that found no drift
    // has already returned above with the batch untouched (issue #249).
    ledger.commit_batch(|batch| {
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                &batch.message(&config.vault_path, &changed),
                &tree,
                &parents,
            )
            .map(|_| true)
            .map_err(|_| ManagedSyncError::Validation)
    })?;

    // `commit` advances HEAD but does not update the on-disk index.
    refresh_index(repository, &mut index, parent_tree.as_ref(), &tree)
        .map_err(|_| ManagedSyncError::Validation)?;
    Ok(PreparedWorktree {
        committed: true,
        left_out,
    })
}

fn fetch(repository: &Repository, config: &ManagedSyncConfig) -> Result<(), ManagedSyncError> {
    let remote_name = managed_remote_name(repository, config)?;
    let mut remote = repository
        .find_remote(&remote_name)
        .map_err(|_| ManagedSyncError::Validation)?;
    super::bound_network_waits();
    let mut options = FetchOptions::new();
    let (callbacks, offers) = managed_remote_callbacks(config);
    options.remote_callbacks(callbacks);
    remote
        .fetch(&[&config.branch], Some(&mut options), None)
        .map_err(|error| classify_remote_error(&error, offers.as_ref()))
}

/// Distinguish a credential rejection and a file over the size limit from
/// any other remote failure.
fn classify_remote_error(
    error: &git2::Error,
    offers: Option<&super::CredentialOffers>,
) -> ManagedSyncError {
    if super::sign_in_rejected(error, offers) {
        ManagedSyncError::Authentication
    } else if super::object_too_large(error) {
        ManagedSyncError::FileTooLarge { files: Vec::new() }
    } else {
        ManagedSyncError::Remote
    }
}

struct BranchRelation {
    ahead: usize,
    behind: usize,
    local_oid: git2::Oid,
    remote_oid: git2::Oid,
}

/// The configured branch's local head and the remote's as last fetched.
fn graph_tips(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<(git2::Oid, git2::Oid), ManagedSyncError> {
    let remote_name = managed_remote_name(repository, config)?;
    let local = repository
        .refname_to_id(&format!("refs/heads/{}", config.branch))
        .map_err(|_| ManagedSyncError::Validation)?;
    let remote = repository
        .refname_to_id(&format!("refs/remotes/{remote_name}/{}", config.branch))
        .map_err(|_| ManagedSyncError::Remote)?;
    Ok((local, remote))
}

fn graph(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<BranchRelation, ManagedSyncError> {
    let (local, remote) = graph_tips(repository, config)?;
    let (ahead, behind) = repository
        .graph_ahead_behind(local, remote)
        .map_err(|_| ManagedSyncError::Validation)?;
    Ok(BranchRelation {
        ahead,
        behind,
        local_oid: local,
        remote_oid: remote,
    })
}

/// Open the checkout and prove it again. The download is the longest part of a
/// turn, and an operator may have committed, staged, switched branches or begun
/// a merge meanwhile. With changes of the remote's to take in, this first waits
/// for another Git process to let go of the index. One that does not let go stops
/// the turn here, with every file as it was (#896).
fn reopen_after_fetch(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<Repository, ManagedSyncError> {
    if graph(repository, config)?.behind > 0 {
        wait_for_index(repository).map_err(|_| ManagedSyncError::Validation)?;
    }
    open_repository(config)
}

/// Whether nothing stops the branch from moving on from `expected`: no other
/// process holds it, and it is checked out and still there. Asked before anything
/// is written, since a branch that cannot follow leaves a fast-forward's files
/// behind as local changes, or a merge half done (#896).
fn branch_can_move(
    repository: &Repository,
    config: &ManagedSyncConfig,
    expected: git2::Oid,
) -> Result<bool, git2::Error> {
    let reference = format!("refs/heads/{}", config.branch);
    let mut branch = repository.transaction()?;
    branch.lock_ref(&reference)?;
    let head = repository.head()?;
    Ok(head.name_bytes() == reference.as_bytes() && head.target() == Some(expected))
}

/// Take in the remote's changes, by fast-forward or by merge, around what an
/// operator staged in the Vault. libgit2 refuses to merge over staged content,
/// and both ways end by writing out the index they worked on, so the staging is
/// taken out of that index first and put back afterwards, whether the remote's
/// changes went in or a conflict was found (#894).
fn integrate(
    repository: &Repository,
    config: &ManagedSyncConfig,
    relation: &BranchRelation,
) -> Result<(), ManagedSyncError> {
    reject_unfinished_operation(repository)?;
    if !branch_can_move(repository, config, relation.local_oid).unwrap_or(false) {
        return Err(ManagedSyncError::Validation);
    }
    let staged = take_out_staging(repository).map_err(|_| ManagedSyncError::Validation)?;
    let outcome = if relation.ahead == 0 {
        fast_forward(repository, config, relation)
    } else {
        merge_remote(repository, config, relation)
    };
    let put_back = put_back_staging(repository, staged).map_err(|_| ManagedSyncError::Validation);
    outcome.and(put_back)
}

/// Set every staged path back to what `HEAD` holds, in memory only, and return
/// what was staged there. Every other entry stays as it is. The index is read
/// afresh, or an operator's commit since would read as staging of its reverse.
fn take_out_staging(repository: &Repository) -> Result<Staging, git2::Error> {
    catch_up_index(repository)?;
    let head = repository.head()?.peel_to_tree()?;
    let mut index = repository.index()?;
    let marked = skip_worktree_paths(&index);
    let staged = staging(&index, Some(&head))?;
    let committed = staged
        .keys()
        .map(|path| {
            let entry = tracked_file(&head, path).map(|(id, mode)| index_entry(path, id, mode));
            (path.clone(), entry)
        })
        .collect::<Staging>();
    set_entries(&mut index, committed.iter())?;
    restore_skip_worktree(&mut index, &marked)?;
    Ok(staged)
}

/// Put back on disk what [`take_out_staging`] took out. A path the remote
/// changed too keeps its staged version: that one exists nowhere else, and the
/// remote's is in `HEAD`. A path only announced with `git add -N` has no such
/// version, and gives way to what the remote put there. What another process
/// staged at a path meanwhile is newer, and is kept instead (#896).
///
/// A merge an operator began meanwhile keeps its own index, where a staged entry
/// would settle a conflict.
fn put_back_staging(repository: &Repository, mut staged: Staging) -> Result<(), git2::Error> {
    if staged.is_empty() {
        return Ok(());
    }
    let head = repository.head()?.peel_to_tree()?;
    let gives_way = |path: &Path| {
        tracked_entry(&head, path).is_some()
            || path.ancestors().any(|folder| {
                tracked_entry(&head, folder)
                    .is_some_and(|(_, mode)| mode != i32::from(git2::FileMode::Tree))
            })
    };
    staged
        .retain(|path, entry| !(entry.as_ref().is_some_and(is_only_announced) && gives_way(path)));
    update_index(&mut repository.index()?, |index| {
        if repository.state() != git2::RepositoryState::Clean || index.has_conflicts() {
            return Ok(());
        }
        let newer = staging(index, Some(&head))?;
        let remembered = staged.iter().filter(|(path, _)| !newer.contains_key(*path));
        // The newer ones too, for the sizes [`staging`] took off them.
        set_entries(index, remembered.chain(&newer))
    })
}

fn fast_forward(
    repository: &Repository,
    config: &ManagedSyncConfig,
    relation: &BranchRelation,
) -> Result<(), ManagedSyncError> {
    let remote = commit_tree(repository, relation.remote_oid)?;
    let commit = || Ok(relation.remote_oid);
    move_branch(
        repository,
        config,
        relation.local_oid,
        &remote,
        None,
        commit,
    )
}

fn commit_tree(
    repository: &Repository,
    commit: git2::Oid,
) -> Result<git2::Tree<'_>, ManagedSyncError> {
    repository
        .find_commit(commit)
        .and_then(|commit| commit.tree())
        .map_err(|_| ManagedSyncError::Validation)
}

/// Bring `tree` to the disk, the index and the branch, from the commit `local`.
/// `commit` gives the commit that holds `tree`, and is asked for it once nothing
/// on disk is in the way.
///
/// A file marked `skip-worktree` and missing from disk moves on in the index and
/// the branch only: libgit2 refuses to update a file that is not there, so the
/// checkout is given such a file as `local` has it (#969).
///
/// `merging` is the other commit of a merge. The repository says it is in one while
/// the files are written, so that a process killed then leaves a merge to abort,
/// not notes cut short that the next turn would commit.
fn move_branch(
    repository: &Repository,
    config: &ManagedSyncConfig,
    local: git2::Oid,
    tree: &git2::Tree<'_>,
    merging: Option<git2::Oid>,
    commit: impl FnOnce() -> Result<git2::Oid, ManagedSyncError>,
) -> Result<(), ManagedSyncError> {
    let reference = format!("refs/heads/{}", config.branch);
    let local_tree = commit_tree(repository, local)?;
    reject_a_link_out_of_the_repository(repository, config, &local_tree, tree)?;
    let hidden = hidden_files_changed(repository, &local_tree, tree)?;
    let on_disk = tree_for_disk(repository, &local_tree, tree, &hidden)
        .map_err(|_| ManagedSyncError::Validation)?;
    reject_closed_folders_in_the_way(repository, &local_tree, &on_disk)?;
    reject_unsafe_checkout(repository, &on_disk)?;
    let commit = commit()?;
    note_index_base(repository, Some(&local_tree));
    let merge_head = repository.path().join("MERGE_HEAD");
    if let Some(other) = merging {
        let mut file = std::fs::File::create_new(&merge_head).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                unfinished_operation_error(repository)
            } else {
                ManagedSyncError::Validation
            }
        })?;
        if writeln!(file, "{other}").is_err() {
            let _ = std::fs::remove_file(&merge_head);
            return Err(ManagedSyncError::Validation);
        }
    }
    let end_merge = || match merging {
        Some(_) => std::fs::remove_file(&merge_head).map_err(|_| ManagedSyncError::Validation),
        None => Ok(()),
    };
    let index_written = match check_out(repository, &local_tree, &on_disk) {
        Ok(index_written) => index_written,
        Err(error) => {
            let in_the_way = changes_in_the_way(repository, &on_disk);
            // Refused before anything was written, or stopped half way.
            if error.code() == git2::ErrorCode::Conflict
                || in_the_way.as_ref().is_some_and(Vec::is_empty)
            {
                end_merge()?;
            }
            return Err(uncommitted_files_in_the_way(
                repository,
                &in_the_way.unwrap_or_default(),
            ));
        }
    };
    // Not over a commit another process made since the branch was looked at.
    repository
        .reference_matching(&reference, commit, true, local, "hatchdoor sync")
        .map_err(|_| ManagedSyncError::Validation)?;
    repository
        .set_head(&reference)
        .map_err(|_| ManagedSyncError::Validation)?;
    end_merge()?;
    if index_written && hidden.is_empty() {
        forget_index_base(repository);
        return Ok(());
    }
    let bring_up_index = || {
        let mut index = repository.index()?;
        for (path, entry) in &hidden {
            match entry {
                Some(entry) => index.add(&git2::IndexEntry {
                    path: path.as_os_str().as_bytes().to_vec(),
                    ..*entry
                })?,
                None => index.remove(path, 0)?,
            }
        }
        // What the index on disk is level with by now.
        let parent = if index_written { &on_disk } else { &local_tree };
        refresh_index(repository, &mut index, Some(parent), tree)
    };
    bring_up_index().map_err(|_| ManagedSyncError::Validation)
}

/// The files marked `skip-worktree` and missing from disk that `tree` holds
/// otherwise than `local`, each with its entry in `tree`, still marked, or `None`
/// for one it holds no more. One whose place in `tree` a folder or another file
/// takes is not among them: libgit2 takes that removal itself.
fn hidden_files_changed(
    repository: &Repository,
    local: &git2::Tree<'_>,
    tree: &git2::Tree<'_>,
) -> Result<HiddenFiles, ManagedSyncError> {
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    let marked = marked_files(repository)?;
    Ok(marked_files_changed(repository, &marked, Some(local), tree)
        .map_err(|_| ManagedSyncError::Validation)?
        .into_iter()
        .filter(|path| is_hidden(workdir, path) && tracked_file(local, path).is_some())
        .filter_map(|path| {
            let Some((id, mode)) = tracked_file(tree, &path) else {
                let is_taken = path.ancestors().any(|taken| {
                    tracked_entry(tree, taken).is_some_and(|(_, mode)| {
                        taken == path || mode != i32::from(git2::FileMode::Tree)
                    })
                });
                return (!is_taken).then_some((path, None));
            };
            let mut entry = index_entry(&path, id, mode);
            entry.flags_extended |= SKIP_WORKTREE;
            Some((path, Some(entry)))
        })
        .collect())
}

/// See [`hidden_files_changed`].
type HiddenFiles = BTreeMap<PathBuf, Option<git2::IndexEntry>>;

/// `tree` with each of the `hidden` files as `local` has it.
fn tree_for_disk<'repo>(
    repository: &'repo Repository,
    local: &git2::Tree<'_>,
    tree: &git2::Tree<'repo>,
    hidden: &HiddenFiles,
) -> Result<git2::Tree<'repo>, git2::Error> {
    if hidden.is_empty() {
        return Ok(tree.clone());
    }
    super::accept_missing_contents();
    let mut index = git2::Index::new()?;
    index.read_tree(tree)?;
    for path in hidden.keys() {
        if let Some((id, mode)) = tracked_file(local, path) {
            index.add(&index_entry(path, id, mode))?;
        }
    }
    repository.find_tree(index.write_tree_to(repository)?)
}

/// Whether a file marked `skip-worktree` is off the disk, as a sparse checkout
/// leaves it. A folder of its name does not count as the file.
fn is_hidden(workdir: &Path, path: &Path) -> bool {
    match look_at(workdir, path) {
        OnDisk::Gone => true,
        OnDisk::Here => {
            std::fs::symlink_metadata(workdir.join(path)).is_ok_and(|found| found.is_dir())
        }
        OnDisk::Unreadable(_) => false,
    }
}

/// Bring what `target` holds otherwise than `local` to the disk, and return
/// whether the index was written too.
///
/// libgit2 walks the whole working tree for this, and gives up at a folder it
/// cannot open before it writes anything. It then gets the changed paths alone
/// (#969). Not from the start: the walk is also what finds a file in the way whose
/// name differs in case only, so a repository that ignores case has no second try.
fn check_out(
    repository: &Repository,
    local: &git2::Tree<'_>,
    target: &git2::Tree<'_>,
) -> Result<bool, git2::Error> {
    let everything = index_written(repository.checkout_tree(
        target.as_object(),
        Some(&mut safe_checkout_keeping_ignored()),
    ));
    let Err(error) = everything else {
        return everything;
    };
    let ignores_case = repository
        .config()
        .and_then(|config| config.get_bool("core.ignorecase"))
        .unwrap_or(false);
    let nothing_written =
        || changes_in_the_way(repository, target).is_some_and(|files| files.is_empty());
    if error.class() != git2::ErrorClass::Os || ignores_case || !nothing_written() {
        return Err(error);
    }
    let diff = repository.diff_tree_to_tree(Some(local), Some(target), None)?;
    if diff.deltas().len() == 0 {
        return Ok(false);
    }
    let mut checkout = safe_checkout_keeping_ignored();
    checkout.disable_pathspec_match(true);
    // libgit2 starts from what all the paths begin with, and reads a backslash in
    // that as an escape. These two have nothing in common with any.
    checkout.path("\u{1}").path("\u{2}");
    for delta in diff.deltas() {
        if let Some(path) = delta.new_file().path_bytes() {
            checkout.path(path);
        }
    }
    index_written(repository.checkout_tree(target.as_object(), Some(&mut checkout)))
}

/// Whether a checkout that went through wrote the index. libgit2 does so last,
/// once every file is on disk and the index in memory is right, so when another
/// Git process holds it the checkout itself is done. Stopping there would leave
/// files that read as local changes (#896).
fn index_written(checkout: Result<(), git2::Error>) -> Result<bool, git2::Error> {
    match checkout {
        Ok(()) => Ok(true),
        Err(error) if is_locked(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Merge the remote's commits into the local ones. The merge is worked out in
/// memory and comes to disk the way a fast-forward does, so one that conflicts
/// writes nothing and leaves nothing to undo (#969).
fn merge_remote(
    repository: &Repository,
    config: &ManagedSyncConfig,
    relation: &BranchRelation,
) -> Result<(), ManagedSyncError> {
    let remote_name = managed_remote_name(repository, config)?;
    let result = merge_result_tree(repository, relation.local_oid, relation.remote_oid)?;
    reject_merge_into_marked_files(repository, &result)?;
    let merging = Some(relation.remote_oid);
    move_branch(
        repository,
        config,
        relation.local_oid,
        &result,
        merging,
        || {
            let signature = signature(config)?;
            let commit_of = |commit| {
                repository
                    .find_commit(commit)
                    .map_err(|_| ManagedSyncError::Validation)
            };
            repository
                .commit(
                    None,
                    &signature,
                    &signature,
                    &format!("Merge remote {remote_name}/{}", config.branch),
                    &result,
                    &[
                        &commit_of(relation.local_oid)?,
                        &commit_of(relation.remote_oid)?,
                    ],
                )
                .map_err(|_| ManagedSyncError::Validation)
        },
    )
}

/// The uncommitted changes at paths `target` holds otherwise than `HEAD`, or
/// `None` when they cannot be told.
fn changes_in_the_way(repository: &Repository, target: &git2::Tree<'_>) -> Option<Vec<Vec<u8>>> {
    let head = head_tree(repository).ok()?;
    let diff = repository
        .diff_tree_to_tree(Some(&head), Some(target), None)
        .ok()?;
    let mut files = changed_paths(repository).ok()?;
    files.retain(|file| {
        let file = path_from_bytes(file);
        diff.deltas()
            .any(|delta| delta.new_file().path() == Some(file))
    });
    Some(files)
}

/// Why libgit2 refused to write over the uncommitted `files`. The usual one
/// is a left-out file that the merge reached by following a rename, which
/// [`reject_too_large_files_in_the_way`] cannot see (#890).
fn uncommitted_files_in_the_way(repository: &Repository, files: &[Vec<u8>]) -> ManagedSyncError {
    let too_large = files
        .iter()
        .filter(|file| {
            repository
                .workdir()
                .is_some_and(|workdir| too_large_on_disk(workdir, path_from_bytes(file)).is_some())
        })
        .map(|file| super::escaped_path(file))
        .collect::<Vec<_>>();
    if !too_large.is_empty() {
        ManagedSyncError::FileTooLarge { files: too_large }
    } else if !files.is_empty() {
        dirty_worktree_error(files)
    } else {
        // Something changed in the meantime.
        match changed_paths(repository) {
            Ok(changed) if !changed.is_empty() => dirty_worktree_error(&changed),
            _ => ManagedSyncError::Validation,
        }
    }
}

/// A safe checkout that also treats an ignored file in its way as a conflict.
/// libgit2's safe mode alone counts ignored files as expendable, and a Vault
/// note can sit in an ignored path: Hatchdoor writes there whatever the
/// checkout's ignore rules say, and never commits it (#623).
fn safe_checkout_keeping_ignored() -> git2::build::CheckoutBuilder<'static> {
    let mut checkout = git2::build::CheckoutBuilder::new();
    checkout.safe().overwrite_ignored(false);
    checkout
}

fn head_tree(repository: &Repository) -> Result<git2::Tree<'_>, ManagedSyncError> {
    repository
        .head()
        .and_then(|head| head.peel_to_tree())
        .map_err(|_| ManagedSyncError::Validation)
}

/// The tree a merge of `remote_oid` into `local_oid` ends in, worked out in
/// memory, or the [`ManagedSyncError::Conflict`] it ends in. libgit2 can write a
/// conflict out too, but it puts both sides of some beside each other, as
/// `C.md~HEAD` and `C.md~<commit>`, which no index entry names and nothing can
/// tell from a note (#969). It does so where a file and a folder share a name as
/// well, and may even take that for a clean merge, see
/// [`files_named_like_a_folder`] (#895).
///
/// Pairing renames and merging one file's two versions read whole files, so a
/// file over the size limit can stop the merge here, reported as
/// [`ManagedSyncError::FileTooLarge`]. When a merge that will conflict has such a
/// file among its changes, the conflict is what is reported (#863). Otherwise a
/// file in the way of the remote's own changes comes first: a conflict resolved
/// elsewhere would only run into it.
fn merge_result_tree(
    repository: &Repository,
    local_oid: git2::Oid,
    remote_oid: git2::Oid,
) -> Result<git2::Tree<'_>, ManagedSyncError> {
    let local = repository
        .find_commit(local_oid)
        .map_err(|_| ManagedSyncError::Validation)?;
    let remote = repository
        .find_commit(remote_oid)
        .map_err(|_| ManagedSyncError::Validation)?;
    let mut merged = repository
        .merge_commits(&local, &remote, None)
        .map_err(|error| {
            if super::object_too_large(&error) {
                ManagedSyncError::FileTooLarge {
                    files: large_files_changed_since_the_split(repository, &local, &remote)
                        .unwrap_or_default()
                        .into_iter()
                        .collect(),
                }
            } else {
                ManagedSyncError::Validation
            }
        })?;
    let clashing = files_named_like_a_folder(&merged);
    if merged.has_conflicts() || !clashing.is_empty() {
        let large = large_files_changed_since_the_split(repository, &local, &remote)
            .map_err(|_| ManagedSyncError::Validation)?;
        if large.is_empty() && clashing.is_empty() {
            let remote = remote.tree().map_err(|_| ManagedSyncError::Validation)?;
            reject_unsafe_checkout(repository, &remote)?;
        }
        let mut files = conflict_paths(&mut merged);
        files.extend(
            clashing
                .iter()
                .map(|path| super::escaped_path(path.as_os_str().as_bytes())),
        );
        files.sort();
        files.dedup();
        return Err(ManagedSyncError::Conflict { files });
    }
    merged
        .write_tree_to(repository)
        .and_then(|tree| repository.find_tree(tree))
        .map_err(|_| ManagedSyncError::Validation)
}

/// The files in `merged` that share their name with a folder it holds files
/// in. The disk cannot hold both. Depending on the other names in the folder,
/// libgit2 can miss that conflict, and one side would then replace the other.
fn files_named_like_a_folder(merged: &git2::Index) -> BTreeSet<PathBuf> {
    let paths = merged
        .iter()
        .map(|entry| path_from_bytes(&entry.path).to_path_buf())
        .collect::<BTreeSet<_>>();
    paths
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .filter(|folder| paths.contains(*folder))
        .map(Path::to_path_buf)
        .collect()
}

/// The too-large files among those `diff` adds or changes.
fn large_new_files(repository: &Repository, diff: &git2::Diff<'_>) -> BTreeSet<String> {
    diff.deltas()
        .filter(|delta| is_too_large(repository, delta.new_file().id()))
        .filter_map(|delta| Some(delta.new_file().path()?.to_string_lossy().into_owned()))
        .collect()
}

/// The too-large files in the unpushed commits, to name what stopped a push,
/// or all those the branch holds when none of them is new: a remote that
/// moved since the last fetch can be sent the whole branch. The remote may
/// hold a file under a name this does not know, so it explains a refusal and
/// never predicts one.
fn large_files_a_push_can_need(
    repository: &Repository,
    config: &ManagedSyncConfig,
) -> Result<BTreeSet<String>, ManagedSyncError> {
    let (local, remote) = graph_tips(repository, config)?;
    let find = || -> Result<BTreeSet<String>, git2::Error> {
        let remote_tree = repository.find_commit(remote)?.tree()?;
        let mut unpushed = repository.revwalk()?;
        unpushed.push(local)?;
        unpushed.hide(remote)?;
        let mut files = BTreeSet::new();
        for commit in unpushed {
            let tree = repository.find_commit(commit?)?.tree()?;
            let diff = repository.diff_tree_to_tree(Some(&remote_tree), Some(&tree), None)?;
            files.extend(large_new_files(repository, &diff));
        }
        if files.is_empty() {
            let tree = repository.find_commit(local)?.tree()?;
            let diff = repository.diff_tree_to_tree(None, Some(&tree), None)?;
            files = large_new_files(repository, &diff);
        }
        Ok(files)
    };
    find().map_err(|_| ManagedSyncError::Validation)
}

fn reject_too_large(files: BTreeSet<String>) -> Result<(), ManagedSyncError> {
    if files.is_empty() {
        Ok(())
    } else {
        Err(ManagedSyncError::FileTooLarge {
            files: files.into_iter().collect(),
        })
    }
}

/// The tree the two histories last had in common, if they ever did.
fn split_tree(
    repository: &Repository,
    local: git2::Oid,
    remote: git2::Oid,
) -> Result<Option<git2::Tree<'_>>, git2::Error> {
    match repository.merge_base(local, remote) {
        Ok(oid) => Ok(Some(repository.find_commit(oid)?.tree()?)),
        Err(error) if error.code() == git2::ErrorCode::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The too-large files that either side added, changed or removed since the
/// two histories split: every one a merge of the two could have to read.
fn large_files_changed_since_the_split(
    repository: &Repository,
    local: &git2::Commit<'_>,
    remote: &git2::Commit<'_>,
) -> Result<BTreeSet<String>, git2::Error> {
    let base = split_tree(repository, local.id(), remote.id())?;
    let mut files = BTreeSet::new();
    for side in [local.tree()?, remote.tree()?] {
        // Compared both ways round, so a removed file is a new one once.
        for (from, to) in [(base.as_ref(), Some(&side)), (Some(&side), base.as_ref())] {
            let diff = repository.diff_tree_to_tree(from, to, None)?;
            files.extend(large_new_files(repository, &diff));
        }
    }
    Ok(files)
}

/// Refuse a `target` whose symbolic links lead the Vault's subfolder out of the
/// repository, where the Vault would be wherever the remote says. One that
/// stays inside is the operator's to have, and so is one that leads where the
/// local commit has it already.
fn reject_a_link_out_of_the_repository(
    repository: &Repository,
    config: &ManagedSyncConfig,
    local: &git2::Tree<'_>,
    target: &git2::Tree<'_>,
) -> Result<(), ManagedSyncError> {
    let Ok(subdirectory) = config.vault_path.strip_prefix(&config.repository_path) else {
        return Ok(());
    };
    let outside = leads_out(repository, target, subdirectory);
    if outside.is_some() && outside != leads_out(repository, local, subdirectory) {
        return Err(ManagedSyncError::Validation);
    }
    Ok(())
}

/// Where following `folder` in `tree`, link by link as the disk would, ends
/// when that is not a folder of it. What a link names and the tree does not
/// have is as bad as what is outside: it is `.git`, or nothing a Vault can be
/// in.
fn leads_out(repository: &Repository, tree: &git2::Tree<'_>, folder: &Path) -> Option<PathBuf> {
    /// As many as Linux follows.
    const LINKS: usize = 40;
    let steps = |path: &Path| -> Vec<OsString> {
        let steps = path.components().rev();
        steps.map(|step| step.as_os_str().to_owned()).collect()
    };
    let mut ahead = steps(folder);
    let mut at = PathBuf::new();
    let mut links = 0;
    let ends =
        |at: &Path, ahead: &[OsString]| Some(at.join(ahead.iter().rev().collect::<PathBuf>()));
    while let Some(step) = ahead.pop() {
        match Path::new(&step).components().next() {
            Some(Component::Normal(_)) => at.push(&step),
            Some(Component::ParentDir) if at.pop() => continue,
            Some(Component::CurDir) | None => continue,
            Some(_) => return ends(&at.join(&step), &ahead),
        }
        let entry = tracked_entry(tree, &at);
        let link = entry.filter(|(_, mode)| *mode == i32::from(git2::FileMode::Link));
        let Some((id, _)) = link else {
            let is_folder = entry.is_some_and(|(_, mode)| mode == i32::from(git2::FileMode::Tree));
            if links > 0 && !is_folder {
                return ends(&at, &ahead);
            }
            continue;
        };
        links += 1;
        let Ok(target) = repository.find_blob(id) else {
            return ends(&at, &ahead);
        };
        if links > LINKS {
            return ends(&at, &ahead);
        }
        at.pop();
        ahead.extend(steps(Path::new(OsStr::from_bytes(target.content()))));
    }
    None
}

/// Refuse a checkout of `target` over `HEAD` that could not finish, or that
/// would destroy a file, before anything is written.
fn reject_unsafe_checkout(
    repository: &Repository,
    target: &git2::Tree<'_>,
) -> Result<(), ManagedSyncError> {
    let head = head_tree(repository)?;
    let diff = repository
        .diff_tree_to_tree(Some(&head), Some(target), None)
        .map_err(|_| ManagedSyncError::Validation)?;
    // A checkout removes old files first and writes new ones after, so one it
    // cannot read back would leave a renamed file gone from the disk (#863).
    reject_too_large(large_new_files(repository, &diff))?;
    reject_ignored_files_in_the_way(repository, &head, &diff)
}

/// Refuse a checkout of `target` over `head` that would have to change something
/// in a folder or a file that cannot be opened, or to write into a repository of
/// its own that Git does not track here, as a
/// [`ManagedSyncError::DirtyWorkingCopy`] naming it (#969). libgit2 cannot see
/// what is there: it takes a file it cannot look at for deleted, and one it cannot
/// read for unchanged.
fn reject_closed_folders_in_the_way(
    repository: &Repository,
    head: &git2::Tree<'_>,
    target: &git2::Tree<'_>,
) -> Result<(), ManagedSyncError> {
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    let diff = repository
        .diff_tree_to_tree(Some(head), Some(target), None)
        .map_err(|_| ManagedSyncError::Validation)?;
    let mut in_the_way = BTreeSet::new();
    for delta in diff.deltas() {
        let Some(path) = delta.new_file().path_bytes().map(path_from_bytes) else {
            continue;
        };
        in_the_way.extend(unreadable_at(workdir, path));
        if delta.status() != git2::Delta::Deleted {
            in_the_way.extend(
                path.ancestors()
                    .filter(|folder| !folder.as_os_str().is_empty())
                    .find(|folder| {
                        holds_a_repository(workdir, folder) && tracked_entry(head, folder).is_none()
                    })
                    .map(Path::to_path_buf),
            );
        }
    }
    if in_the_way.is_empty() {
        return Ok(());
    }
    Err(ManagedSyncError::DirtyWorkingCopy {
        files: in_the_way
            .iter()
            .map(|path| super::escaped_path(path.as_os_str().as_bytes()))
            .collect(),
    })
}

/// The files the index on disk marks `skip-worktree`, see [`seed_index`]. During
/// an integration the index in memory follows `HEAD`, so it lacks one that is in
/// no commit.
fn marked_files(repository: &Repository) -> Result<BTreeSet<PathBuf>, ManagedSyncError> {
    git2::Index::open(&repository.path().join("index"))
        .map(|index| skip_worktree_paths(&index))
        .map_err(|_| ManagedSyncError::Validation)
}

/// Refuse to integrate `remote_oid` when it changes a file marked
/// `skip-worktree` that is on disk, as a [`ManagedSyncError::Conflict`] naming
/// it, before anything is written. Such a file's own edits exist nowhere else.
/// libgit2 refuses too, but its status leaves an edited one out, so the turn could
/// not say which (#893). One that is off the disk is in nobody's way, see
/// [`move_branch`].
///
/// A marked file in no commit, staged as new, is always in the way: the index
/// an integration writes out follows `HEAD` and drops its entry with the mark.
/// [`put_back_staging`] would restore both, but after a turn cut short before
/// that the next one would commit the file.
fn reject_marked_files_in_the_way(
    repository: &Repository,
    remote_oid: git2::Oid,
) -> Result<(), ManagedSyncError> {
    let marked = marked_files(repository)?;
    if marked.is_empty() {
        return Ok(());
    }
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    let find = || -> Result<BTreeSet<PathBuf>, git2::Error> {
        let local = repository.head()?.peel_to_commit()?;
        let head = local.tree()?;
        let remote = repository.find_commit(remote_oid)?.tree()?;
        let base = split_tree(repository, local.id(), remote_oid)?;
        let mut files = marked_files_changed(repository, &marked, base.as_ref(), &remote)?;
        files.retain(|path| {
            tracked_entry(&remote, path) != tracked_entry(&head, path) && !is_hidden(workdir, path)
        });
        files.extend(
            marked
                .iter()
                .filter(|path| tracked_entry(&head, path).is_none())
                .cloned(),
        );
        Ok(files)
    };
    reject_marked(find().map_err(|_| ManagedSyncError::Validation)?)
}

/// Refuse a merge whose `result` changes a marked file on disk that the remote
/// did not itself change: it follows a rename made here (#893).
fn reject_merge_into_marked_files(
    repository: &Repository,
    result: &git2::Tree<'_>,
) -> Result<(), ManagedSyncError> {
    let marked = marked_files(repository)?;
    if marked.is_empty() {
        return Ok(());
    }
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    let head = head_tree(repository)?;
    let mut files = marked_files_changed(repository, &marked, Some(&head), result)
        .map_err(|_| ManagedSyncError::Validation)?;
    files.retain(|path| !is_hidden(workdir, path));
    reject_marked(files)
}

fn marked_files_changed(
    repository: &Repository,
    marked: &BTreeSet<PathBuf>,
    from: Option<&git2::Tree<'_>>,
    to: &git2::Tree<'_>,
) -> Result<BTreeSet<PathBuf>, git2::Error> {
    Ok(repository
        .diff_tree_to_tree(from, Some(to), None)?
        .deltas()
        .filter_map(|delta| Some(path_from_bytes(delta.new_file().path_bytes()?).to_path_buf()))
        .filter(|path| marked.contains(path))
        .collect())
}

fn reject_marked(files: BTreeSet<PathBuf>) -> Result<(), ManagedSyncError> {
    if files.is_empty() {
        Ok(())
    } else {
        Err(ManagedSyncError::Conflict {
            files: files
                .iter()
                .map(|path| super::escaped_path(path.as_os_str().as_bytes()))
                .collect(),
        })
    }
}

fn tracked_entry(tree: &git2::Tree<'_>, path: &Path) -> Option<(git2::Oid, i32)> {
    let entry = tree.get_path(path).ok()?;
    Some((entry.id(), entry.filemode()))
}

/// The file, link or submodule `tree` holds at `path`, for an index entry.
fn tracked_file(tree: &git2::Tree<'_>, path: &Path) -> Option<(git2::Oid, u32)> {
    tracked_entry(tree, path)
        .filter(|(_, mode)| *mode != i32::from(git2::FileMode::Tree))
        .map(|(id, mode)| (id, mode as u32))
}

/// Refuse to integrate `remote_oid` when it changes a path where a file left
/// out for its size stands, as [`ManagedSyncError::FileTooLarge`] naming
/// those files, before anything is written. What is on disk there exists
/// nowhere else. libgit2 would refuse to write over it too, but with an error
/// that names nothing (#890).
fn reject_too_large_files_in_the_way(
    repository: &Repository,
    config: &ManagedSyncConfig,
    too_large: &[Vec<u8>],
    remote_oid: git2::Oid,
) -> Result<(), ManagedSyncError> {
    if too_large.is_empty() {
        return Ok(());
    }
    let (local_oid, _) = graph_tips(repository, config)?;
    let find = || -> Result<BTreeSet<String>, git2::Error> {
        let base = split_tree(repository, local_oid, remote_oid)?;
        let remote = repository.find_commit(remote_oid)?.tree()?;
        let diff = repository.diff_tree_to_tree(base.as_ref(), Some(&remote), None)?;
        let changed = diff
            .deltas()
            .filter_map(|delta| {
                let path = delta.new_file().path()?.to_path_buf();
                Some((path, delta.status() == git2::Delta::Deleted))
            })
            .collect::<Vec<_>>();
        Ok(too_large
            .iter()
            .filter(|file| {
                let file = path_from_bytes(file);
                // Beyond the same path, a new remote file can need this one's
                // folder as a file, or this file as a folder.
                changed.iter().any(|(path, deleted)| {
                    path == file || !deleted && (path.starts_with(file) || file.starts_with(path))
                })
            })
            .map(|file| super::escaped_path(file))
            .collect())
    };
    reject_too_large(find().map_err(|_| ManagedSyncError::Validation)?)
}

/// Refuse a checkout of `diff` over `head` that would write over a file
/// existing only in the working tree, as a [`ManagedSyncError::Conflict`]
/// naming those files, before anything is written.
///
/// By the time a turn integrates, every untracked file is either refused as
/// dirt (Pull-only, and outside the Vault), already committed (Two-way), or
/// left out of the commit. One left out for its size has been checked by
/// [`reject_too_large_files_in_the_way`], and one that cannot be opened or lies
/// in a repository of its own by [`reject_closed_folders_in_the_way`]. What
/// remains is a file whose name is not valid UTF-8, or an ignored one: a note in a path the checkout's
/// `.gitignore`, `info/exclude` or `core.excludesFile` covers. A remote file
/// at that path, a remote file where an ignored folder stands, and a remote
/// folder where an ignored file stands would each destroy it, and the note
/// exists nowhere else (ADR-10). `safe_checkout_keeping_ignored` makes
/// libgit2 refuse the same writes; this check runs first so the refusal names
/// the notes.
///
/// A submodule `HEAD` already has is left to libgit2, which never writes into
/// one: its pointer moving is no write over its files, and `HEAD` lists none
/// of them. A new submodule where ignored files stand is checked like a
/// folder.
fn reject_ignored_files_in_the_way(
    repository: &Repository,
    head: &git2::Tree<'_>,
    diff: &git2::Diff<'_>,
) -> Result<(), ManagedSyncError> {
    let workdir = repository.workdir().ok_or(ManagedSyncError::Validation)?;
    let mut in_the_way = BTreeSet::new();
    for delta in diff.deltas() {
        if delta.status() == git2::Delta::Deleted {
            continue;
        }
        let Some(path) = delta.new_file().path() else {
            continue;
        };
        // Walk down from the top: a remote file needs every folder above it
        // to be a folder. The walk stops at the first thing that is not one,
        // a symbolic link included, because the checkout replaces that thing
        // and never writes through it.
        let mut prefix = PathBuf::new();
        for component in path.components() {
            prefix.push(component);
            let Ok(metadata) = std::fs::symlink_metadata(workdir.join(&prefix)) else {
                break;
            };
            if metadata.is_dir() && prefix.as_path() != path {
                continue;
            }
            if !exists_as_named(workdir, &prefix) {
                break;
            }
            if metadata.is_dir() {
                untracked_files_under(workdir, head, &prefix, &mut in_the_way)?;
            } else if tracked_mode(head, &prefix).is_none() {
                in_the_way.insert(prefix.clone());
            }
            break;
        }
    }
    if in_the_way.is_empty() {
        Ok(())
    } else {
        Err(ManagedSyncError::Conflict {
            files: in_the_way
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        })
    }
}

/// True when every component of `path` is on disk under exactly that name. A
/// case-insensitive disk also answers to `notes.md` for a stored `Notes.md`,
/// so a rename by case alone would otherwise look like a file in the way.
/// Read only for a path about to be reported or walked, which is rare.
fn exists_as_named(workdir: &Path, path: &Path) -> bool {
    let mut parent = workdir.to_path_buf();
    path.components().all(|component| {
        let listed = std::fs::read_dir(&parent).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name() == component.as_os_str())
        });
        parent.push(component);
        listed
    })
}

/// The mode `HEAD` tracks `path` with, or `None` when it tracks nothing there.
fn tracked_mode(head: &git2::Tree<'_>, path: &Path) -> Option<i32> {
    head.get_path(path).ok().map(|entry| entry.filemode())
}

/// Add every file under the folder `relative` that `head` does not track to
/// `found`. Symbolic links are listed, never followed, and a submodule's
/// folder is not entered. An empty folder adds nothing: replacing it loses
/// nothing, and libgit2 replaces it.
fn untracked_files_under(
    workdir: &Path,
    head: &git2::Tree<'_>,
    relative: &Path,
    found: &mut BTreeSet<PathBuf>,
) -> Result<(), ManagedSyncError> {
    if tracked_mode(head, relative) == Some(i32::from(git2::FileMode::Commit)) {
        return Ok(());
    }
    let entries =
        std::fs::read_dir(workdir.join(relative)).map_err(|_| ManagedSyncError::Validation)?;
    for entry in entries {
        let entry = entry.map_err(|_| ManagedSyncError::Validation)?;
        let path = relative.join(entry.file_name());
        let is_dir = entry
            .file_type()
            .map_err(|_| ManagedSyncError::Validation)?
            .is_dir();
        if is_dir {
            untracked_files_under(workdir, head, &path, found)?;
        } else if tracked_mode(head, &path).is_none() {
            found.insert(path);
        }
    }
    Ok(())
}

fn conflict_paths(index: &mut git2::Index) -> Vec<String> {
    let mut files = index
        .conflicts()
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|conflict| conflict.our.or(conflict.their))
        .map(|entry| super::escaped_path(&entry.path))
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    files
}

fn push(repository: &Repository, config: &ManagedSyncConfig) -> Result<(), ManagedSyncError> {
    push_refspec(
        repository,
        config,
        &format!("refs/heads/{0}:refs/heads/{0}", config.branch),
    )
}

/// Push one non-forcing `refspec` to the managed remote. A push the remote
/// cannot take as a fast-forward is [`ManagedSyncError::PushRace`], and a
/// ref the remote refused is [`ManagedSyncError::PushRejected`]; callers
/// pushing something other than the configured branch rename those.
fn push_refspec(
    repository: &Repository,
    config: &ManagedSyncConfig,
    refspec: &str,
) -> Result<(), ManagedSyncError> {
    debug_assert!(!refspec.starts_with('+'), "a managed push never forces");
    let remote_name = managed_remote_name(repository, config)?;
    let mut remote = repository
        .find_remote(&remote_name)
        .map_err(|_| ManagedSyncError::Validation)?;
    super::bound_network_waits();
    // libgit2 reports a ref the remote refused to update only through this
    // callback: without one, `git_remote_push` discards the per-ref status
    // and returns success for a push that landed nothing (#323).
    let rejection = std::cell::RefCell::new(None::<String>);
    let (mut callbacks, offers) = managed_remote_callbacks(config);
    callbacks.push_update_reference(|_refname, status| {
        if let Some(reason) = status {
            rejection
                .borrow_mut()
                .get_or_insert_with(|| push_rejection_reason(reason));
        }
        Ok(())
    });
    let mut options = PushOptions::new();
    options.remote_callbacks(callbacks);
    let pushed = remote.push(&[refspec], Some(&mut options));
    drop(options);
    pushed.map_err(|error| {
        if error.code() == git2::ErrorCode::NotFastForward {
            return ManagedSyncError::PushRace;
        }
        match classify_remote_error(&error, offers.as_ref()) {
            // Unlike a refused download, the file is here and has a name.
            ManagedSyncError::FileTooLarge { .. } => ManagedSyncError::FileTooLarge {
                files: large_files_a_push_can_need(repository, config)
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
            },
            other => other,
        }
    })?;
    match rejection.into_inner() {
        Some(reason) => Err(ManagedSyncError::PushRejected { reason }),
        None => Ok(()),
    }
}

/// The remote's rejection text, trimmed to one short line. It reaches every
/// client through the Vault's status, so control characters (a hook can
/// print anything) are dropped and the length is capped.
fn push_rejection_reason(reason: &str) -> String {
    const MAX_CHARS: usize = 200;
    let cleaned = reason
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return "no reason given".to_string();
    }
    if cleaned.chars().count() > MAX_CHARS {
        let mut truncated = cleaned.chars().take(MAX_CHARS).collect::<String>();
        truncated.push('…');
        truncated
    } else {
        cleaned
    }
}

/// The callbacks every fetch and push to the managed remote starts from.
/// Public HTTPS sets no credential callback; supplied credentials are offered
/// to the configured remote alone, once per URL (#638).
fn managed_remote_callbacks<'a>(
    config: &ManagedSyncConfig,
) -> (RemoteCallbacks<'a>, Option<super::CredentialOffers>) {
    let mut callbacks = RemoteCallbacks::new();
    let offers = config.credentials.as_ref().map(|credentials| {
        super::offer_credentials_once(
            &mut callbacks,
            &config.repository_url,
            credentials.username.clone(),
            credentials.token.clone(),
        )
    });
    (callbacks, offers)
}

fn signature(config: &ManagedSyncConfig) -> Result<Signature<'_>, ManagedSyncError> {
    Signature::now(&config.author_name, &config.author_email)
        .map_err(|_| ManagedSyncError::Validation)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use git2::{Repository, Signature};
    use tempfile::TempDir;

    use super::super::message::WriteRecord;
    use super::*;

    fn commit(repository: &Repository, path: &str, contents: &str, message: &str) {
        let workdir = repository.workdir().expect("workdir");
        if let Some(parent) = workdir.join(path).parent() {
            std::fs::create_dir_all(parent).expect("parent directory");
        }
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
                message,
                &tree,
                &parents,
            )
            .expect("commit");
    }

    fn fixture(mode: ManagedSyncMode) -> (TempDir, ManagedSyncConfig) {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        let source_repository = Repository::init(&source).expect("source repository");
        std::fs::create_dir(source.join("vault")).expect("vault directory");
        commit(&source_repository, "vault/Home.md", "# Home\n", "initial");

        let remote = root.path().join("remote.git");
        Repository::init_bare(&remote).expect("bare remote");
        let mut origin = source_repository
            .remote("origin", remote.to_str().expect("remote path"))
            .expect("origin");
        origin
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("initial push");

        let checkout = root.path().join("checkout");
        Repository::clone(remote.to_str().expect("remote path"), &checkout).expect("checkout");
        (
            root,
            ManagedSyncConfig {
                repository_path: checkout.clone(),
                vault_path: checkout.join("vault"),
                repository_url: remote.to_string_lossy().into_owned(),
                branch: "master".to_string(),
                mode,
                credentials: None,
                author_name: "Hatchdoor".to_string(),
                author_email: "hatchdoor@example.test".to_string(),
            },
        )
    }

    fn stage(repository: &Repository, path: &str) {
        let mut index = repository.index().expect("operator index");
        index.add_path(Path::new(path)).expect("stage");
        index.write().expect("write operator staging");
    }

    fn git(directory: &Path, arguments: &[&str]) {
        let status = std::process::Command::new("git")
            .args(arguments)
            .current_dir(directory)
            .status()
            .expect("run git");
        assert!(status.success(), "git {arguments:?}");
    }

    /// Commit straight into the bare remote, past the size limit a push from
    /// a clone would meet.
    fn remote_tree_commit(
        root: &Path,
        message: &str,
        edit: impl FnOnce(&Repository, &mut git2::Index),
    ) {
        let remote = Repository::open_bare(root.join("remote.git")).expect("remote");
        let parent = remote
            .find_reference("refs/heads/master")
            .and_then(|reference| reference.peel_to_commit())
            .expect("remote head");
        let mut index = git2::Index::new().expect("index");
        index
            .read_tree(&parent.tree().expect("remote tree"))
            .expect("read tree");
        edit(&remote, &mut index);
        let tree = index.write_tree_to(&remote).expect("write tree");
        let signature = Signature::now("Remote", "remote@example.test").expect("signature");
        remote
            .commit(
                Some("refs/heads/master"),
                &signature,
                &signature,
                message,
                &remote.find_tree(tree).expect("tree"),
                &[&parent],
            )
            .expect("remote commit");
    }

    fn put(
        repository: &Repository,
        index: &mut git2::Index,
        path: impl AsRef<[u8]>,
        contents: &[u8],
    ) {
        let id = repository.blob(contents).expect("blob");
        index
            .add(&index_entry(path_from_bytes(path.as_ref()), id, 0o100_644))
            .expect("index entry");
    }

    fn large_file() -> Vec<u8> {
        vec![0; usize::try_from(super::super::MAX_OBJECT_BYTES).expect("limit") + 1]
    }

    /// A checkout as an earlier Hatchdoor left it: it holds a file over the
    /// size limit, in a pack. Git itself makes it, having no such limit.
    fn fixture_holding_a_large_file(mode: ManagedSyncMode) -> (TempDir, ManagedSyncConfig) {
        super::super::lower_object_limit();
        let (root, config) = fixture(mode);
        remote_tree_commit(root.path(), "add a large file", |remote, index| {
            put(remote, index, "vault/big.bin", &large_file());
        });
        std::fs::remove_dir_all(&config.repository_path).expect("drop the first checkout");
        git(
            root.path(),
            &["clone", "-q", &config.repository_url, "checkout"],
        );
        git(&config.repository_path, &["repack", "-adq"]);
        (root, config)
    }

    fn rename_the_large_file(remote: &Repository, index: &mut git2::Index) {
        index
            .remove_path(Path::new("vault/big.bin"))
            .expect("remove the old name");
        put(remote, index, "vault/moved.bin", &large_file());
    }

    fn remove_the_large_file(_: &Repository, index: &mut git2::Index) {
        index
            .remove_path(Path::new("vault/big.bin"))
            .expect("remove");
    }

    fn assert_too_large(config: &ManagedSyncConfig, expected: &[&str]) {
        assert_stopped_untouched(config, &too_large(expected));
    }

    fn assert_conflict_untouched(config: &ManagedSyncConfig, expected: &[&str]) {
        assert_stopped_untouched(
            config,
            &ManagedSyncError::Conflict {
                files: expected.iter().map(|&path| path.to_owned()).collect(),
            },
        );
    }

    /// The turn fails as `expected`, with no merge left open and every file
    /// on disk still what the local commit says.
    fn assert_stopped_untouched(config: &ManagedSyncConfig, expected: &ManagedSyncError) {
        let error = synchronize_managed_checkout(config, &WriteLedger::new())
            .expect_err("the turn must stop");
        assert_eq!(&error, expected);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        assert_eq!(changed_paths(&checkout), Ok(Vec::new()));
    }

    #[test]
    fn a_pull_bringing_a_file_over_the_size_limit_is_refused_as_too_large() {
        super::super::lower_object_limit();
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            let (root, config) = fixture(mode);
            remote_tree_commit(root.path(), "add a large file", |remote, index| {
                put(remote, index, "vault/big.bin", &large_file());
            });

            assert_too_large(&config, &[]);

            assert!(!config.vault_path.join("big.bin").exists());
        }
    }

    #[test]
    fn a_file_at_the_size_limit_still_syncs() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        remote_tree_commit(root.path(), "add a file", |remote, index| {
            put(remote, index, "vault/big.bin", &large_file()[1..]);
        });

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("within the limit");

        assert!(config.vault_path.join("big.bin").exists());
    }

    /// The library removes the old name before it finds it cannot write the
    /// new one, so this must be refused before the checkout starts.
    #[test]
    fn a_remote_rename_of_a_large_file_is_refused_with_the_file_still_on_disk() {
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            let (root, config) = fixture_holding_a_large_file(mode);
            remote_tree_commit(root.path(), "rename", rename_the_large_file);

            assert_too_large(&config, &["vault/moved.bin"]);

            assert!(config.vault_path.join("big.bin").exists());
        }
    }

    #[test]
    fn a_merge_that_would_write_a_large_file_is_refused_with_both_sides_kept() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "rename", rename_the_large_file);
        std::fs::write(config.vault_path.join("Local.md"), "# Local\n").expect("local note");

        assert_too_large(&config, &["vault/moved.bin"]);

        assert!(config.vault_path.join("big.bin").exists());
        assert!(config.vault_path.join("Local.md").exists());
    }

    /// Pairing renames reads the removed file, so the merge itself fails.
    #[test]
    fn a_merge_that_has_to_read_a_large_file_is_refused_and_names_it() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "remote note", |remote, index| {
            put(remote, index, "vault/Remote.md", b"# Remote\n");
        });
        std::fs::remove_file(config.vault_path.join("big.bin")).expect("delete locally");
        std::fs::write(config.vault_path.join("Local.md"), "# Local\n").expect("local note");

        assert_too_large(&config, &["vault/big.bin"]);

        assert!(!config.vault_path.join("Remote.md").exists());
        assert!(config.vault_path.join("Local.md").exists());
    }

    #[test]
    fn a_note_conflict_beside_a_removed_large_file_leaves_the_file_on_disk() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "remove and edit", |remote, index| {
            remove_the_large_file(remote, index);
            put(remote, index, "vault/Home.md", b"remote\n");
        });
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");

        assert_conflict_untouched(&config, &["vault/Home.md"]);

        assert!(config.vault_path.join("big.bin").exists());
    }

    #[test]
    fn a_note_conflict_beside_a_renamed_large_file_is_still_a_conflict() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "rename and edit", |remote, index| {
            rename_the_large_file(remote, index);
            put(remote, index, "vault/Home.md", b"remote\n");
        });
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");

        assert_conflict_untouched(&config, &["vault/Home.md"]);

        assert!(config.vault_path.join("big.bin").exists());
    }

    #[test]
    fn a_note_conflict_beside_a_locally_deleted_large_file_is_still_a_conflict() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "edit", |remote, index| {
            put(remote, index, "vault/Home.md", b"remote\n");
        });
        std::fs::remove_file(config.vault_path.join("big.bin")).expect("delete locally");
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");

        assert_conflict_untouched(&config, &["vault/Home.md"]);
    }

    /// The remote's removal is merged, but the local commit made before it
    /// still holds the file, so the push has to read it. Nothing is lost, and
    /// a push with Git itself, which has no limit, is the way out.
    #[test]
    fn a_push_stopped_by_a_file_the_remote_removed_names_it_until_git_pushes() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "remove", remove_the_large_file);
        std::fs::write(config.vault_path.join("Local.md"), "# Local\n").expect("local note");

        assert_too_large(&config, &["vault/big.bin"]);
        assert_too_large(&config, &["vault/big.bin"]);
        assert!(config.vault_path.join("Local.md").exists());

        let checkout = &config.repository_path;
        git(checkout, &["push", "-q"]);
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("back in sync");
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Local.md"), "# Local\n");
    }

    fn too_large(files: &[&str]) -> ManagedSyncError {
        ManagedSyncError::FileTooLarge {
            files: files.iter().map(|&path| path.to_owned()).collect(),
        }
    }

    fn left_out(files: &[&str]) -> ManagedSyncError {
        ManagedSyncError::LeftOutTooLarge {
            files: files.iter().map(|&path| path.to_owned()).collect(),
        }
    }

    fn remote_repository(root: &TempDir) -> Repository {
        Repository::open_bare(root.path().join("remote.git")).expect("remote")
    }

    fn is_at_head(repository: &Repository, path: &str) -> bool {
        head_tree(repository)
            .expect("head tree")
            .get_path(Path::new(path))
            .is_ok()
    }

    /// `vault/clip.bin` is committed and synced small, then outgrows the limit.
    fn fixture_with_a_grown_file() -> (TempDir, ManagedSyncConfig) {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("clip.bin"), "small\n").expect("small file");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync it small");
        std::fs::write(config.vault_path.join("clip.bin"), large_file()).expect("grow it");
        (root, config)
    }

    #[test]
    fn a_new_file_over_the_size_limit_is_left_out_and_named_while_the_rest_syncs() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let big = config.vault_path.join("big.bin");
        std::fs::write(&big, large_file()).expect("large file");
        std::fs::write(config.vault_path.join("Note.md"), "note\n").expect("note");
        remote_commit(root.path(), "vault/Remote.md", "remote\n", "remote note");

        assert_eq!(
            commit_managed_checkout(&config, &WriteLedger::new()),
            Err(left_out(&["vault/big.bin"])),
            "a commit turn reports it too"
        );
        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(left_out(&["vault/big.bin"]))
        );

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Note.md"), "note\n");
        assert!(!is_at_head(&remote, "vault/big.bin"));
        assert!(config.vault_path.join("Remote.md").exists());
        assert_eq!(std::fs::read(&big).expect("kept"), large_file());

        std::fs::write(&big, &large_file()[1..]).expect("shrink it to the limit");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the error clears");
        assert!(is_at_head(&remote, "vault/big.bin"));
    }

    #[test]
    fn a_tracked_file_that_outgrows_the_limit_keeps_its_last_committed_version() {
        let (root, config) = fixture_with_a_grown_file();
        std::fs::write(config.vault_path.join("Note.md"), "note\n").expect("note");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(left_out(&["vault/clip.bin"]))
        );

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Note.md"), "note\n");
        assert_eq!(file_at_head(&remote, "vault/clip.bin"), "small\n");
        let clip = config.vault_path.join("clip.bin");
        assert_eq!(std::fs::read(&clip).expect("kept"), large_file());

        std::fs::remove_file(&clip).expect("remove it");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the error clears");
        assert!(!is_at_head(&remote, "vault/clip.bin"));
    }

    /// A sparse file whose length libgit2 gets wrong when it hashes one.
    fn write_huge_file(path: &Path) {
        std::fs::File::create(path)
            .and_then(|file| file.set_len(4 * 1024 * 1024 * 1024 + 1))
            .expect("sparse file");
    }

    #[test]
    fn a_file_committed_empty_that_grows_past_four_gibibytes_is_left_out_like_any_other() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let clip = config.vault_path.join("clip.bin");
        std::fs::write(&clip, "").expect("empty file");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync it empty");
        write_huge_file(&clip);
        std::fs::write(config.vault_path.join("Note.md"), "note\n").expect("note");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(left_out(&["vault/clip.bin"]))
        );

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Note.md"), "note\n");
        assert_eq!(file_at_head(&remote, "vault/clip.bin"), "");
    }

    /// Reading 2 GiB or more at every sync takes from seconds to minutes. The
    /// file cannot be opened here, so a status that tries to read it fails.
    #[test]
    fn a_file_that_outgrew_the_limit_is_settled_unread_when_its_entry_records_no_size() {
        use std::os::unix::fs::PermissionsExt;
        super::super::lower_object_limit();
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let note = Path::new("vault/Home.md");
        let mut index = checkout.index().expect("index");
        let mut entry = index.get_path(note, 0).expect("entry");
        entry.file_size = 0;
        index.add(&entry).expect("add");
        let file = config.vault_path.join("Home.md");
        std::fs::File::create(&file)
            .and_then(|file| file.set_len(super::super::MAX_OBJECT_BYTES + 1))
            .expect("grow it");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o200)).expect("chmod");

        assert_eq!(
            changed_paths(&checkout).expect("status"),
            [b"vault/Home.md".to_vec()]
        );
    }

    /// The low 32 bits of this size are 0, as for a file committed empty.
    /// The blob has another size, as the pointer Git LFS commits has.
    #[test]
    fn an_untouched_file_of_four_gibibytes_never_reads_as_changed() {
        use std::os::unix::fs::MetadataExt;
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let huge = config.vault_path.join("huge.bin");
        std::fs::File::create(&huge)
            .and_then(|file| {
                file.set_len(1 << 32)?;
                // Older than the index, so its time alone settles it.
                file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
            })
            .expect("sparse file");
        let metadata = std::fs::symlink_metadata(&huge).expect("metadata");
        let mut index = checkout.index().expect("index");
        let note = index
            .get_path(Path::new("vault/Home.md"), 0)
            .expect("entry");
        let entry = git2::IndexEntry {
            path: b"vault/huge.bin".to_vec(),
            file_size: 0,
            ino: metadata.ino() as u32,
            mtime: git2::IndexTime::new(metadata.mtime() as i32, metadata.mtime_nsec() as u32),
            ctime: git2::IndexTime::new(metadata.ctime() as i32, metadata.ctime_nsec() as u32),
            ..note
        };
        index.add(&entry).expect("add");
        let tree = index.write_tree().expect("tree");
        empty_commit(
            &config.repository_path,
            &checkout.find_tree(tree).expect("tree"),
        );

        let modified = || {
            // From the index in memory, which holds the entry above.
            let changes = read_changes(&checkout).expect("status").len();
            let kept = checkout
                .index()
                .expect("index")
                .get_path(Path::new("vault/huge.bin"), 0)
                .expect("entry");
            // The flags hold the length of the name, and nothing lent.
            assert_eq!((kept.flags, kept.file_size), (14, 0));
            changes
        };

        assert_eq!(modified(), 0);
        std::fs::File::options()
            .write(true)
            .open(&huge)
            .and_then(|file| file.set_len((1 << 32) + 1))
            .expect("grow it");
        assert_eq!(modified(), 1);
    }

    #[test]
    fn an_unchanged_large_file_whose_entry_records_no_size_reads_as_unchanged() {
        let (_root, config) = fixture_holding_a_large_file(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let mut index = checkout.index().expect("index");
        let mut entry = index
            .get_path(Path::new("vault/big.bin"), 0)
            .expect("entry");
        entry.file_size = 0;
        index.add(&entry).expect("add");

        assert_eq!(
            changed_paths(&checkout).expect("status"),
            Vec::<Vec<u8>>::new()
        );
    }

    #[test]
    fn renaming_a_large_file_the_repository_already_holds_is_committed() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        std::fs::rename(
            config.vault_path.join("big.bin"),
            config.vault_path.join("moved.bin"),
        )
        .expect("rename");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the rename syncs");

        let remote = remote_repository(&root);
        assert!(is_at_head(&remote, "vault/moved.bin"));
        assert!(!is_at_head(&remote, "vault/big.bin"));
    }

    #[test]
    fn a_remote_edit_that_follows_a_rename_onto_a_left_out_file_names_it() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let text = "one line of many\n".repeat(50);
        std::fs::write(config.vault_path.join("clip.txt"), &text).expect("file");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync it");
        let renamed = config.vault_path.join("renamed.txt");
        std::fs::rename(config.vault_path.join("clip.txt"), &renamed).expect("rename");
        commit_managed_checkout(&config, &WriteLedger::new()).expect("commit the rename");
        std::fs::write(&renamed, large_file()).expect("grow it");
        std::fs::write(config.vault_path.join("aside.bin"), large_file()).expect("not in the way");
        remote_commit(
            root.path(),
            "vault/clip.txt",
            &format!("{text}remote\n"),
            "remote edit",
        );

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(too_large(&["vault/renamed.txt"]))
        );

        assert_eq!(std::fs::read(&renamed).expect("kept"), large_file());
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
    }

    #[test]
    fn a_link_to_a_large_file_is_committed_as_the_link_it_is() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let outside = root.path().join("outside.bin");
        std::fs::write(&outside, large_file()).expect("large file");
        std::os::unix::fs::symlink(&outside, config.vault_path.join("link.bin")).expect("link");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the link syncs");

        assert!(is_at_head(&remote_repository(&root), "vault/link.bin"));
    }

    #[test]
    fn a_left_out_file_the_operator_staged_blocks_no_merge() {
        super::super::lower_object_limit();
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "outside.md", "local\n", "local commit");
        std::fs::write(config.vault_path.join("big.bin"), large_file()).expect("large file");
        stage(&checkout, "vault/big.bin");
        remote_commit(root.path(), "vault/Remote.md", "remote\n", "remote note");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(left_out(&["vault/big.bin"]))
        );

        assert!(config.vault_path.join("Remote.md").exists());
        assert!(config.vault_path.join("big.bin").exists());
        assert!(is_at_head(&remote_repository(&root), "outside.md"));
    }

    /// The remote's version never replaces the copy on disk, and the error
    /// names the file, with a local commit to merge or without one.
    #[test]
    fn a_remote_change_where_a_left_out_file_stands_stops_with_the_file_kept() {
        for local_note in [false, true] {
            for (remote_path, left_out) in [
                ("vault/clip.bin", "vault/clip.bin"),
                ("vault/new.bin", "vault/new.bin"),
                ("vault/new.bin/Note.md", "vault/new.bin"),
                ("vault/folder", "vault/folder/new.bin"),
            ] {
                let (root, config) = fixture_with_a_grown_file();
                if left_out != "vault/clip.bin" {
                    std::fs::write(config.vault_path.join("clip.bin"), "small\n").expect("shrink");
                    let file = config.repository_path.join(left_out);
                    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
                    std::fs::write(file, large_file()).expect("new large file");
                }
                if local_note {
                    std::fs::write(config.vault_path.join("Note.md"), "note\n").expect("note");
                }
                remote_tree_commit(root.path(), "remote change", |remote, index| {
                    put(remote, index, remote_path, b"remote\n");
                });

                assert_eq!(
                    synchronize_managed_checkout(&config, &WriteLedger::new()),
                    Err(too_large(&[left_out])),
                    "{remote_path}, local note: {local_note}"
                );

                assert_eq!(
                    std::fs::read(config.repository_path.join(left_out)).expect("kept"),
                    large_file()
                );
                let checkout = Repository::open(&config.repository_path).expect("checkout");
                assert_eq!(checkout.state(), git2::RepositoryState::Clean);
            }
        }
    }

    #[test]
    fn a_note_conflict_beside_a_left_out_file_keeps_the_file() {
        let (root, config) = fixture_with_a_grown_file();
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");
        remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the notes conflict");

        assert_conflict_names(&error, &["vault/Home.md"]);
        assert_eq!(
            std::fs::read(config.vault_path.join("clip.bin")).expect("kept"),
            large_file()
        );
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_checkout_is_consistent(&checkout);
    }

    /// A name that is not valid UTF-8 kept the merge from being undone file by
    /// file, so it was left open here.
    #[test]
    fn a_conflict_beside_an_undecodable_name_and_a_left_out_file_is_an_ordinary_one() {
        let (root, config) = fixture_with_a_grown_file();
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");
        remote_tree_commit(root.path(), "odd name and edit", |remote, index| {
            put(remote, index, b"vault/caf\xe9.md", b"odd\n");
            put(remote, index, "vault/Home.md", b"remote\n");
        });

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the notes conflict");

        assert_conflict_names(&error, &["vault/Home.md"]);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_checkout_is_consistent(&checkout);
        assert_eq!(
            std::fs::read(config.vault_path.join("clip.bin")).expect("kept"),
            large_file()
        );
    }

    #[test]
    fn a_recovery_publish_refused_over_an_untouched_large_file_names_it() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "edit", |remote, index| {
            put(remote, index, "vault/Home.md", b"remote\n");
        });
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("local edit");
        assert_conflict_untouched(&config, &["vault/Home.md"]);
        remote_tree_commit(root.path(), "moves on", |remote, index| {
            put(remote, index, "vault/Later.md", b"later\n");
        });

        let error =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect_err("the whole branch would be sent");

        assert_eq!(
            error,
            ManagedSyncError::FileTooLarge {
                files: vec!["vault/big.bin".to_owned()]
            }
        );
    }

    /// Both versions sit in a pack, so neither could be written back out.
    #[test]
    fn a_conflict_over_a_large_file_itself_keeps_the_local_version() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "remote deletes it", remove_the_large_file);
        let mut changed = large_file();
        changed.push(1);
        std::fs::write(config.vault_path.join("big.bin"), &changed).expect("local edit");
        // As a Hatchdoor from before #890 would have committed it.
        let checkout = &config.repository_path;
        git(checkout, &["config", "user.name", "Test"]);
        git(checkout, &["config", "user.email", "test@example.test"]);
        git(checkout, &["commit", "-qam", "change the large file"]);
        git(checkout, &["repack", "-adq"]);

        assert_conflict_untouched(&config, &["vault/big.bin"]);

        assert_eq!(
            std::fs::read(config.vault_path.join("big.bin")).expect("kept"),
            changed
        );
    }

    /// A checkout holding a large file keeps syncing while nothing has to
    /// read it, its removal by the remote included.
    #[test]
    fn a_large_file_no_sync_touches_blocks_nothing_and_its_removal_syncs() {
        let (root, config) = fixture_holding_a_large_file(ManagedSyncMode::PullOnly);
        remote_tree_commit(root.path(), "small", |remote, index| {
            put(remote, index, "vault/Small.md", b"# Small\n");
        });
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("an ordinary pull");
        assert!(config.vault_path.join("Small.md").exists());

        remote_tree_commit(root.path(), "remove", remove_the_large_file);
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the removal");
        assert!(!config.vault_path.join("big.bin").exists());
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names = std::fs::read_dir(folder)
            .expect("folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("name")
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// #969: libgit2 writes both sides of such a conflict beside each other, as
    /// `C.md~HEAD` and `C.md~<commit>`, which the next turn committed as notes.
    #[test]
    fn a_conflict_over_a_renamed_note_leaves_no_extra_copies() {
        for both_rename in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let vault = &config.vault_path;
            let (a, b) = ("first note\n".repeat(20), "second note\n".repeat(20));
            std::fs::write(vault.join("A.md"), &a).expect("note");
            std::fs::write(vault.join("B.md"), &b).expect("note");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
            remote_tree_commit(root.path(), "remote", |remote, index| {
                if both_rename {
                    index.remove_path(Path::new("vault/B.md")).expect("remove");
                }
                let text = if both_rename { &b } else { "something else\n" };
                put(remote, index, "vault/C.md", text.as_bytes());
            });
            std::fs::rename(vault.join("A.md"), vault.join("C.md")).expect("rename");

            let mut committed = None;
            for _ in 0..3 {
                let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                    .expect_err("both sides took the name");

                let ManagedSyncError::Conflict { files } = error else {
                    panic!("expected a conflict, got {error:?}");
                };
                let named: &[&str] = if both_rename {
                    &["vault/A.md", "vault/B.md", "vault/C.md"]
                } else {
                    &["vault/A.md", "vault/C.md"]
                };
                assert_eq!(files, named);
                assert_eq!(names_in(vault), ["B.md", "C.md", "Home.md"]);
                assert_eq!(
                    std::fs::read_to_string(vault.join("C.md")).expect("ours"),
                    a
                );
                let checkout = Repository::open(&config.repository_path).expect("checkout");
                assert_checkout_is_consistent(&checkout);
                let head = local_head(&config);
                assert_eq!(*committed.get_or_insert(head), head, "one commit is enough");
            }
        }
    }

    /// A repository of its own at `folder`, with a note in it, and a commit when
    /// `committed`.
    fn repository_with_a_note(folder: &Path, committed: bool) {
        let repository = Repository::init(folder).expect("init");
        if committed {
            commit(&repository, "Inner.md", "inner\n", "inner commit");
        } else {
            std::fs::write(folder.join("Inner.md"), "inner\n").expect("inner note");
        }
    }

    fn left_out_repository(folders: &[&str]) -> Result<ManagedSyncOutcome, ManagedSyncError> {
        Err(ManagedSyncError::LeftOutRepository {
            folders: folders.iter().map(|&folder| folder.to_owned()).collect(),
        })
    }

    /// #969: Git names such a folder `sub/`, which libgit2 cannot stage.
    #[test]
    fn a_repository_inside_the_vault_is_left_out_while_the_rest_syncs() {
        for committed in [true, false] {
            for replaces_a_file in [true, false] {
                let (root, config) = fixture(ManagedSyncMode::TwoWay);
                let sub = config.vault_path.join("sub");
                if replaces_a_file {
                    std::fs::write(&sub, "a file\n").expect("file");
                    synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first");
                    std::fs::remove_file(&sub).expect("remove file");
                }
                repository_with_a_note(&sub, committed);

                for (turn, text) in [
                    (commit_managed_checkout as fn(&_, &_) -> _, "one\n"),
                    (synchronize_managed_checkout, "two\n"),
                ] {
                    std::fs::write(config.vault_path.join("Home.md"), text).expect("edit");
                    assert_eq!(
                        turn(&config, &WriteLedger::new()),
                        left_out_repository(&["vault/sub"])
                    );
                    let checkout = Repository::open(&config.repository_path).expect("checkout");
                    assert_eq!(file_at_head(&checkout, "vault/Home.md"), text);
                    assert!(!is_at_head(&checkout, "vault/sub"));
                }

                let remote = remote_repository(&root);
                assert_eq!(file_at_head(&remote, "vault/Home.md"), "two\n");
                assert_eq!(names_in(&sub), [".git", "Inner.md"]);
                std::fs::remove_dir_all(sub.join(".git")).expect("an ordinary folder now");
                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("clears");
                assert!(is_at_head(&remote_repository(&root), "vault/sub/Inner.md"));
            }
        }
    }

    /// #969: a remote note in that folder is not written into its repository.
    #[test]
    fn a_remote_note_never_lands_in_a_repository_inside_the_vault() {
        for ignored in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let sub = config.vault_path.join("sub");
            repository_with_a_note(&sub, true);
            if ignored {
                std::fs::write(config.repository_path.join(".git/info/exclude"), "sub/\n")
                    .expect("ignore it");
            }
            remote_commit(
                root.path(),
                "vault/sub/Remote.md",
                "remote\n",
                "remote note",
            );

            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                Err(ManagedSyncError::DirtyWorkingCopy {
                    files: vec!["vault/sub".to_owned()]
                })
            );
            assert_eq!(names_in(&sub), [".git", "Inner.md"]);
        }
    }

    /// A Vault whose folder `sub` is a submodule that `HEAD` tracks.
    fn fixture_with_a_submodule() -> (TempDir, ManagedSyncConfig) {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        repository_with_a_note(&config.vault_path.join("sub"), true);
        git(&config.repository_path, &["config", "user.name", "Test"]);
        git(
            &config.repository_path,
            &["config", "user.email", "test@example.test"],
        );
        git(&config.repository_path, &["add", "vault/sub"]);
        git(&config.repository_path, &["commit", "-qm", "submodule"]);
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push it");
        (root, config)
    }

    fn submodule_at_head(repository: &Repository) -> Option<git2::Oid> {
        let head = head_tree(repository).expect("tree");
        tracked_file(&head, Path::new("vault/sub"))
            .filter(|(_, mode)| *mode == 0o160_000)
            .map(|(id, _)| id)
    }

    #[test]
    fn a_tracked_submodule_still_commits_its_new_position() {
        let (root, config) = fixture_with_a_submodule();
        let inner = Repository::open(config.vault_path.join("sub")).expect("submodule");
        commit(&inner, "More.md", "more\n", "another inner commit");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");

        assert_eq!(
            submodule_at_head(&remote_repository(&root)),
            inner.head().expect("inner head").target()
        );
    }

    /// #969: libgit2 reads the folder as a submodule that was not downloaded and
    /// says nothing about its notes. One that really was not is an empty folder.
    #[test]
    fn notes_where_a_submodule_was_are_named() {
        let (root, config) = fixture_with_a_submodule();
        let sub = config.vault_path.join("sub");
        std::fs::remove_dir_all(&sub).expect("remove submodule");
        std::fs::create_dir(&sub).expect("not downloaded");
        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Ok(ManagedSyncOutcome::UpToDate)
        );
        std::fs::write(sub.join("Mine.md"), "mine\n").expect("note");

        for text in [None, Some("edit\n")] {
            if let Some(text) = text {
                std::fs::write(config.vault_path.join("Home.md"), text).expect("edit");
            }
            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                left_out_repository(&["vault/sub"])
            );
        }

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
        assert!(submodule_at_head(&remote).is_some());
    }

    /// #969: a submodule started over has no commit an entry could point to.
    #[test]
    fn a_submodule_without_a_commit_is_named_while_the_rest_syncs() {
        let (root, config) = fixture_with_a_submodule();
        let sub = config.vault_path.join("sub");
        std::fs::remove_dir_all(&sub).expect("remove submodule");
        repository_with_a_note(&sub, false);
        std::fs::write(config.vault_path.join("Home.md"), "edit\n").expect("edit");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            left_out_repository(&["vault/sub"])
        );

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
        assert!(submodule_at_head(&remote).is_some());
    }

    use crate::git::changes::tests::{Closed, is_root};

    fn unreadable(files: &[&str]) -> Result<ManagedSyncOutcome, ManagedSyncError> {
        Err(ManagedSyncError::LeftOutUnreadable {
            files: files.iter().map(|&file| file.to_owned()).collect(),
        })
    }

    fn fixture_with_a_private_folder() -> (TempDir, ManagedSyncConfig) {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::create_dir(config.vault_path.join("private")).expect("folder");
        for note in ["private/a.md", "private/b.md", "Gone.md"] {
            std::fs::write(config.vault_path.join(note), "note\n").expect("note");
        }
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
        (root, config)
    }

    /// #969: a folder that cannot be opened says nothing about its notes. Each
    /// way of closing it looks different to libgit2.
    #[test]
    fn notes_in_a_closed_folder_are_never_pushed_as_deleted() {
        if is_root() {
            return;
        }
        for mode in [0o000, 0o111, 0o444] {
            let (root, config) = fixture_with_a_private_folder();
            let closed = Closed::new(&config.vault_path.join("private"), mode);
            std::fs::write(config.vault_path.join("Home.md"), "edit\n").expect("edit");
            std::fs::remove_file(config.vault_path.join("Gone.md")).expect("delete");
            remote_commit(root.path(), "vault/Other.md", "other\n", "another note");

            for turn in [commit_managed_checkout, synchronize_managed_checkout] {
                assert_eq!(
                    turn(&config, &WriteLedger::new()),
                    unreadable(&["vault/private"]),
                    "{mode:o}"
                );
            }

            let remote = remote_repository(&root);
            assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
            assert!(is_at_head(&remote, "vault/private/a.md"));
            assert!(!is_at_head(&remote, "vault/Gone.md"));
            assert!(config.vault_path.join("Other.md").exists());
            drop(closed);
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("clears");
        }
    }

    /// #969: whether a file there was edited or deleted cannot be told, so a
    /// remote change to one waits, as does a new one.
    #[test]
    fn a_remote_change_in_a_closed_folder_stops_before_anything_is_written() {
        if is_root() {
            return;
        }
        for diverged in [true, false] {
            for (path, removed) in [
                ("vault/private/a.md", false),
                ("vault/private/a.md", true),
                ("vault/private/new.md", false),
            ] {
                let (root, config) = fixture_with_a_private_folder();
                change_on_the_remote(&root, path, removed);
                remote_commit(root.path(), "vault/Other.md", "other\n", "another note");
                let _closed = Closed::new(&config.vault_path.join("private"), 0o000);
                if diverged {
                    std::fs::write(config.vault_path.join("Home.md"), "edit\n").expect("edit");
                }

                assert_eq!(
                    synchronize_managed_checkout(&config, &WriteLedger::new()),
                    Err(ManagedSyncError::DirtyWorkingCopy {
                        files: vec!["vault/private".to_owned()]
                    }),
                    "{path}, removed: {removed}"
                );
                assert!(!config.vault_path.join("Other.md").exists());
            }
        }
    }

    /// #969: libgit2 takes a `.gitignore` it cannot read for none at all.
    #[test]
    fn a_closed_ignore_file_never_lets_private_notes_out() {
        if is_root() {
            return;
        }
        for committed in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            std::fs::create_dir(config.vault_path.join("sub")).expect("folder");
            let ignore = config.vault_path.join("sub/.gitignore");
            std::fs::write(&ignore, "secret.md\n").expect("rules");
            if committed {
                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
            }
            let closed = Closed::new(&ignore, 0o000);
            for note in ["sub/secret.md", "sub/New.md", "Other.md"] {
                std::fs::write(config.vault_path.join(note), "note\n").expect("note");
            }

            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                unreadable(&["vault/sub/.gitignore"])
            );
            let remote = remote_repository(&root);
            assert!(is_at_head(&remote, "vault/Other.md"));
            assert!(!is_at_head(&remote, "vault/sub/secret.md"));

            drop(closed);
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("clears");
            assert!(is_at_head(&remote, "vault/sub/New.md"));
            assert!(!is_at_head(&remote, "vault/sub/secret.md"));
        }
    }

    /// #969: half of a rename would reach the remote as a deletion.
    #[test]
    fn a_note_renamed_beside_a_closed_file_keeps_its_old_name_on_the_remote() {
        if is_root() {
            return;
        }
        for ignore_file in [true, false] {
            let (root, config) = fixture_with_a_private_folder();
            let vault = &config.vault_path;
            std::fs::rename(vault.join("Gone.md"), vault.join("New.md")).expect("rename");
            let closed = if ignore_file {
                std::fs::write(vault.join(".gitignore"), "x\n").expect("rules");
                ".gitignore"
            } else {
                "New.md"
            };
            let permissions = Closed::new(&vault.join(closed), 0o000);

            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                unreadable(&[&format!("vault/{closed}")])
            );
            let remote = remote_repository(&root);
            assert!(is_at_head(&remote, "vault/Gone.md"));

            drop(permissions);
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("clears");
            assert!(!is_at_head(&remote, "vault/Gone.md"));
            assert!(is_at_head(&remote, "vault/New.md"));
        }
    }

    /// #969: a backslash is an ordinary character in a name here.
    #[test]
    fn a_remote_name_with_a_backslash_arrives_beside_a_closed_folder() {
        for close in [false, true] {
            let (root, config) = fixture_with_a_private_folder();
            let _closed = close.then(|| Closed::new(&config.vault_path.join("private"), 0o000));
            remote_tree_commit(root.path(), "backslash", |remote, index| {
                put(remote, index, "vault/a\\b.md", b"note\n");
            });
            for _ in 0..2 {
                let _ = synchronize_managed_checkout(&config, &WriteLedger::new());
                assert!(config.vault_path.join("a\\b.md").exists());
                assert!(is_at_head(&remote_repository(&root), "vault/a\\b.md"));
            }
        }
    }

    /// #969: notes a stopped merge may have cut short are not for committing.
    #[test]
    fn a_merge_that_stops_while_writing_is_left_for_a_person() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        remote_tree_commit(root.path(), "two notes", |remote, index| {
            put(remote, index, "vault/A.md", b"first\n");
            put(remote, index, "vault/Z.md", b"lost\n");
        });
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        commit_managed_checkout(&config, &WriteLedger::new()).expect("commit");
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        fetch(&checkout, &config).expect("fetch");
        let relation = graph(&checkout, &config).expect("graph");
        let lost = git2::Oid::hash_object(git2::ObjectType::Blob, b"lost\n")
            .expect("id")
            .to_string();
        for pack in std::fs::read_dir(checkout.path().join("objects/pack")).expect("packs") {
            let pack = pack.expect("pack").path();
            if pack
                .extension()
                .is_some_and(|extension| extension == "pack")
            {
                let moved = root.path().join("fetched.pack");
                std::fs::rename(&pack, &moved).expect("move");
                std::fs::remove_file(pack.with_extension("idx")).expect("remove");
                let done = std::process::Command::new("git")
                    .args(["unpack-objects", "-q"])
                    .stdin(std::fs::File::open(&moved).expect("open"))
                    .current_dir(&config.repository_path)
                    .status()
                    .expect("git unpack-objects");
                assert!(done.success());
            }
        }
        let object = checkout
            .path()
            .join("objects")
            .join(&lost[..2])
            .join(&lost[2..]);
        std::fs::remove_file(object).expect("lose the object");
        let checkout = Repository::open(&config.repository_path).expect("reopen");

        integrate(&checkout, &config, &relation).expect_err("one note cannot be written");

        assert!(config.vault_path.join("A.md").exists(), "it began to write");
        for turn in [commit_managed_checkout, synchronize_managed_checkout] {
            assert!(matches!(
                turn(&config, &WriteLedger::new()),
                Err(ManagedSyncError::OperationInProgress { .. })
            ));
        }
    }

    /// #969: a commit that has not left yet is no change of the remote's.
    #[test]
    fn a_conflict_beside_a_closed_folder_is_still_reported_as_one() {
        if is_root() {
            return;
        }
        let (root, config) = fixture_with_a_private_folder();
        std::fs::write(config.vault_path.join("private/a.md"), "edit\n").expect("edit");
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        commit_managed_checkout(&config, &WriteLedger::new()).expect("commit");
        remote_commit(root.path(), "vault/Home.md", "theirs\n", "conflict");
        let _closed = Closed::new(&config.vault_path.join("private"), 0o000);

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the notes conflict");

        assert_conflict_names(&error, &["vault/Home.md"]);
    }

    /// #969: one closed file failed the whole status, or the staging when new.
    #[test]
    fn a_closed_file_is_named_while_the_rest_syncs() {
        if is_root() {
            return;
        }
        let (root, config) = fixture_with_a_private_folder();
        std::fs::write(config.vault_path.join("New.md"), "new\n").expect("new note");
        let _closed = [
            Closed::new(&config.vault_path.join("Gone.md"), 0o000),
            Closed::new(&config.vault_path.join("New.md"), 0o000),
        ];
        std::fs::write(config.vault_path.join("Home.md"), "edit\n").expect("edit");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            unreadable(&["vault/Gone.md", "vault/New.md"])
        );

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
        assert!(is_at_head(&remote, "vault/Gone.md"));
        change_on_the_remote(&root, "vault/Gone.md", false);
        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(ManagedSyncError::DirtyWorkingCopy {
                files: vec!["vault/Gone.md".to_owned()]
            })
        );
    }

    /// The object id of what [`write_huge_file`] writes.
    const HUGE_FILE: &str = "3eb7feb1413c757f0d8181deb28d1dab03d64846";

    /// A checkout holding `vault/huge.bin`, 4 GiB and one byte, in step with its
    /// remote. Hashing and sending the file for real takes a minute, so its object
    /// ends after the header, which is all a sync reads of it.
    fn fixture_holding_a_huge_file(mode: ManagedSyncMode) -> (TempDir, ManagedSyncConfig) {
        use std::os::unix::fs::MetadataExt;
        let (root, config) = fixture(mode);
        let huge = config.vault_path.join("huge.bin");
        write_huge_file(&huge);
        let metadata = std::fs::metadata(&huge).expect("metadata");
        let header = format!("blob {}\0", metadata.len());
        // A zlib stream of one block that is not compressed.
        let length = u8::try_from(header.len()).expect("short header");
        let mut object = vec![0x78, 0x01, 0x01, length, 0, !length, !0];
        object.extend(header.as_bytes());
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let objects = checkout.path().join("objects");
        let folder = objects.join(&HUGE_FILE[..2]);
        std::fs::create_dir(&folder).expect("object folder");
        std::fs::write(folder.join(&HUGE_FILE[2..]), &object).expect("object");
        // Lends the remote the object, so that a push has no need to read it.
        std::fs::write(
            root.path().join("remote.git/objects/info/alternates"),
            format!("{}\n", objects.display()),
        )
        .expect("alternates");
        let mut index = checkout.index().expect("index");
        index
            .add(&git2::IndexEntry {
                ctime: git2::IndexTime::new(metadata.ctime() as i32, metadata.ctime_nsec() as u32),
                mtime: git2::IndexTime::new(metadata.mtime() as i32, metadata.mtime_nsec() as u32),
                ino: metadata.ino() as u32,
                uid: metadata.uid(),
                gid: metadata.gid(),
                file_size: metadata.len() as u32,
                ..index_entry(
                    Path::new("vault/huge.bin"),
                    git2::Oid::from_str(HUGE_FILE).expect("id"),
                    0o100_644,
                )
            })
            .and_then(|()| index.write())
            .expect("write index");
        let tree = index.write_tree().expect("tree");
        empty_commit(
            &config.repository_path,
            &checkout.find_tree(tree).expect("tree"),
        );
        git(&config.repository_path, &["push", "-q"]);
        (root, config)
    }

    fn touch(file: &Path) {
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(file)
            .and_then(|file| file.set_modified(time))
            .expect("touch");
    }

    /// The entry was brought up, so the file is not read again at every sync.
    fn assert_huge_file_is_settled(config: &ManagedSyncConfig) {
        use std::os::unix::fs::MetadataExt;
        let entry = Repository::open(&config.repository_path)
            .and_then(|checkout| checkout.index())
            .expect("index")
            .get_path(Path::new("vault/huge.bin"), 0)
            .expect("entry");
        let metadata = std::fs::metadata(config.vault_path.join("huge.bin")).expect("metadata");
        assert_eq!(i64::from(entry.mtime.seconds()), metadata.mtime());
    }

    /// #969: libgit2 hashes the low 32 bits of the size of a touched file.
    #[test]
    fn a_touched_file_of_four_gibibytes_stops_no_two_way_sync() {
        let (root, config) = fixture_holding_a_huge_file(ManagedSyncMode::TwoWay);
        let huge = config.vault_path.join("huge.bin");
        touch(&huge);
        std::fs::write(config.vault_path.join("Home.md"), "edit\n").expect("edit");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way");
        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
        assert_huge_file_is_settled(&config);

        // Its removal is merged. Only the push fails: a commit that has not left
        // yet holds a file no Hatchdoor can send (#890).
        std::fs::write(config.vault_path.join("Home.md"), "again\n").expect("edit");
        remote_tree_commit(root.path(), "remove it", |_, index| {
            index
                .remove_path(Path::new("vault/huge.bin"))
                .expect("remove");
        });
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("no push");
        assert!(!huge.exists());
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert!(!is_at_head(&checkout, "vault/huge.bin"));
        assert_eq!(file_at_head(&checkout, "vault/Home.md"), "again\n");
        assert_checkout_is_consistent(&checkout);
    }

    #[test]
    fn a_touched_file_of_four_gibibytes_stops_no_pull() {
        let (root, config) = fixture_holding_a_huge_file(ManagedSyncMode::PullOnly);
        touch(&config.vault_path.join("huge.bin"));
        remote_tree_commit(root.path(), "another note", |remote, index| {
            put(remote, index, "vault/Other.md", b"other\n");
        });
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull-only");
        assert!(config.vault_path.join("Other.md").exists());
        assert_huge_file_is_settled(&config);

        // The remote can now replace it, since libgit2 need not read it either.
        remote_tree_commit(root.path(), "replace it", |remote, index| {
            put(remote, index, "vault/huge.bin", b"small\n");
        });
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("replaced");
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("huge.bin")).expect("read"),
            "small\n"
        );
    }

    /// #969: neither may be passed over as only touched, since a pull could then
    /// write over it.
    #[test]
    fn a_changed_file_of_four_gibibytes_still_reads_as_changed() {
        use std::os::unix::fs::{FileExt, PermissionsExt};
        let (_root, config) = fixture_holding_a_huge_file(ManagedSyncMode::PullOnly);
        let huge = config.vault_path.join("huge.bin");
        let dirty = || {
            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                Err(ManagedSyncError::DirtyWorkingCopy {
                    files: vec!["vault/huge.bin".to_owned()]
                })
            );
        };
        std::fs::set_permissions(&huge, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        dirty();
        std::fs::set_permissions(&huge, std::fs::Permissions::from_mode(0o644)).expect("chmod");

        // Only the change time tells of such an edit, and a machine's own Git
        // settings can say not to look at it.
        git(
            &config.repository_path,
            &["config", "core.trustctime", "true"],
        );
        let before = std::fs::metadata(&huge)
            .and_then(|metadata| metadata.modified())
            .expect("time");
        let file = std::fs::File::options()
            .write(true)
            .open(&huge)
            .expect("open");
        file.write_all_at(b"x", 1 << 32).expect("same size");
        file.set_modified(before).expect("restore the date");
        dirty();
    }

    fn remote_commit(root: &Path, path: &str, contents: &str, message: &str) {
        let actor = root.join(format!("actor-{}", message.replace(' ', "-")));
        let repository = Repository::clone(
            root.join("remote.git").to_str().expect("remote path"),
            &actor,
        )
        .expect("actor checkout");
        commit(&repository, path, contents, message);
        let mut origin = repository.find_remote("origin").expect("origin");
        origin
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("actor push");
    }

    fn file_at_head(repository: &Repository, path: &str) -> String {
        let head = repository
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        let entry = head
            .tree()
            .expect("tree")
            .get_path(Path::new(path))
            .expect("entry");
        let blob = repository.find_blob(entry.id()).expect("blob");
        String::from_utf8(blob.content().to_vec()).expect("UTF-8 file")
    }

    /// Point the fixture's checkout at `url` and give it a fake token.
    fn served_by(config: &mut ManagedSyncConfig, url: String) {
        Repository::open(&config.repository_path)
            .expect("checkout")
            .remote_set_url("origin", &url)
            .expect("point origin at the test server");
        config.repository_url = url;
        config.credentials = Some(ManagedHttpsCredentials {
            username: "hatchdoor".into(),
            token: "fake-token".into(),
        });
    }

    #[test]
    fn a_rejected_token_fails_a_fetch_as_authentication_after_one_offer() {
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            let (_root, mut config) = fixture(mode);
            let server =
                crate::git::test_http::Server::start(|_| crate::git::test_http::unauthorized());
            served_by(&mut config, format!("{}/remote.git", server.base));

            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("a server refusing every request");

            assert_eq!(error, ManagedSyncError::Authentication);
            let with_token = server
                .requests()
                .iter()
                .filter(|request| request.authorization.is_some())
                .count();
            assert_eq!(with_token, 1, "{:?}", server.requests());
        }
    }

    #[test]
    fn an_accepted_token_fetches_and_pushes_over_http() {
        let (root, mut config) = fixture(ManagedSyncMode::TwoWay);
        let server = crate::git::test_http::Server::start(crate::git::test_http::git_backend(
            root.path().to_path_buf(),
            crate::git::test_http::basic("hatchdoor", "fake-token"),
        ));
        served_by(&mut config, format!("{}/remote.git", server.base));
        remote_commit(root.path(), "vault/Remote.md", "remote\n", "remote note");
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local note");

        let outcome = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect("sync with an accepted token");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: true,
            }
        );
        let remote = Repository::open(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Local.md"), "local\n");
    }

    #[test]
    fn an_undecodable_file_name_is_left_out_and_named_while_the_rest_commits() {
        use std::os::unix::ffi::OsStrExt;
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let odd = config
            .vault_path
            .join(std::ffi::OsStr::from_bytes(b"caf\xe9-latin1.md"));
        if std::fs::write(&odd, "odd\n").is_err() {
            // A filesystem that refuses non-UTF-8 names cannot hold the case.
            return;
        }
        std::fs::write(config.vault_path.join("After.md"), "after\n").expect("new note");

        let error = commit_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the left-out file is reported");

        assert_eq!(
            error,
            ManagedSyncError::UnsupportedFileNames {
                files: vec!["vault/caf\\xe9-latin1.md".to_string()],
            }
        );
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/After.md"), "after\n");
        assert!(odd.exists(), "the left-out file stays on disk");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("a sync still names it");
        assert!(matches!(
            error,
            ManagedSyncError::UnsupportedFileNames { .. }
        ));
        let remote = Repository::open(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/After.md"), "after\n");
    }

    fn run_against_stalled_remote(
        mode: ManagedSyncMode,
    ) -> Result<ManagedSyncOutcome, ManagedSyncError> {
        let (root, mut config) = fixture(mode);
        let stalled = crate::git::stalled_https_remote();
        Repository::open(&config.repository_path)
            .expect("checkout")
            .remote_set_url("origin", &stalled)
            .expect("point origin at the stalled remote");
        config.repository_url = stalled;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _root = root;
            let _ = sender.send(synchronize_managed_checkout(&config, &WriteLedger::new()));
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("sync against a stalled remote never returned")
    }

    #[test]
    fn a_stalled_remote_fails_a_pull_only_turn_as_a_retryable_remote_error() {
        assert_eq!(
            run_against_stalled_remote(ManagedSyncMode::PullOnly),
            Err(ManagedSyncError::Remote)
        );
    }

    #[test]
    fn a_stalled_remote_fails_a_two_way_turn_as_a_retryable_remote_error() {
        assert_eq!(
            run_against_stalled_remote(ManagedSyncMode::TwoWay),
            Err(ManagedSyncError::Remote)
        );
    }

    #[test]
    fn pull_only_preserves_dirty_local_work_without_fetching_or_overwriting() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        std::fs::write(config.vault_path.join("Home.md"), "local edit\n").expect("local edit");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("dirty pull-only work");

        assert!(matches!(error, ManagedSyncError::DirtyWorkingCopy { .. }));
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Home.md")).expect("local edit remains"),
            "local edit\n"
        );
    }

    #[test]
    fn pull_only_fast_forwards_a_clean_checkout_without_creating_a_local_commit() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        remote_commit(root.path(), "vault/Remote.md", "remote\n", "remote change");
        let before = Repository::open(&config.repository_path)
            .expect("checkout")
            .head()
            .expect("head")
            .target();

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull-only sync");

        assert_eq!(outcome, ManagedSyncOutcome::PullOnlyFastForwarded);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_ne!(checkout.head().expect("head").target(), before);
        assert_eq!(file_at_head(&checkout, "vault/Remote.md"), "remote\n");
    }

    #[test]
    fn pull_only_preserves_local_only_history_without_merging_or_pushing() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Local.md", "local\n", "local-only commit");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("local history is unsupported");

        assert!(matches!(error, ManagedSyncError::LocalCommits { ahead: 1 }));
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert!(
            remote
                .head()
                .expect("remote head")
                .peel_to_commit()
                .expect("remote commit")
                .tree()
                .expect("remote tree")
                .get_path(Path::new("vault/Local.md"))
                .is_err(),
            "pull-only must not publish local history"
        );
    }

    #[test]
    fn two_way_commits_dirty_vault_work_before_pushing_it() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("Home.md"), "two-way local\n").expect("local edit");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: false,
            }
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "two-way local\n");
    }

    #[test]
    fn a_two_way_commit_is_named_by_the_writes_it_records() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        // Longer than the committed content on purpose: git2's status check
        // trusts the index stat cache, and a same-size rewrite in the same
        // second reads as unchanged.
        std::fs::write(config.vault_path.join("Home.md"), "# Home\n\ntightened\n")
            .expect("local edit");
        let ledger = WriteLedger::new();
        ledger.record(WriteRecord {
            op: "update".to_string(),
            target: "Home".to_string(),
            affected_paths: vec![config.vault_path.join("Home.md")],
            summary: Some("tighten the intro".to_string()),
            origin: super::super::message::WriteOrigin::web(),
            actor: super::super::message::WriteActor::person("anna"),
        });

        synchronize_managed_checkout(&config, &ledger).expect("two-way sync");

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let head = checkout
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        let message = head.message().expect("commit message");
        assert_eq!(
            message,
            "hatchdoor: update \"Home\" (1 file)\n\n\
             - update \"Home\": anna: tighten the intro\n\n\
             Hatchdoor-Origin: web"
        );
        assert!(
            ledger.take().is_empty(),
            "the committed batch is not carried into the next commit"
        );
    }

    #[test]
    fn a_two_way_turn_with_no_drift_leaves_the_batch_for_the_turn_that_commits() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let ledger = WriteLedger::new();
        ledger.record(WriteRecord {
            op: "update".to_string(),
            target: "Home".to_string(),
            affected_paths: vec![config.vault_path.join("Home.md")],
            summary: Some("not committed yet".to_string()),
            origin: super::super::message::WriteOrigin::web(),
            actor: super::super::message::WriteActor::person("anna"),
        });

        synchronize_managed_checkout(&config, &ledger).expect("two-way sync");

        let batch = ledger.take();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].summary.as_deref(), Some("not committed yet"));
    }

    #[test]
    fn a_two_way_commit_with_a_path_no_write_recorded_also_has_an_unknown_origin() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("Home.md"), "# Home\n\ntightened\n")
            .expect("recorded edit");
        std::fs::write(config.vault_path.join("By hand.md"), "# by hand\n")
            .expect("edit made outside Hatchdoor");
        let ledger = WriteLedger::new();
        ledger.record(WriteRecord {
            op: "update".to_string(),
            target: "Home".to_string(),
            affected_paths: vec![config.vault_path.join("Home.md")],
            summary: None,
            origin: super::super::message::WriteOrigin::mcp(Some("claude-code")),
            actor: super::super::message::WriteActor::agent("anna", "Claude Code"),
        });

        synchronize_managed_checkout(&config, &ledger).expect("two-way sync");

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let head = checkout
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        assert_eq!(
            head.message().expect("commit message"),
            "hatchdoor: update \"Home\" (1 file)\n\n\
             - update \"Home\": anna, key \"Claude Code\"\n\n\
             Hatchdoor-Origin: mcp/claude-code\nHatchdoor-Origin: unknown"
        );
    }

    #[test]
    fn a_commit_recording_no_agent_writes_keeps_the_generic_message() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(
            config.vault_path.join("Home.md"),
            "# Home\n\nedited by hand\n",
        )
        .expect("local edit");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let head = checkout
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        assert_eq!(
            head.message().expect("commit message"),
            "hatchdoor: vault update\n\nHatchdoor-Origin: unknown"
        );
    }

    #[test]
    fn two_way_merges_diverged_histories_and_pushes_the_merge() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        remote_commit(root.path(), "vault/Remote.md", "remote\n", "remote change");
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local edit");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("diverged sync");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: true,
            }
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        let head = remote
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        assert_eq!(head.parent_count(), 2);
        assert_eq!(
            head.message().expect("merge message"),
            "Merge remote origin/master"
        );
        assert_eq!(file_at_head(&remote, "vault/Local.md"), "local\n");
        assert_eq!(file_at_head(&remote, "vault/Remote.md"), "remote\n");
    }

    #[test]
    fn two_way_replays_fetch_integrate_push_once_after_a_push_race() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local edit");
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let mut injected_race = false;

        let outcome = synchronize_two_way_with_push(
            &checkout,
            &config,
            &WriteLedger::new(),
            |repository, config| {
                if !injected_race {
                    injected_race = true;
                    remote_commit(root.path(), "vault/Race.md", "race\n", "push race");
                }
                push(repository, config)
            },
        )
        .expect("bounded replay resolves one push race");

        assert!(injected_race);
        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: true,
            }
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Local.md"), "local\n");
        assert_eq!(file_at_head(&remote, "vault/Race.md"), "race\n");
    }

    #[test]
    fn a_conflict_keeps_the_local_commit_and_leaves_the_remote_unchanged() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        remote_commit(
            root.path(),
            "vault/Home.md",
            "remote change\n",
            "remote conflict",
        );
        std::fs::write(config.vault_path.join("Home.md"), "local change\n").expect("local edit");

        let error =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("merge conflict");

        assert!(matches!(error, ManagedSyncError::Conflict { .. }));
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Home.md"), "local change\n");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "remote change\n");
    }

    /// Mark `pattern` ignored in the checkout's own `.git/info/exclude`, the
    /// way an operator's local ignore rules would, and write `notes` (paths
    /// relative to the checkout) as Hatchdoor would write them there.
    fn ignored_notes(config: &ManagedSyncConfig, pattern: &str, notes: &[&str]) {
        std::fs::write(
            config.repository_path.join(".git/info/exclude"),
            format!("{pattern}\n"),
        )
        .expect("exclude rule");
        for note in notes {
            let path = config.repository_path.join(note);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("note folder");
            std::fs::write(&path, format!("hatchdoor {note}\n")).expect("ignored note");
        }
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert!(
            checkout.is_path_ignored(notes[0]).expect("ignore lookup"),
            "fixture note must be ignored"
        );
    }

    fn assert_notes_unchanged(config: &ManagedSyncConfig, notes: &[&str]) {
        for note in notes {
            assert_eq!(
                std::fs::read_to_string(config.repository_path.join(note))
                    .expect("ignored note remains"),
                format!("hatchdoor {note}\n")
            );
        }
    }

    fn assert_conflict_names(error: &ManagedSyncError, expected: &[&str]) {
        let ManagedSyncError::Conflict { files } = error else {
            panic!("expected a conflict, got {error:?}");
        };
        assert_eq!(
            files,
            &expected
                .iter()
                .map(|path| (*path).to_string())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_fast_forward_onto_an_ignored_note_is_a_conflict_that_keeps_the_note() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let note = "vault/private/Diary.md";
        ignored_notes(&config, "vault/private/", &[note]);
        let before = local_head(&config);
        remote_commit(root.path(), note, "laptop version\n", "force add diary");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored note in the way");

        assert_conflict_names(&error, &[note]);
        assert_notes_unchanged(&config, &[note]);
        assert_eq!(local_head(&config), before);
    }

    #[test]
    fn a_pull_only_fast_forward_onto_an_ignored_note_is_a_conflict_that_keeps_the_note() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let note = "vault/private/Diary.md";
        ignored_notes(&config, "vault/private/", &[note]);
        let before = local_head(&config);
        remote_commit(root.path(), note, "laptop version\n", "force add diary");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored note in the way");

        assert_conflict_names(&error, &[note]);
        assert_notes_unchanged(&config, &[note]);
        assert_eq!(local_head(&config), before);
    }

    #[test]
    fn a_remote_file_replacing_an_ignored_folder_is_a_conflict_that_keeps_its_notes() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let notes = ["vault/drafts/A.md", "vault/drafts/B.md"];
        ignored_notes(&config, "vault/drafts/", &notes);
        let before = local_head(&config);
        remote_commit(
            root.path(),
            "vault/drafts",
            "a plain file\n",
            "add drafts file",
        );

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored folder in the way");

        assert_conflict_names(&error, &notes);
        assert_notes_unchanged(&config, &notes);
        assert_eq!(local_head(&config), before);
    }

    #[test]
    fn a_remote_folder_replacing_an_ignored_file_is_a_conflict_that_keeps_it() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let note = "vault/scratch";
        ignored_notes(&config, "vault/scratch", &[note]);
        let before = local_head(&config);
        remote_commit(
            root.path(),
            "vault/scratch/Inside.md",
            "remote\n",
            "add scratch folder",
        );

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored file in the way");

        assert_conflict_names(&error, &[note]);
        assert_notes_unchanged(&config, &[note]);
        assert_eq!(local_head(&config), before);
    }

    #[test]
    fn the_checkout_itself_refuses_to_overwrite_an_ignored_note() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let note = "vault/private/Diary.md";
        ignored_notes(&config, "vault/private/", &[note]);
        remote_commit(root.path(), note, "laptop version\n", "force add diary");
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        fetch(&checkout, &config).expect("fetch");
        let remote = checkout
            .find_commit(graph(&checkout, &config).expect("graph").remote_oid)
            .expect("remote commit");

        checkout
            .checkout_tree(
                remote.as_object(),
                Some(&mut safe_checkout_keeping_ignored()),
            )
            .expect_err("the backstop refuses on its own");

        assert_notes_unchanged(&config, &[note]);
    }

    #[test]
    fn a_new_submodule_where_an_ignored_folder_stands_is_a_conflict() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let notes = ["vault/drafts/A.md"];
        ignored_notes(&config, "vault/drafts/", &notes);
        let target = local_head(&config);
        remote_gitlink(
            root.path(),
            "vault/drafts",
            target,
            "add submodule over drafts",
        );

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored folder in the way");

        assert_conflict_names(&error, &notes);
        assert_notes_unchanged(&config, &notes);
    }

    /// Commit the staged index of `repository` and push it to the remote.
    fn commit_staged_and_push(repository: &Repository, message: &str) {
        let tree = repository
            .find_tree(
                repository
                    .index()
                    .expect("index")
                    .write_tree()
                    .expect("tree id"),
            )
            .expect("tree");
        let parent = repository
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        let signature = Signature::now("Test", "test@example.test").expect("signature");
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                message,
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

    #[test]
    fn a_tracked_symlink_replaced_by_a_folder_is_not_a_conflict() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("link target");
        std::fs::write(elsewhere.join("x.md"), "outside\n").expect("outside file");
        let actor = root.path().join("actor-link");
        let repository = Repository::clone(
            root.path()
                .join("remote.git")
                .to_str()
                .expect("remote path"),
            &actor,
        )
        .expect("actor checkout");
        std::os::unix::fs::symlink(&elsewhere, actor.join("vault/Assets")).expect("symlink");
        let mut index = repository.index().expect("index");
        index
            .add_path(Path::new("vault/Assets"))
            .expect("stage link");
        index.write().expect("write index");
        commit_staged_and_push(&repository, "add link");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull the link");
        assert!(
            std::fs::symlink_metadata(config.vault_path.join("Assets"))
                .expect("link")
                .file_type()
                .is_symlink()
        );
        std::fs::remove_file(actor.join("vault/Assets")).expect("remove link");
        std::fs::create_dir(actor.join("vault/Assets")).expect("folder");
        std::fs::write(actor.join("vault/Assets/x.md"), "inside\n").expect("inside file");
        let mut index = repository.index().expect("index");
        index
            .remove_path(Path::new("vault/Assets"))
            .expect("unstage link");
        index
            .add_path(Path::new("vault/Assets/x.md"))
            .expect("stage folder");
        index.write().expect("write index");
        commit_staged_and_push(&repository, "replace link");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("link replaced");

        assert_eq!(outcome, ManagedSyncOutcome::PullOnlyFastForwarded);
        assert_eq!(
            std::fs::read_to_string(elsewhere.join("x.md")).expect("outside file"),
            "outside\n"
        );
    }

    /// #895: libgit2 writes one side of such a conflict beside the other, as
    /// `Plans~<commit>`. Undoing the merge left that file, and the next turn
    /// committed it as a note and wrote another.
    #[test]
    fn a_conflict_between_a_file_and_a_folder_leaves_no_extra_file() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let vault = &config.vault_path;
        let note = "one\ntwo\nthree\nfour\n";
        std::fs::write(vault.join("Plans"), note).expect("file");
        std::fs::create_dir(vault.join("Trips")).expect("folder");
        std::fs::write(vault.join("Trips/a.md"), note).expect("note");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
        let edited = "one\ntwo\nthree\nfive\n";
        remote_commit(root.path(), "vault/Plans", edited, "edit file");
        remote_commit(root.path(), "vault/Trips/a.md", edited, "edit note");
        std::fs::remove_file(vault.join("Plans")).expect("remove file");
        std::fs::create_dir(vault.join("Plans")).expect("folder");
        std::fs::write(vault.join("Plans/b.md"), "something else\n").expect("note");
        std::fs::remove_dir_all(vault.join("Trips")).expect("remove folder");
        std::os::unix::fs::symlink("missing", vault.join("Trips")).expect("link");

        let mut committed = None;
        for _ in 0..2 {
            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("both sides changed");

            assert_conflict_names(&error, &["vault/Plans", "vault/Trips", "vault/Trips/a.md"]);
            let mut names = std::fs::read_dir(vault)
                .expect("vault")
                .map(|entry| entry.expect("entry").file_name())
                .collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["Home.md", "Plans", "Trips"]);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            assert_eq!(checkout.state(), git2::RepositoryState::Clean);
            assert_eq!(checkout.statuses(None).expect("statuses").len(), 0);
            let head = local_head(&config);
            assert_eq!(*committed.get_or_insert(head), head, "one commit is enough");
        }
    }

    /// #895: libgit2 calls this merge clean, since the note both sides had in
    /// the folder sorts between the two names it compares. Checked out, it
    /// replaced the link with a folder.
    #[test]
    fn a_note_added_to_a_folder_replaced_here_is_a_conflict() {
        for is_link in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let trips = config.vault_path.join("Trips");
            std::fs::create_dir(&trips).expect("folder");
            std::fs::write(trips.join("a.md"), "note\n").expect("note");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
            remote_commit(root.path(), "vault/Trips/new.md", "remote\n", "add note");
            std::fs::remove_dir_all(&trips).expect("remove folder");
            if is_link {
                std::os::unix::fs::symlink("missing", &trips).expect("link");
            } else {
                std::fs::write(&trips, "file\n").expect("file");
            }

            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("a file and a folder of one name");

            assert_conflict_names(&error, &["vault/Trips"]);
            let found = std::fs::symlink_metadata(&trips).expect("still there");
            assert_eq!(found.is_symlink(), is_link);
            assert!(!found.is_dir());
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        }
    }

    /// #895: a file or a link is gone once a folder has its place. The notes of
    /// a folder are gone once a link has its place, even when the link leads to
    /// files of the same names. A link with no target is still a link.
    #[test]
    fn two_way_commits_files_links_and_folders_that_replace_each_other() {
        use std::os::unix::fs::symlink;
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let vault = &config.vault_path;
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("link target");
        std::fs::write(elsewhere.join("a.md"), "outside\n").expect("outside note");
        std::fs::create_dir(vault.join("moved")).expect("folder");
        std::fs::write(vault.join("moved/a.md"), "note\n").expect("note");
        std::fs::write(vault.join("moved/big.bin"), "small\n").expect("file");
        std::fs::write(vault.join("file"), "file\n").expect("file");
        symlink(&elsewhere, vault.join("link")).expect("link");
        symlink("file", vault.join("retargeted")).expect("link");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");

        for name in ["file", "link"] {
            std::fs::remove_file(vault.join(name)).expect("remove");
            std::fs::create_dir(vault.join(name)).expect("folder");
            std::fs::write(vault.join(name).join("a.md"), "note\n").expect("note");
        }
        std::fs::remove_dir_all(vault.join("moved")).expect("remove folder");
        symlink(&elsewhere, vault.join("moved")).expect("link");
        // Over the size limit, and outside the Vault.
        std::fs::File::create(elsewhere.join("big.bin"))
            .and_then(|file| file.set_len(super::super::MAX_OBJECT_BYTES + 1))
            .expect("sparse file");
        symlink("missing", vault.join("new")).expect("link");
        std::fs::remove_file(vault.join("retargeted")).expect("remove");
        symlink("missing", vault.join("retargeted")).expect("link");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("second sync");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: false
            }
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        let head = remote.head().expect("head").peel_to_tree().expect("tree");
        let folder = head.get_path(Path::new("vault")).expect("vault");
        let folder = remote.find_tree(folder.id()).expect("vault tree");
        let at_remote = |path: &str| {
            let entry = folder.get_path(Path::new(path)).expect(path);
            let blob = remote.find_blob(entry.id()).expect("blob");
            let text = String::from_utf8(blob.content().to_vec()).expect("text");
            (entry.filemode(), text)
        };
        let file = |text: &str| (i32::from(git2::FileMode::Blob), text.to_string());
        let link = |target: &str| (i32::from(git2::FileMode::Link), target.to_string());
        assert_eq!(folder.len(), 6);
        assert_eq!(at_remote("Home.md"), file("# Home\n"));
        assert_eq!(at_remote("file/a.md"), file("note\n"));
        assert_eq!(at_remote("link/a.md"), file("note\n"));
        assert_eq!(
            at_remote("moved"),
            link(elsewhere.to_str().expect("target"))
        );
        assert_eq!(at_remote("new"), link("missing"));
        assert_eq!(at_remote("retargeted"), link("missing"));
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.statuses(None).expect("statuses").len(), 0);
    }

    #[test]
    fn a_merge_onto_an_ignored_note_is_a_conflict_that_keeps_the_note_and_the_local_commit() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let note = "vault/private/Merge.md";
        ignored_notes(&config, "vault/private/", &[note]);
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local note");
        remote_commit(root.path(), note, "remote version\n", "force add merge");
        remote_commit(root.path(), "vault/Other.md", "other\n", "unrelated remote");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored note in the way");

        assert_conflict_names(&error, &[note]);
        assert_notes_unchanged(&config, &[note]);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Local.md"), "local\n");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        assert!(!config.vault_path.join("Other.md").exists());
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert!(
            remote
                .head()
                .expect("remote head")
                .peel_to_tree()
                .expect("remote tree")
                .get_path(Path::new("vault/Local.md"))
                .is_err()
        );
    }

    #[test]
    fn a_gitignore_rule_protects_a_note_from_a_force_added_remote_copy() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join(".gitignore"), "private/\n").expect("gitignore");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push the gitignore");
        let note = "vault/private/Diary.md";
        std::fs::create_dir_all(config.vault_path.join("private")).expect("private folder");
        std::fs::write(
            config.repository_path.join(note),
            format!("hatchdoor {note}\n"),
        )
        .expect("ignored note");
        let before = local_head(&config);
        // `commit` stages with `add_path`, which ignores ignore rules as
        // `git add -f` does.
        remote_commit(root.path(), note, "laptop version\n", "force add diary");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored note in the way");

        assert_conflict_names(&error, &[note]);
        assert_notes_unchanged(&config, &[note]);
        assert_eq!(local_head(&config), before);
    }

    #[test]
    fn a_merge_bringing_a_file_where_an_ignored_folder_stands_is_a_conflict() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let notes = ["vault/drafts/A.md", "vault/drafts/B.md"];
        ignored_notes(&config, "vault/drafts/", &notes);
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local note");
        remote_commit(
            root.path(),
            "vault/drafts",
            "a plain file\n",
            "add drafts file",
        );

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ignored folder in the way");

        assert_conflict_names(&error, &notes);
        assert_notes_unchanged(&config, &notes);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        assert_eq!(file_at_head(&checkout, "vault/Local.md"), "local\n");
    }

    #[test]
    fn an_empty_ignored_folder_in_the_way_never_blocks_a_sync() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(
            config.repository_path.join(".git/info/exclude"),
            "vault/drafts/\n",
        )
        .expect("exclude rule");
        std::fs::create_dir(config.vault_path.join("drafts")).expect("empty folder");
        remote_commit(
            root.path(),
            "vault/drafts",
            "a plain file\n",
            "add drafts file",
        );

        synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect("an empty folder holds nothing to lose");

        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("drafts")).expect("remote file"),
            "a plain file\n"
        );
    }

    /// Point the gitlink at `path` to `target` in a commit pushed to the remote.
    fn remote_gitlink(root: &Path, path: &str, target: git2::Oid, message: &str) {
        let actor = root.join(format!("actor-{}", message.replace(' ', "-")));
        let repository = Repository::clone(
            root.join("remote.git").to_str().expect("remote path"),
            &actor,
        )
        .expect("actor checkout");
        let mut index = repository.index().expect("index");
        index
            .add(&index_entry(
                Path::new(path),
                target,
                u32::try_from(i32::from(git2::FileMode::Commit)).expect("mode"),
            ))
            .expect("stage gitlink");
        index.write().expect("write index");
        let tree = repository
            .find_tree(index.write_tree().expect("tree id"))
            .expect("tree");
        let parent = repository
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        let signature = Signature::now("Test", "test@example.test").expect("signature");
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                message,
                &tree,
                &[&parent],
            )
            .expect("commit gitlink");
        repository
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("push gitlink");
    }

    #[test]
    fn a_submodule_pointer_moving_never_blocks_a_sync() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let upstream = root.path().join("submodule-upstream");
        let upstream_repository = Repository::init(&upstream).expect("submodule upstream");
        commit(&upstream_repository, "Inner.md", "inner\n", "first");
        let first = upstream_repository
            .head()
            .expect("head")
            .target()
            .expect("oid");
        commit(&upstream_repository, "Inner.md", "inner again\n", "second");
        let second = upstream_repository
            .head()
            .expect("head")
            .target()
            .expect("oid");
        remote_gitlink(root.path(), "vault/sub", first, "add submodule");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull the submodule");
        // The submodule as `git submodule update` leaves it: a checkout of
        // its own, at the commit the outer `HEAD` points to, whose files the
        // outer `HEAD` does not list.
        let submodule = config.vault_path.join("sub");
        let _ = std::fs::remove_dir(&submodule);
        let inner = Repository::clone(upstream.to_str().expect("upstream path"), &submodule)
            .expect("submodule checkout");
        inner
            .reset(
                inner.find_commit(first).expect("first").as_object(),
                git2::ResetType::Hard,
                None,
            )
            .expect("submodule at first");
        remote_gitlink(root.path(), "vault/sub", second, "bump submodule");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pointer moves");

        assert_eq!(outcome, ManagedSyncOutcome::PullOnlyFastForwarded);
        assert_eq!(
            std::fs::read_to_string(submodule.join("Inner.md")).expect("submodule note"),
            "inner\n"
        );
    }

    #[test]
    fn an_ignored_note_the_remote_does_not_touch_never_blocks_a_sync() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let note = "vault/private/Diary.md";
        ignored_notes(&config, "vault/private/", &[note]);
        std::fs::write(config.vault_path.join("Local.md"), "local\n").expect("local note");
        remote_commit(root.path(), "vault/Other.md", "other\n", "unrelated remote");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("merge and push");

        assert_notes_unchanged(&config, &[note]);
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Other.md")).expect("merged"),
            "other\n"
        );
    }

    #[test]
    fn two_way_rejects_outside_dirty_work_without_committing_or_overwriting_it() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let outside = config.repository_path.join("outside.txt");
        std::fs::write(&outside, "outside\n").expect("outside edit");
        std::fs::write(config.vault_path.join("Home.md"), "inside\n").expect("inside edit");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("outside dirty work");

        assert!(matches!(error, ManagedSyncError::DirtyWorkingCopy { .. }));
        assert_eq!(
            std::fs::read_to_string(outside).expect("outside remains"),
            "outside\n"
        );
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Home.md")).expect("inside remains"),
            "inside\n"
        );
    }

    /// #864: a Two-way turn never commits over staging outside the Vault,
    /// because it refuses that change before it touches the index.
    #[test]
    fn two_way_refuses_a_change_staged_outside_the_vault_and_keeps_it_staged() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.repository_path.join("outside.md"), "outside\n")
            .expect("outside edit");
        stage(&checkout, "outside.md");
        std::fs::write(config.vault_path.join("Home.md"), "inside\n").expect("inside edit");
        let head = checkout.head().expect("head").target();

        for turn in [synchronize_managed_checkout, commit_managed_checkout] {
            let error = turn(&config, &WriteLedger::new()).expect_err("staged outside work");
            assert!(matches!(error, ManagedSyncError::DirtyWorkingCopy { .. }));

            let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
            assert_eq!(checkout.head().expect("head").target(), head);
            assert!(
                checkout
                    .index()
                    .expect("index on disk")
                    .get_path(Path::new("outside.md"), 0)
                    .is_some(),
                "the change is still staged"
            );
        }
    }

    /// #864: Git's status hides a file marked `skip-worktree`, so the refusal
    /// above never sees it. The commit must leave its index entry alone, or the
    /// file turns up as a change outside the Vault and blocks every later turn.
    #[test]
    fn two_way_keeps_the_skip_worktree_mark_of_a_file_outside_the_vault() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "local.conf", "shared\n", "outside file");
        git(
            &config.repository_path,
            &["update-index", "--skip-worktree", "local.conf"],
        );
        std::fs::write(config.repository_path.join("local.conf"), "mine\n").expect("own edit");

        for text in ["one\n", "two\n"] {
            std::fs::write(config.vault_path.join("Home.md"), text).expect("inside edit");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");
        }

        let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
        assert_eq!(file_at_head(&checkout, "vault/Home.md"), "two\n");
        assert_eq!(file_at_head(&checkout, "local.conf"), "shared\n");
    }

    /// A Two-way fixture whose Vault also holds two notes marked
    /// `skip-worktree`: `Absent.md`, taken off the disk as a sparse checkout
    /// does, and `Private.md`, with edits of its own.
    fn fixture_with_marked_notes() -> (TempDir, ManagedSyncConfig) {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        for path in MARKED_NOTES {
            commit(&checkout, path, "committed\n", path);
        }
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push the notes");
        mark_the_notes(&config);
        (root, config)
    }

    fn mark_the_notes(config: &ManagedSyncConfig) {
        for path in MARKED_NOTES {
            git(
                &config.repository_path,
                &["update-index", "--skip-worktree", path],
            );
        }
        std::fs::remove_file(config.vault_path.join("Absent.md")).expect("hide note");
        std::fs::write(config.vault_path.join("Private.md"), "private\n").expect("private edit");
    }

    const MARKED_NOTES: [&str; 2] = ["vault/Absent.md", "vault/Private.md"];

    /// Both notes as committed in `HEAD`, still marked in the index on disk, and
    /// untouched in the working tree.
    fn assert_marked_notes_untouched(config: &ManagedSyncConfig) {
        let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
        let marked = marked_files(&checkout).expect("index on disk");
        for path in MARKED_NOTES {
            assert_eq!(file_at_head(&checkout, path), "committed\n", "{path}");
            assert!(marked.contains(Path::new(path)), "{path} is still marked");
        }
        assert!(!config.vault_path.join("Absent.md").exists());
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Private.md")).expect("private note"),
            "private\n"
        );
    }

    /// #893: neither a note a sparse checkout took off the disk nor a marked
    /// note's own edits are changes to commit or push.
    #[test]
    fn two_way_leaves_notes_marked_skip_worktree_as_committed() {
        let (root, config) = fixture_with_marked_notes();

        for turn in [commit_managed_checkout, synchronize_managed_checkout] {
            for text in ["one\n", "two\n"] {
                std::fs::write(config.vault_path.join("Home.md"), text).expect("edit");
                turn(&config, &WriteLedger::new()).expect("turn");
                assert_marked_notes_untouched(&config);
                let checkout = Repository::open(&config.repository_path).expect("checkout");
                assert_eq!(file_at_head(&checkout, "vault/Home.md"), text);
            }
        }
        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "two\n");
        for path in MARKED_NOTES {
            assert_eq!(file_at_head(&remote, path), "committed\n", "{path}");
        }
        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("nothing to do"),
            ManagedSyncOutcome::UpToDate
        );
        assert_marked_notes_untouched(&config);
    }

    /// #893: a turn writes the index out again when it takes in the remote's
    /// changes, by fast-forward or by merge.
    #[test]
    fn two_way_keeps_the_skip_worktree_marks_when_the_remote_moved() {
        let (root, config) = fixture_with_marked_notes();

        remote_commit(root.path(), "vault/Other.md", "one\n", "fast forward");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("fast-forward");
        assert_marked_notes_untouched(&config);

        remote_commit(root.path(), "vault/Other.md", "two\n", "merge");
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("edit");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("merge");
        assert_marked_notes_untouched(&config);

        remote_commit(root.path(), "vault/Home.md", "theirs\n", "conflict");
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        for _ in 0..2 {
            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("merge conflict");
            assert!(matches!(error, ManagedSyncError::Conflict { .. }));
            assert_marked_notes_untouched(&config);
        }
    }

    /// #893: a marked note's own edits exist nowhere else, so a remote change to
    /// one stops the turn and names it.
    #[test]
    fn a_remote_change_to_a_marked_note_on_disk_stops_and_names_it() {
        for removed in [false, true] {
            for diverged in [false, true] {
                let (root, config) = fixture_with_marked_notes();
                change_on_the_remote(&root, "vault/Private.md", removed);
                if diverged {
                    std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
                }

                let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                    .expect_err("the note is in the way");

                assert_conflict_names(&error, &["vault/Private.md"]);
                assert_marked_notes_untouched(&config);
                let checkout = Repository::open(&config.repository_path).expect("checkout");
                assert_eq!(checkout.state(), git2::RepositoryState::Clean);
            }
        }
    }

    fn change_on_the_remote(root: &TempDir, path: &str, removed: bool) {
        remote_tree_commit(root.path(), "remote change", |remote, index| {
            if removed {
                index.remove_path(Path::new(path)).expect("remove note");
            } else {
                put(remote, index, path, b"theirs\n");
            }
        });
    }

    /// #969: Git takes a remote change to a note a sparse checkout hides into
    /// `HEAD` and the index, and leaves it off the disk.
    #[test]
    fn a_remote_change_to_a_hidden_note_arrives_without_the_file() {
        for removed in [false, true] {
            for (mode, diverged) in [
                (ManagedSyncMode::PullOnly, false),
                (ManagedSyncMode::TwoWay, false),
                (ManagedSyncMode::TwoWay, true),
            ] {
                let (root, mut config) = fixture_with_marked_notes();
                config.mode = mode;
                change_on_the_remote(&root, "vault/Absent.md", removed);
                remote_commit(root.path(), "vault/Other.md", "other\n", "another note");
                if diverged {
                    std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
                }

                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");

                assert!(!config.vault_path.join("Absent.md").exists());
                assert!(config.vault_path.join("Other.md").exists());
                let checkout = Repository::open(&config.repository_path).expect("reopen");
                assert_eq!(is_at_head(&checkout, "vault/Absent.md"), !removed);
                let marked = marked_files(&checkout).expect("index on disk");
                assert_eq!(marked.contains(Path::new("vault/Absent.md")), !removed);
                assert!(marked.contains(Path::new("vault/Private.md")));
                if !removed {
                    assert_eq!(file_at_head(&checkout, "vault/Absent.md"), "theirs\n");
                }
                assert_eq!(staged(&config), [], "the index follows the branch");
                assert!(!checkout.path().join("HATCHDOOR_INDEX_BASE").exists());
                assert_eq!(
                    synchronize_managed_checkout(&config, &WriteLedger::new()),
                    Ok(ManagedSyncOutcome::UpToDate)
                );
            }
        }
    }

    /// #969: libgit2 calls a file a sparse checkout took off the disk deleted.
    #[test]
    fn hidden_files_are_no_local_work_in_any_mode() {
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            for hidden in ["vault/Absent.md", "outside.md"] {
                let (root, config) = fixture(mode);
                remote_commit(root.path(), hidden, "hidden\n", "a file to hide");
                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull it");
                git(
                    &config.repository_path,
                    &["update-index", "--skip-worktree", hidden],
                );
                std::fs::remove_file(config.repository_path.join(hidden)).expect("hide");
                remote_commit(root.path(), "vault/Other.md", "other\n", "another note");
                if mode == ManagedSyncMode::TwoWay {
                    std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
                }

                synchronize_managed_checkout(&config, &WriteLedger::new())
                    .unwrap_or_else(|error| panic!("{mode:?}, {hidden}: {error}"));

                assert!(config.vault_path.join("Other.md").exists());
                assert!(is_at_head(&remote_repository(&root), hidden));
                if mode == ManagedSyncMode::TwoWay {
                    assert_eq!(
                        file_at_head(&remote_repository(&root), "vault/Home.md"),
                        "ours\n"
                    );
                }
            }
        }
    }

    /// #969: the whole Vault folder can be off the disk, and what stands in the
    /// place of a hidden note is not that note.
    #[test]
    fn a_folder_where_a_hidden_note_was_keeps_its_own_notes() {
        let (root, config) = fixture_with_marked_notes();
        std::fs::create_dir(config.vault_path.join("Absent.md")).expect("folder");
        std::fs::write(config.vault_path.join("Absent.md/Own.md"), "own\n").expect("note");
        change_on_the_remote(&root, "vault/Absent.md", false);

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Absent.md"), "theirs\n");
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Absent.md/Own.md")).expect("kept"),
            "own\n"
        );
    }

    /// #969: a folder in the note's place keeps libgit2 from taking the removal
    /// into the index, where the entry would stop every later sync.
    #[test]
    fn a_hidden_note_removed_under_a_folder_of_its_name_is_gone_for_good() {
        let (root, config) = fixture_with_marked_notes();
        std::fs::create_dir(config.vault_path.join("Absent.md")).expect("folder");
        std::fs::write(config.vault_path.join("Absent.md/Own.md"), "own\n").expect("note");
        change_on_the_remote(&root, "vault/Absent.md", true);

        for note in ["vault/One.md", "vault/Two.md"] {
            remote_commit(
                root.path(),
                note,
                "note\n",
                note.trim_start_matches("vault/"),
            );
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");
        }

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Absent.md/Own.md"), "own\n");
    }

    /// #969: Git goes by the rules of a hidden `.gitignore`, and libgit2 does not.
    #[test]
    fn a_hidden_ignore_file_still_keeps_private_notes_out() {
        for folder in ["", "vault/", "vault/a [b]/"] {
            for rule in ["secret*", "/secret.md", "sub/secret.md"] {
                let (root, config) = fixture(ManagedSyncMode::TwoWay);
                let ignore = format!("{folder}.gitignore");
                remote_commit(root.path(), &ignore, "# rules\n\n", "rules");
                remote_tree_commit(root.path(), "real rules", |remote, index| {
                    let rules = format!("# rules\n\n{rule}\n!secret.txt\n");
                    put(remote, index, &ignore, rules.as_bytes());
                });
                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("pull it");
                git(
                    &config.repository_path,
                    &["update-index", "--skip-worktree", &ignore],
                );
                std::fs::remove_file(config.repository_path.join(&ignore)).expect("hide");
                let place = if folder.is_empty() { "vault/" } else { folder };
                let rule_reaches = !(folder.is_empty() && rule.contains('/'));
                let secret = format!(
                    "{place}{}secret.md",
                    if rule.starts_with("sub/") { "sub/" } else { "" }
                );
                for file in [
                    secret.clone(),
                    format!("{place}open.md"),
                    format!("{place}secret.txt"),
                ] {
                    let file = config.repository_path.join(file);
                    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
                    std::fs::write(file, "text\n").expect("note");
                }
                let git_ignores = std::process::Command::new("git")
                    .args(["check-ignore", "-q", &secret])
                    .current_dir(&config.repository_path)
                    .status()
                    .expect("git check-ignore")
                    .success();
                assert_eq!(git_ignores, rule_reaches, "{ignore}: {rule}");

                synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");

                let remote = remote_repository(&root);
                assert_eq!(
                    is_at_head(&remote, &secret),
                    !rule_reaches,
                    "{ignore}: {rule}"
                );
                assert!(is_at_head(&remote, &format!("{place}open.md")));
                assert!(is_at_head(&remote, &format!("{place}secret.txt")));
            }
        }
    }

    /// #969: neither a rule that lets everything back in, a byte order mark nor a
    /// content the repository lacks may let a private note out.
    #[test]
    fn a_hidden_ignore_file_never_lets_out_what_another_keeps_in() {
        for (rules, lost) in [
            ("*.tmp\n!*.md\n", false),
            ("\u{feff}secret.md\n", false),
            ("/\n!\nsecret.md\n", false),
            ("secret.md\n\0", false),
            ("secret.md\n", true),
        ] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let vault = &config.vault_path;
            std::fs::create_dir(vault.join("private")).expect("folder");
            std::fs::write(vault.join("private/.gitignore"), "*\n!.gitignore\n").expect("rules");
            std::fs::write(vault.join(".gitignore"), rules).expect("rules");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("first sync");
            git(
                &config.repository_path,
                &["update-index", "--skip-worktree", "vault/.gitignore"],
            );
            std::fs::remove_file(vault.join(".gitignore")).expect("hide");
            if lost {
                let id = git2::Oid::hash_object(git2::ObjectType::Blob, rules.as_bytes())
                    .expect("id")
                    .to_string();
                let objects = config.repository_path.join(".git/objects");
                std::fs::remove_file(objects.join(&id[..2]).join(&id[2..])).expect("lose it");
            }
            for note in ["private/x.md", "secret.md"] {
                std::fs::write(vault.join(note), "private\n").expect("note");
            }
            std::fs::write(vault.join("Home.md"), "edit\n").expect("edit");

            let result = synchronize_managed_checkout(&config, &WriteLedger::new());

            let remote = remote_repository(&root);
            if lost {
                result.expect_err("the rules are not known");
            } else {
                result.unwrap_or_else(|error| panic!("{rules:?}: {error}"));
                assert_eq!(file_at_head(&remote, "vault/Home.md"), "edit\n");
            }
            assert!(!is_at_head(&remote, "vault/private/x.md"), "{rules:?}");
            if rules.contains("secret") {
                assert!(!is_at_head(&remote, "vault/secret.md"), "{rules:?}");
            }
        }
    }

    /// #969: a lock that comes while the files are written holds up the index
    /// alone, and the next turn still knows the hidden note is not on disk.
    #[test]
    fn a_hidden_note_changed_beside_a_lock_is_brought_up_by_the_next_turn() {
        let (root, config) = fixture_with_marked_notes();
        change_on_the_remote(&root, "vault/Absent.md", false);
        remote_commit(root.path(), "vault/Other.md", "other\n", "another note");
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        fetch(&checkout, &config).expect("fetch");
        let relation = graph(&checkout, &config).expect("graph");
        let lock = config.repository_path.join(".git/index.lock");
        std::fs::write(&lock, "").expect("lock");
        integrate(&checkout, &config, &relation).expect_err("the index cannot be written");
        std::fs::remove_file(&lock).expect("unlock");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Ok(ManagedSyncOutcome::UpToDate)
        );

        let checkout = Repository::open(&config.repository_path).expect("reopen");
        assert_eq!(file_at_head(&checkout, "vault/Absent.md"), "theirs\n");
        assert_eq!(staged(&config), []);
        assert_eq!(
            marked_files(&checkout).expect("index on disk"),
            MARKED_NOTES.map(PathBuf::from).into()
        );
    }

    /// #893: only what the remote changed is in its way, not what an unpushed
    /// commit here did to a note before it was marked.
    #[test]
    fn a_conflict_beside_a_marked_note_with_unpushed_commits_names_the_conflict() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        for path in MARKED_NOTES {
            commit(&checkout, path, "committed\n", path);
        }
        mark_the_notes(&config);
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        remote_commit(root.path(), "vault/Home.md", "theirs\n", "conflict");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the notes conflict");

        assert_conflict_names(&error, &["vault/Home.md"]);
        assert_marked_notes_untouched(&config);
    }

    /// #893, #894: a conflict leaves a marked note and what an operator staged as
    /// they were, also beside a name that is not valid UTF-8, which once kept the
    /// merge from being undone.
    #[test]
    fn a_conflict_beside_an_undecodable_name_keeps_marked_and_staged_notes() {
        let (root, config) = fixture_with_marked_notes();
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.vault_path.join("Home.md"), "staged\n").expect("staged content");
        stage(&checkout, "vault/Home.md");
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        remote_tree_commit(root.path(), "conflict", |remote, index| {
            put(remote, index, "vault/Home.md", b"theirs\n");
            put(remote, index, b"vault/caf\xe9.md", b"name\n");
        });

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the notes conflict");

        assert_conflict_names(&error, &["vault/Home.md"]);
        assert_marked_notes_untouched(&config);
        assert_eq!(
            staged(&config),
            [("vault/Home.md".to_owned(), Some("staged\n".to_owned()))]
        );
        let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
        assert_checkout_is_consistent(&checkout);
    }

    /// #893: a note staged as new and then marked is in no commit, so an index
    /// that follows `HEAD` has no entry to carry its mark. The turn commits and
    /// pushes around it, and stops before it takes anything in.
    #[test]
    fn a_new_note_marked_skip_worktree_is_never_committed() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.vault_path.join("New.md"), "private\n").expect("new note");
        stage(&checkout, "vault/New.md");
        git(
            &config.repository_path,
            &["update-index", "--skip-worktree", "vault/New.md"],
        );
        let assert_left_out = |home: &str| {
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            assert!(!is_at_head(&checkout, "vault/New.md"));
            assert!(!is_at_head(&remote_repository(&root), "vault/New.md"));
            assert_eq!(file_at_head(&checkout, "vault/Home.md"), home);
            let marked = marked_files(&checkout).expect("index on disk");
            assert_eq!(marked, BTreeSet::from([PathBuf::from("vault/New.md")]));
        };

        for home in ["one\n", "two\n"] {
            std::fs::write(config.vault_path.join("Home.md"), home).expect("edit");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push");
            assert_left_out(home);
            assert_eq!(
                file_at_head(&remote_repository(&root), "vault/Home.md"),
                home
            );
        }

        remote_commit(root.path(), "vault/Other.md", "theirs\n", "remote note");
        for home in ["two\n", "three\n", "three\n"] {
            std::fs::write(config.vault_path.join("Home.md"), home).expect("edit");
            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("nothing is taken in");
            assert_conflict_names(&error, &["vault/New.md"]);
            assert_left_out(home);
        }
    }

    /// #893: a merge follows a rename made here, so a remote edit under the old
    /// name lands on the new one, which may be marked by now.
    #[test]
    fn a_remote_edit_that_follows_a_rename_onto_a_marked_note_names_it() {
        for on_disk in [None, Some(false), Some(true)] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let text = "one line of many\n".repeat(50);
            std::fs::write(config.vault_path.join("Old.md"), &text).expect("note");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync it");
            let renamed = config.vault_path.join("Renamed.md");
            std::fs::rename(config.vault_path.join("Old.md"), &renamed).expect("rename");
            commit_managed_checkout(&config, &WriteLedger::new()).expect("commit the rename");
            git(
                &config.repository_path,
                &["update-index", "--skip-worktree", "vault/Renamed.md"],
            );
            match on_disk {
                None => std::fs::remove_file(&renamed).expect("hide note"),
                Some(false) => {}
                Some(true) => std::fs::write(&renamed, "private\n").expect("private edit"),
            }
            let before = std::fs::read(&renamed).ok();
            remote_commit(
                root.path(),
                "vault/Old.md",
                &format!("{text}remote\n"),
                "remote edit",
            );

            let result = synchronize_managed_checkout(&config, &WriteLedger::new());

            if on_disk.is_none() {
                // Hidden notes move on without the file (#969).
                result.expect("sync");
                let checkout = Repository::open(&config.repository_path).expect("checkout");
                assert!(file_at_head(&checkout, "vault/Renamed.md").ends_with("remote\n"));
            } else {
                assert_conflict_names(
                    &result.expect_err("the marked note is in the way"),
                    &["vault/Renamed.md"],
                );
            }
            assert_eq!(std::fs::read(&renamed).ok(), before);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            assert_eq!(checkout.state(), git2::RepositoryState::Clean);
            assert_eq!(marked_files(&checkout).expect("index on disk").len(), 1);
        }
    }

    /// Every path the index on disk holds otherwise than `HEAD`, with the text
    /// staged there, or `None` for a staged removal.
    fn staged(config: &ManagedSyncConfig) -> Vec<(String, Option<String>)> {
        let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
        let index = checkout.index().expect("index on disk");
        let head = head_tree(&checkout).expect("head tree");
        let diff = checkout
            .diff_tree_to_index(Some(&head), Some(&index), None)
            .expect("staged changes");
        diff.deltas()
            .map(|delta| {
                let path = delta.new_file().path().expect("path");
                let text = index.get_path(path, 0).map(|entry| {
                    let blob = checkout.find_blob(entry.id).expect("staged blob");
                    String::from_utf8(blob.content().to_vec()).expect("UTF-8 file")
                });
                (path.to_str().expect("UTF-8 path").to_owned(), text)
            })
            .collect()
    }

    /// #894: the merge or fast-forward that takes in the remote's changes
    /// writes the index out, and must not drop what an operator staged.
    #[test]
    fn staged_vault_content_survives_a_turn_that_integrates() {
        for (later_edit, committed) in [("worktree\n", true), ("# Home\n", false)] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            let home = config.vault_path.join("Home.md");
            std::fs::write(&home, "staged\n").expect("staged content");
            stage(&checkout, "vault/Home.md");
            std::fs::write(&home, later_edit).expect("later edit");
            remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");

            assert_eq!(
                synchronize_managed_checkout(&config, &WriteLedger::new()),
                Ok(ManagedSyncOutcome::TwoWaySynchronized {
                    committed,
                    integrated: true,
                })
            );

            assert_eq!(
                staged(&config),
                [("vault/Home.md".to_owned(), Some("staged\n".to_owned()))]
            );
            let remote = remote_repository(&root);
            assert_eq!(file_at_head(&remote, "vault/Home.md"), later_edit);
            assert_eq!(std::fs::read_to_string(&home).expect("note"), later_edit);
            assert!(config.vault_path.join("Other.md").exists());
        }
    }

    /// #894: what is staged may be a new note or a removal, and the remote may
    /// have changed the same note. The staged version stays, since it exists
    /// nowhere else, and the remote's is in the commit and on disk.
    #[test]
    fn every_kind_of_staging_stays_when_the_remote_changed_the_same_notes() {
        for diverged in [false, true] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            for note in ["vault/Gone.md", "vault/Plain.md"] {
                commit(&checkout, note, "committed\n", note);
            }
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push the notes");
            for note in ["Home.md", "New.md"] {
                std::fs::write(config.vault_path.join(note), "staged\n").expect("staged content");
                stage(&checkout, &format!("vault/{note}"));
            }
            std::fs::write(config.vault_path.join("Home.md"), "# Home\n").expect("put back");
            std::fs::remove_file(config.vault_path.join("New.md")).expect("take away");
            git(
                &config.repository_path,
                &["rm", "-q", "--cached", "vault/Gone.md"],
            );
            if diverged {
                std::fs::write(config.vault_path.join("Plain.md"), "local\n").expect("edit");
            }
            remote_tree_commit(root.path(), "same notes", |remote, index| {
                for note in ["vault/Home.md", "vault/New.md", "vault/Gone.md"] {
                    put(remote, index, note, b"theirs\n");
                }
            });

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

            let expected = [
                ("vault/Gone.md".to_owned(), None),
                ("vault/Home.md".to_owned(), Some("staged\n".to_owned())),
                ("vault/New.md".to_owned(), Some("staged\n".to_owned())),
            ];
            assert_eq!(staged(&config), expected);
            let remote = remote_repository(&root);
            for note in ["Home.md", "New.md", "Gone.md"] {
                let on_disk = std::fs::read_to_string(config.vault_path.join(note)).expect("note");
                assert_eq!(on_disk, "theirs\n");
                assert_eq!(file_at_head(&remote, &format!("vault/{note}")), "theirs\n");
            }

            // The next turn neither commits the staging nor loses it.
            let head = local_head(&config);
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("next sync");
            assert_eq!(local_head(&config), head);
            assert_eq!(staged(&config), expected);
        }
    }

    /// #894: staging may put a file where the repository has a folder, or a
    /// folder where it has a file.
    #[test]
    fn staging_that_swaps_a_file_and_a_folder_survives_a_merge() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/folder/Note.md", "note\n", "a folder");
        commit(&checkout, "vault/file", "file\n", "a file");
        let mut index = checkout.index().expect("operator index");
        index
            .remove_dir(Path::new("vault/folder"), 0)
            .expect("remove the folder");
        put(&checkout, &mut index, "vault/folder", b"now a file\n");
        put(
            &checkout,
            &mut index,
            "vault/file/Note.md",
            b"in a folder\n",
        );
        index.write().expect("write operator staging");
        let text = |text: &str| Some(text.to_owned());
        let mut expected = vec![
            ("vault/file".to_owned(), None),
            ("vault/file/Note.md".to_owned(), text("in a folder\n")),
            ("vault/folder".to_owned(), text("now a file\n")),
            ("vault/folder/Note.md".to_owned(), None),
        ];
        assert_eq!(staged(&config), expected);
        remote_commit(
            root.path(),
            "vault/folder/Added.md",
            "remote\n",
            "remote note",
        );

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        expected.insert(3, ("vault/folder/Added.md".to_owned(), None));
        assert_eq!(staged(&config), expected);
        git(&config.repository_path, &["write-tree"]);
        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/folder/Note.md"), "note\n");
        assert_eq!(file_at_head(&remote, "vault/file"), "file\n");
    }

    /// #894: the staging is out of the index while the merge is worked out.
    #[test]
    fn staged_vault_content_survives_a_conflict() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.vault_path.join("New.md"), "staged\n").expect("staged content");
        stage(&checkout, "vault/New.md");
        std::fs::write(config.vault_path.join("New.md"), "later\n").expect("later edit");
        std::fs::write(config.vault_path.join("Home.md"), "ours\n").expect("edit");
        remote_commit(root.path(), "vault/Home.md", "theirs\n", "conflict");

        for _ in 0..2 {
            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("merge conflict");
            assert_conflict_names(&error, &["vault/Home.md"]);
            assert_eq!(
                staged(&config),
                [("vault/New.md".to_owned(), Some("staged\n".to_owned()))]
            );
        }
    }

    /// #894: a note committed beside staged content is not itself left staged,
    /// back to its old version. `git add -N` stages no content to keep.
    #[test]
    fn a_two_way_commit_leaves_only_the_staged_note_staged() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.vault_path.join("Home.md"), "staged\n").expect("staged content");
        stage(&checkout, "vault/Home.md");
        for note in ["Home.md", "Announced.md", "Other.md"] {
            std::fs::write(config.vault_path.join(note), "worktree\n").expect("edit");
        }
        git(
            &config.repository_path,
            &["add", "-N", "vault/Announced.md"],
        );

        for (turn, text) in [
            (
                commit_managed_checkout as fn(&ManagedSyncConfig, &WriteLedger) -> _,
                "one\n",
            ),
            (synchronize_managed_checkout, "two\n"),
        ] {
            std::fs::write(config.vault_path.join("Other.md"), text).expect("edit");
            turn(&config, &WriteLedger::new()).expect("turn");
            let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
            assert_eq!(file_at_head(&checkout, "vault/Other.md"), text);
            assert_eq!(
                staged(&config),
                [("vault/Home.md".to_owned(), Some("staged\n".to_owned()))]
            );
        }
    }

    /// #894: a file outside the Vault whose edits its owner hid from Git is no
    /// change while Vault content is staged, whether the remote moved or not.
    #[test]
    fn a_hidden_file_outside_the_vault_stops_no_sync_while_vault_content_is_staged() {
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            commit(&checkout, "local.conf", "shared\n", "outside file");
            git(
                &config.repository_path,
                &["update-index", flag, "local.conf"],
            );
            std::fs::write(config.repository_path.join("local.conf"), "mine\n").expect("own edit");
            let home = config.vault_path.join("Home.md");
            std::fs::write(&home, "staged\n").expect("staged content");
            git(&config.repository_path, &["add", "vault/Home.md"]);

            for (text, remote_moves) in [("# Home\n", false), ("one\n", true), ("two\n", false)] {
                std::fs::write(&home, text).expect("edit");
                if remote_moves {
                    remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");
                }
                synchronize_managed_checkout(&config, &WriteLedger::new())
                    .unwrap_or_else(|error| panic!("{flag}, {text}: {error}"));
                assert_eq!(
                    staged(&config),
                    [("vault/Home.md".to_owned(), Some("staged\n".to_owned()))]
                );
            }
            let remote = remote_repository(&root);
            assert_eq!(file_at_head(&remote, "vault/Home.md"), "two\n");
            assert_eq!(file_at_head(&remote, "local.conf"), "shared\n");
        }
    }

    /// #894: libgit2's diff and status leave out a new file that was staged and
    /// then marked `assume-unchanged`, so nothing but the index itself says that
    /// a merge must not commit it.
    #[test]
    fn a_staged_file_marked_assume_unchanged_is_never_committed_by_a_merge() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.repository_path.join("private.conf"), "private\n").expect("own file");
        git(&config.repository_path, &["add", "private.conf"]);
        git(
            &config.repository_path,
            &["update-index", "--assume-unchanged", "private.conf"],
        );
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("edit");
        remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");

        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Ok(ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: true,
            })
        );

        assert!(!is_at_head(&remote_repository(&root), "private.conf"));
        let checkout = Repository::open(&config.repository_path).expect("reopen checkout");
        let entry = checkout
            .index()
            .expect("index on disk")
            .get_path(Path::new("private.conf"), 0)
            .expect("still staged");
        assert_ne!(entry.flags & git2::IndexEntryFlag::VALID.bits(), 0);
    }

    /// #894: `git add -N` stages nothing, so it holds no place against a note
    /// the remote added or a file that replaced its folder.
    #[test]
    fn an_announced_note_gives_way_to_what_is_committed() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let vault = &config.vault_path;
        std::fs::create_dir(vault.join("a")).expect("folder");
        std::fs::create_dir(vault.join("b")).expect("folder");
        for note in ["vault/a/New.md", "vault/b/New.md", "vault/Theirs.md"] {
            std::fs::write(config.repository_path.join(note), "mine\n").expect("note");
            git(&config.repository_path, &["add", "-N", note]);
        }
        for folder in ["a", "b"] {
            std::fs::remove_dir_all(vault.join(folder)).expect("remove the folder");
        }
        std::fs::write(vault.join("a"), "a file\n").expect("a file in its place");
        std::fs::remove_file(vault.join("Theirs.md")).expect("take away");
        remote_commit(root.path(), "vault/Theirs.md", "theirs\n", "remote note");
        remote_commit(root.path(), "vault/b", "a file\n", "remote file");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        assert_eq!(staged(&config), []);
        git(&config.repository_path, &["write-tree"]);
        assert_eq!(
            file_at_head(&remote_repository(&root), "vault/Theirs.md"),
            "theirs\n"
        );
    }

    /// #894: a staged removal holds no entry, so a file committed where the
    /// removed note's folder was is not left out of the index for it.
    #[test]
    fn a_file_that_replaced_a_removed_folder_is_not_left_staged() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/x/Note.md", "note\n", "a folder");
        git(&config.repository_path, &["rm", "-q", "vault/x/Note.md"]);
        std::fs::write(config.vault_path.join("x"), "a file\n").expect("a file in its place");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        assert_eq!(staged(&config), []);
    }

    /// #894: another Git process may hold the index for an instant, and staged
    /// something by the time it lets go. Giving up would leave the committed note
    /// staged back to its old version, and writing the index read before the wait
    /// would drop what the other process staged.
    #[test]
    fn a_turn_waits_for_another_git_process_and_keeps_what_it_staged() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        let git_dir = config.repository_path.join(".git");
        // Git writes the new index into the lock file, then renames it.
        let lock = git_dir.join("index.lock");
        std::fs::copy(git_dir.join("index"), git_dir.join("other")).expect("copy the index");
        let mut other = git2::Index::open(&git_dir.join("other")).expect("the other index");
        put(&checkout, &mut other, "vault/Staged.md", b"staged\n");
        other.write().expect("write the other index");
        std::fs::rename(git_dir.join("other"), &lock).expect("lock the index");
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("edit");
        let process = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            std::fs::rename(lock, git_dir.join("index")).expect("let go");
        });

        commit_managed_checkout(&config, &WriteLedger::new()).expect("commit");

        process.join().expect("the other process");
        assert_eq!(
            staged(&config),
            [("vault/Staged.md".to_owned(), Some("staged\n".to_owned()))]
        );
    }

    /// #896: libgit2 reloads an index another process rewrote before it reads a
    /// status, which would put what was just staged there in the commit.
    #[test]
    fn a_file_staged_outside_the_vault_during_a_turn_is_not_committed() {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("edit");
        let head = head_tree(&checkout).expect("head tree");

        let mut index = checkout.index().expect("index");
        let marked = seed_index(&mut index, Some(&head)).expect("seed the index");
        std::fs::write(config.repository_path.join("outside.md"), "outside\n").expect("file");
        git(&config.repository_path, &["add", "outside.md"]);
        stage_vault_drift(&checkout, &mut index, Path::new("vault"), &marked, true)
            .expect("stage drift");

        let tree = index.write_tree_to(&checkout).expect("the commit's tree");
        let tree = checkout.find_tree(tree).expect("tree");
        assert!(tracked_entry(&tree, Path::new("outside.md")).is_none());
        assert_ne!(
            tracked_entry(&tree, Path::new("vault/Home.md")),
            tracked_entry(&head, Path::new("vault/Home.md"))
        );
        empty_commit(&config.repository_path, &tree);
        refresh_index(&checkout, &mut index, Some(&head), &tree).expect("refresh the index");
        assert_eq!(
            staged(&config),
            [("outside.md".to_owned(), Some("outside\n".to_owned()))]
        );
    }

    /// Commit `tree` on `HEAD` without a look at the index.
    fn empty_commit(repository: &Path, tree: &git2::Tree<'_>) {
        let repository = Repository::open(repository).expect("repository");
        let head = repository
            .head()
            .and_then(|head| head.peel_to_commit())
            .expect("head");
        let tree = repository.find_tree(tree.id()).expect("tree");
        let signature = git2::Signature::now("Operator", "op@example.test").expect("signature");
        let parents = [&head];
        repository
            .commit(Some("HEAD"), &signature, &signature, "op", &tree, &parents)
            .expect("commit");
    }

    /// Lock the index as another Git process does, and let go after
    /// `milliseconds` by putting the index in place that `change` made of it.
    fn hold_index(
        config: &ManagedSyncConfig,
        milliseconds: u64,
        change: impl FnOnce(&Repository, &mut git2::Index) + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let root = config.repository_path.clone();
        let lock = root.join(".git/index.lock");
        std::fs::write(&lock, "").expect("lock the index");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(milliseconds));
            let other = root.join(".git/other");
            std::fs::copy(root.join(".git/index"), &other).expect("copy the index");
            let mut index = git2::Index::open(&other).expect("the other index");
            change(&Repository::open(&root).expect("repository"), &mut index);
            index.write().expect("write the other index");
            std::fs::rename(&other, &lock).expect("write the lock file");
            std::fs::rename(&lock, root.join(".git/index")).expect("let go");
        })
    }

    /// What an operator's own merge leaves behind when it stops on a conflict.
    fn leave_a_conflict(repository: &Repository, index: &mut git2::Index) {
        let workdir = repository.workdir().expect("workdir");
        std::fs::write(workdir.join("vault/Home.md"), "<<<<<<< ours\n").expect("markers");
        let ours = index
            .get_path(Path::new("vault/Home.md"), 0)
            .expect("entry");
        index
            .remove_path(Path::new("vault/Home.md"))
            .expect("remove");
        for stage in 1..=3u16 {
            let entry = git2::IndexEntry {
                flags: stage << 12,
                path: ours.path.clone(),
                ..ours
            };
            index.add(&entry).expect("conflict entry");
        }
        let head = repository.refname_to_id("HEAD").expect("head");
        std::fs::write(repository.path().join("MERGE_HEAD"), format!("{head}\n"))
            .expect("merge state");
    }

    /// #896: the process a sync waited for may have been an operator's merge. A
    /// conflict it ended in is theirs, before a merge and after a commit alike.
    #[test]
    fn a_merge_an_operator_began_during_a_turn_is_left_to_them() {
        for remote_moves in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            if remote_moves {
                remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");
            } else {
                std::fs::write(config.vault_path.join("Mine.md"), "mine\n").expect("note");
            }
            let process = hold_index(&config, 700, leave_a_conflict);

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("a merge");
            process.join().expect("the other process");
            let error = synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("still a merge");

            assert!(matches!(
                error,
                ManagedSyncError::OperationInProgress { .. }
            ));
            assert!(config.repository_path.join(".git/MERGE_HEAD").exists());
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            assert!(checkout.index().expect("index").has_conflicts());
            assert_ne!(file_at_head(&checkout, "vault/Home.md"), "<<<<<<< ours\n");
        }
    }

    /// #896: an operator's merge can begin and stop while the turn downloads, and
    /// hold the index at no moment the turn looks.
    #[test]
    fn a_merge_an_operator_began_during_the_download_is_left_to_them() {
        for remote_moves in [true, false] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            if remote_moves {
                remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");
            }
            let checkout = open_validated_repository(&config).expect("checkout");
            prepare_two_way_worktree(&checkout, &config, &WriteLedger::new()).expect("clean");
            fetch(&checkout, &config).expect("fetch");
            hold_index(&config, 0, leave_a_conflict)
                .join()
                .expect("the operator's merge");

            let error = reopen_after_fetch(&checkout, &config).map(|_| ());

            assert!(matches!(
                error,
                Err(ManagedSyncError::OperationInProgress { .. })
            ));
        }
    }

    /// #896: a turn that could not move the branch would leave the remote's files
    /// behind as changes made by hand, or a merge half done.
    #[test]
    fn a_sync_writes_nothing_while_another_process_holds_the_branch() {
        for (mode, local_commit) in [
            (ManagedSyncMode::PullOnly, false),
            (ManagedSyncMode::TwoWay, false),
            (ManagedSyncMode::TwoWay, true),
        ] {
            let (root, config) = fixture(mode);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            if local_commit {
                commit(&checkout, "vault/Mine.md", "local\n", "a commit of its own");
            }
            remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
            let held = config.repository_path.join(".git/refs/heads/master.lock");
            std::fs::write(&held, "").expect("hold the branch");

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("held");

            let reopened = Repository::open(&config.repository_path).expect("checkout");
            assert_eq!(reopened.state(), git2::RepositoryState::Clean);
            assert_eq!(reopened.statuses(None).expect("statuses").len(), 0);
            std::fs::remove_file(&held).expect("let go of the branch");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the next turn");
            assert_eq!(file_at_head(&checkout, "vault/Home.md"), "remote\n");
        }
    }

    /// #896: an operator may commit after a turn compared the branches. Going on
    /// would write old text over that commit, or stage its reverse.
    #[test]
    fn an_operators_commit_stops_a_fast_forward_before_it_writes() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
        let checkout = open_validated_repository(&config).expect("checkout");
        fetch(&checkout, &config).expect("fetch");
        let relation = graph(&checkout, &config).expect("graph");
        let operator = Repository::open(&config.repository_path).expect("another process");
        commit(&operator, "vault/Mine.md", "mine\n", "an operator's commit");
        let head = local_head(&config);

        integrate(&checkout, &config, &relation).expect_err("the branch moved");

        assert_eq!(local_head(&config), head);
        assert_eq!(staged(&config), []);
        assert_eq!(operator.statuses(None).expect("statuses").len(), 0);

        // Committed just before the branches were compared, and staged since the
        // turn last read the index.
        commit(&operator, "vault/More.md", "more\n", "another one");
        std::fs::write(config.vault_path.join("Staged.md"), "staged\n").expect("content");
        stage(&operator, "vault/Staged.md");
        let relation = graph(&checkout, &config).expect("graph");
        integrate(&checkout, &config, &relation).expect("merge");
        assert_eq!(
            staged(&config),
            [("vault/Staged.md".to_owned(), Some("staged\n".to_owned()))]
        );
    }

    /// #896: a note announced with `git add -N` holds no content of its own, so
    /// it is left behind like any other when its commit meets a lock, an empty
    /// one too. Git takes an entry that is still only announced for a deletion.
    #[test]
    fn an_announced_note_committed_beside_a_lock_is_brought_up() {
        for content in ["new\n", ""] {
            let (_root, config) = fixture(ManagedSyncMode::TwoWay);
            std::fs::write(config.vault_path.join("New.md"), content).expect("note");
            git(&config.repository_path, &["add", "-N", "vault/New.md"]);
            let lock = config.repository_path.join(".git/index.lock");
            std::fs::write(&lock, "").expect("lock the index");
            commit_managed_checkout(&config, &WriteLedger::new()).expect_err("locked");
            std::fs::remove_file(&lock).expect("let go of the index");

            commit_managed_checkout(&config, &WriteLedger::new()).expect("the next turn");

            git(
                &config.repository_path,
                &["diff", "--cached", "--exit-code"],
            );
        }
    }

    /// #896: an operator's merge that began after the checkout was opened, as
    /// while a commit waited for the index, is theirs to finish.
    #[test]
    fn an_open_merge_stops_a_sync_before_it_writes() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Mine.md", "local\n", "a commit of its own");
        remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
        fetch(&checkout, &config).expect("fetch");
        let relation = graph(&checkout, &config).expect("graph");
        let state = config.repository_path.join(".git/MERGE_HEAD");
        let merging = format!("{}\n", local_head(&config));
        std::fs::write(&state, &merging).expect("an operator's merge");

        let error = integrate(&checkout, &config, &relation).expect_err("a merge");

        assert!(matches!(
            error,
            ManagedSyncError::OperationInProgress { .. }
        ));
        assert_eq!(std::fs::read_to_string(&state).expect("state"), merging);
    }

    /// #896: libgit2 writes the index last in a checkout, so a lock can arrive
    /// once the remote's files are on disk, and stay. They are not changes made
    /// by hand, and the turns that follow go on beside the lock.
    #[test]
    fn a_fast_forward_that_ends_at_a_lock_reads_as_no_change() {
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            let (root, config) = fixture(mode);
            remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
            remote_commit(root.path(), "outside.md", "remote\n", "outside the Vault");
            let checkout = open_validated_repository(&config).expect("checkout");
            fetch(&checkout, &config).expect("fetch");
            let relation = graph(&checkout, &config).expect("graph");
            let lock = config.repository_path.join(".git/index.lock");
            std::fs::write(&lock, "").expect("lock the index");
            integrate(&checkout, &config, &relation).expect_err("the index cannot be written");

            for _ in 0..2 {
                let outcome = synchronize_managed_checkout(&config, &WriteLedger::new());
                assert_eq!(outcome, Ok(ManagedSyncOutcome::UpToDate), "{mode:?}");
            }
            std::fs::remove_file(&lock).expect("let go of the index");
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the next turn");

            assert_eq!(staged(&config), []);
            let remote = remote_repository(&root);
            let remote_head = remote.refname_to_id("refs/heads/master").expect("remote");
            assert_eq!(local_head(&config), remote_head, "no commit of its own");
        }
    }

    /// #896: an index left behind is not an operator's staging, and what another
    /// process staged while a turn waited is newer than what the turn remembers.
    #[test]
    fn a_fast_forward_that_waits_tells_leftovers_from_staging() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Staged.md", "committed\n", "a note");
        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push the note");
        std::fs::write(config.vault_path.join("Staged.md"), "first\n").expect("content");
        stage(&checkout, "vault/Staged.md");
        std::fs::write(config.vault_path.join("Staged.md"), "committed\n").expect("content");
        for (path, held) in [("vault/New.md", true), ("vault/Later.md", false)] {
            remote_commit(root.path(), path, "remote\n", path);
            let lock = config.repository_path.join(".git/index.lock");
            std::fs::write(&lock, "").expect("lock the index");
            let checkout = open_validated_repository(&config).expect("checkout");
            fetch(&checkout, &config).expect("fetch");
            let relation = graph(&checkout, &config).expect("graph");
            if held {
                integrate(&checkout, &config, &relation).expect_err("still locked");
            } else {
                let process = hold_index(&config, 700, |repository, index| {
                    put(repository, index, "vault/Staged.md", b"second\n");
                });
                integrate(&checkout, &config, &relation).expect("fast-forward");
                process.join().expect("the other process");
            }
        }

        assert_eq!(
            staged(&config),
            [("vault/Staged.md".to_owned(), Some("second\n".to_owned()))]
        );
    }

    /// #896: a commit made while the index is locked leaves the index behind.
    /// Once the lock is gone, the next turn brings it up, also when it takes in
    /// the remote's changes, and keeps what the operator staged.
    #[test]
    fn a_turn_that_met_a_locked_index_leaves_nothing_of_its_own_staged() {
        for (later_edit, remote_moves) in [(true, false), (false, false), (false, true)] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            for note in ["vault/Gone.md", "vault/Staged.md"] {
                commit(&checkout, note, "committed\n", note);
            }
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("push the notes");
            std::fs::write(config.vault_path.join("Staged.md"), "staged\n").expect("content");
            stage(&checkout, "vault/Staged.md");
            for note in ["Staged.md", "Home.md", "New.md"] {
                std::fs::write(config.vault_path.join(note), "worktree\n").expect("edit");
            }
            std::fs::remove_file(config.vault_path.join("Gone.md")).expect("delete note");
            let lock = config.repository_path.join(".git/index.lock");
            std::fs::write(&lock, "").expect("lock the index");
            synchronize_managed_checkout(&config, &WriteLedger::new())
                .expect_err("the index cannot be written");
            if remote_moves {
                remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");
            }
            std::fs::remove_file(&lock).expect("let go of the index");
            if later_edit {
                std::fs::write(config.vault_path.join("Home.md"), "later\n").expect("edit");
            }

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the next turn");

            assert_eq!(
                staged(&config),
                [("vault/Staged.md".to_owned(), Some("staged\n".to_owned()))]
            );
            let remote = remote_repository(&root);
            assert!(is_at_head(&remote, "vault/New.md"));
            assert!(!is_at_head(&remote, "vault/Gone.md"));
        }
    }

    /// #896: a fast-forward waits for another Git process. When that one does not
    /// let go, the checkout stays as it was: files written beside an index that
    /// is not would read as local changes.
    #[test]
    fn a_fast_forward_that_met_a_locked_index_is_finished_by_the_next_turn() {
        for mode in [ManagedSyncMode::PullOnly, ManagedSyncMode::TwoWay] {
            for held_briefly in [true, false] {
                let (root, config) = fixture(mode);
                remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
                remote_commit(root.path(), "outside.md", "remote\n", "outside the Vault");
                if held_briefly {
                    let process = hold_index(&config, 700, |_, _| {});
                    synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");
                    process.join().expect("the other process");
                } else {
                    let lock = config.repository_path.join(".git/index.lock");
                    std::fs::write(&lock, "").expect("lock the index");
                    let before = local_head(&config);
                    synchronize_managed_checkout(&config, &WriteLedger::new())
                        .expect_err("the index cannot be written");
                    let checkout = Repository::open(&config.repository_path).expect("reopen");
                    assert_eq!(checkout.statuses(None).expect("statuses").len(), 0);
                    assert_eq!(local_head(&config), before, "nothing was touched");
                    std::fs::remove_file(&lock).expect("let go of the index");
                    synchronize_managed_checkout(&config, &WriteLedger::new())
                        .unwrap_or_else(|error| panic!("{mode:?}: the next turn: {error}"));
                }

                assert_eq!(staged(&config), []);
                let remote = remote_repository(&root);
                let remote_head = remote.refname_to_id("refs/heads/master").expect("remote");
                assert_eq!(local_head(&config), remote_head, "no commit of its own");
                let checkout = Repository::open(&config.repository_path).expect("reopen");
                assert_eq!(checkout.statuses(None).expect("statuses").len(), 0);
            }
        }
    }

    /// #896: a merge waits for another Git process too, and then goes by what
    /// that one left: here a commit and something staged.
    #[test]
    fn a_merge_waits_for_another_git_process() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Mine.md", "local\n", "a commit of its own");
        remote_commit(root.path(), "vault/Home.md", "remote\n", "remote edit");
        let process = hold_index(&config, 700, |repository, index| {
            put(repository, index, "vault/Staged.md", b"staged\n");
            let head = head_tree(repository).expect("head tree");
            empty_commit(repository.workdir().expect("workdir"), &head);
        });

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync");

        process.join().expect("the other process");
        assert_eq!(
            staged(&config),
            [("vault/Staged.md".to_owned(), Some("staged\n".to_owned()))]
        );
        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "remote\n");
        assert_eq!(file_at_head(&remote, "vault/Mine.md"), "local\n");
    }

    /// #896: a lock nobody removes stops no commit from reaching the remote.
    #[test]
    fn a_commit_made_beside_a_stale_lock_is_pushed_by_the_next_turn() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("Home.md"), "local\n").expect("edit");
        std::fs::write(config.repository_path.join(".git/index.lock"), "").expect("lock");
        synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("the index cannot be written");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("the next turn");

        let remote = remote_repository(&root);
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "local\n");
    }

    /// #894: a checkout made on a disk that ignores letter case holds one entry
    /// for both spellings, so the order of removing and adding them matters.
    #[test]
    fn a_staged_rename_by_letter_case_survives_a_merge() {
        for (old, new) in [
            ("vault/Note.md", "vault/note.md"),
            ("vault/note.md", "vault/Note.md"),
        ] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            commit(&checkout, old, "note\n", "a note");
            git(
                &config.repository_path,
                &["config", "core.ignorecase", "true"],
            );
            git(&config.repository_path, &["mv", old, new]);
            // As such a disk answers: the file is there under the old name too.
            std::fs::rename(
                config.repository_path.join(new),
                config.repository_path.join(old),
            )
            .expect("old name on disk");
            remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

            let names = Repository::open(&config.repository_path)
                .expect("reopen checkout")
                .index()
                .expect("index on disk")
                .iter()
                .map(|entry| String::from_utf8(entry.path).expect("UTF-8 path"))
                .filter(|path| path.eq_ignore_ascii_case(old))
                .collect::<Vec<_>>();
            assert_eq!(names, [new]);
            assert!(is_at_head(&remote_repository(&root), old));
        }
    }

    /// #894: Git must still see an edit of the same length made in the second
    /// the note was staged, when a later turn has written the index anew.
    #[test]
    fn an_edit_right_after_staging_still_shows_after_a_turn() {
        for remote_moves in [false, true] {
            let (root, config) = fixture(ManagedSyncMode::TwoWay);
            let checkout = Repository::open(&config.repository_path).expect("checkout");
            if remote_moves {
                remote_commit(root.path(), "vault/Other.md", "remote\n", "remote note");
            }
            let home = config.vault_path.join("Home.md");
            std::fs::write(&home, "aaaa\n").expect("staged content");
            stage(&checkout, "vault/Home.md");
            std::fs::write(&home, "bbbb\n").expect("later edit");
            std::thread::sleep(std::time::Duration::from_millis(1100));

            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

            let output = std::process::Command::new("git")
                .args(["diff", "--name-only"])
                .current_dir(&config.repository_path)
                .output()
                .expect("run git");
            assert_eq!(output.stdout, b"vault/Home.md\n", "{remote_moves}");
        }
    }

    #[test]
    fn managed_sync_debug_output_never_reveals_https_credentials() {
        let (_root, mut config) = fixture(ManagedSyncMode::TwoWay);
        config.credentials = Some(ManagedHttpsCredentials {
            username: "private-user".to_string(),
            token: "private-token".to_string(),
        });

        let debug = format!("{config:?}");

        assert!(!debug.contains("private-user"));
        assert!(!debug.contains("private-token"));
    }

    #[test]
    fn credential_bearing_origin_is_rejected_without_revealing_it() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote_set_url("origin", "https://private-token@example.test/vault.git")
            .expect("tamper origin");

        let error =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("unsafe origin");

        assert_eq!(error, ManagedSyncError::Validation);
        assert!(!error.to_string().contains("private-token"));
    }

    #[test]
    fn credential_bearing_unrelated_remote_is_ignored_without_revealing_it() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote("backup", "https://private-token@example.test/vault.git")
            .expect("secondary remote");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("configured remote");

        assert_eq!(outcome, ManagedSyncOutcome::UpToDate);
        assert!(!format!("{config:?}").contains("private-token"));
    }

    #[test]
    fn a_remote_transition_that_replaces_the_vault_directory_is_rejected() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        let actor = root.path().join("actor-replaces-vault");
        let repository = Repository::clone(
            root.path()
                .join("remote.git")
                .to_str()
                .expect("remote path"),
            &actor,
        )
        .expect("actor checkout");
        std::fs::remove_file(actor.join("vault/Home.md")).expect("remove note");
        std::fs::remove_dir(actor.join("vault")).expect("remove vault directory");
        std::fs::write(actor.join("vault"), "not a directory\n").expect("replace vault");
        let mut index = repository.index().expect("index");
        index
            .remove_path(Path::new("vault/Home.md"))
            .expect("remove staged note");
        index
            .add_path(Path::new("vault"))
            .expect("stage replacement");
        index.write().expect("write index");
        let tree = repository
            .find_tree(index.write_tree().expect("tree id"))
            .expect("tree");
        let parent = repository
            .head()
            .expect("head")
            .peel_to_commit()
            .expect("commit");
        let signature = Signature::now("Test", "test@example.test").expect("signature");
        repository
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                "replace vault",
                &tree,
                &[&parent],
            )
            .expect("commit replacement");
        repository
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("push replacement");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("invalid Vault root");

        assert_eq!(error, ManagedSyncError::Validation);
    }

    #[test]
    fn missing_configured_remote_is_rejected() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote_set_url("origin", "https://example.test/not valid.git")
            .expect("tamper origin");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("malformed origin");

        assert_eq!(error, ManagedSyncError::Validation);
    }

    #[test]
    fn configured_remote_is_used_while_an_unrelated_ssh_origin_is_ignored() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote_rename("origin", "gitsync")
            .expect("rename managed remote");
        checkout
            .remote("origin", "ssh://git@example.test/operator.git")
            .expect("operator remote");
        std::fs::write(config.vault_path.join("Home.md"), "selected remote\n").expect("local edit");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: false,
            }
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(file_at_head(&remote, "vault/Home.md"), "selected remote\n");
    }

    #[test]
    fn duplicate_remotes_matching_the_configured_url_are_rejected() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote("duplicate", &config.repository_url)
            .expect("duplicate remote");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("ambiguous remote");

        assert_eq!(error, ManagedSyncError::Validation);
    }

    #[test]
    fn selected_remote_with_a_different_push_url_is_rejected() {
        let (_root, config) = fixture(ManagedSyncMode::PullOnly);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        checkout
            .remote_set_pushurl("origin", Some("ssh://git@example.test/operator.git"))
            .expect("push URL");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("unsafe push URL");

        assert_eq!(error, ManagedSyncError::Validation);
    }

    /// Closes issue #96's reopening defect 3: `commit_vault_drift` used to
    /// unconditionally reload the on-disk index from the current working
    /// tree after committing, silently discarding any content an operator
    /// had staged but not yet committed. For HEAD=A ("# Home\n" from
    /// `fixture`), operator-staged=B ("operator staged\n", staged via a
    /// manual `git add` and never committed), worktree=C ("working tree
    /// content\n", edited again after staging): the commit correctly
    /// reflects C (already-correct existing behavior — `stage_vault_drift`
    /// stages current working-tree content, not the pre-existing staged
    /// index), but B must survive in the index afterward rather than being
    /// silently replaced by C.
    ///
    /// Before the fix this failed: the final assertion saw
    /// `"working tree content\n"` in the index instead of the preserved
    /// `"operator staged\n"`. Mirrors `sync.rs`'s
    /// `local_history_preserves_staged_vault_content`, the analogous
    /// already-correct test for the Local-history path.
    #[test]
    fn two_way_commit_preserves_an_operators_staged_vault_content_distinct_from_head_and_worktree()
    {
        let (_root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");

        // Operator stages B without committing.
        std::fs::write(config.vault_path.join("Home.md"), "operator staged\n")
            .expect("staged content");
        let mut operator_index = checkout.index().expect("operator index");
        operator_index
            .add_path(Path::new("vault/Home.md"))
            .expect("stage Vault content");
        operator_index.write().expect("persist operator staging");

        // Working tree is edited again after staging, to C, distinct from
        // both HEAD (A) and the staged content (B).
        std::fs::write(config.vault_path.join("Home.md"), "working tree content\n")
            .expect("working tree edit after staging");

        let outcome =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect("two-way sync");

        assert_eq!(
            outcome,
            ManagedSyncOutcome::TwoWaySynchronized {
                committed: true,
                integrated: false,
            }
        );

        // The commit reflects the working tree, matching the already-correct
        // existing behavior for the no-staged-content case.
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(
            file_at_head(&checkout, "vault/Home.md"),
            "working tree content\n"
        );

        // The operator's staged content must survive: it must not have been
        // silently replaced by the working-tree content during the
        // post-commit index refresh.
        let staged_entry = checkout
            .index()
            .expect("index after sync")
            .get_path(Path::new("vault/Home.md"), 0)
            .expect("preserved staged entry");
        assert_eq!(
            checkout
                .find_blob(staged_entry.id)
                .expect("preserved staged blob")
                .content(),
            b"operator staged\n",
            "two-way sync must not silently discard the operator's staged Vault content"
        );
    }

    #[test]
    fn an_outside_subtree_conflict_strands_no_merge_state() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "outside.md", "local\n", "local outside change");
        remote_commit(
            root.path(),
            "outside.md",
            "remote\n",
            "remote outside change",
        );

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("outside conflict");

        assert!(matches!(error, ManagedSyncError::Conflict { .. }));
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
        assert_eq!(file_at_head(&checkout, "outside.md"), "local\n");
    }

    fn assert_no_conflict_markers(root: &Path) {
        for entry in walkdir_files(root) {
            let contents = std::fs::read(&entry).expect("read checkout file");
            let text = String::from_utf8_lossy(&contents);
            assert!(
                !text.contains("<<<<<<<") && !text.contains(">>>>>>>"),
                "conflict markers left on disk in {}",
                entry.display()
            );
        }
    }

    fn walkdir_files(root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(&directory).expect("read directory") {
                let path = entry.expect("directory entry").path();
                if path.file_name().is_some_and(|name| name == ".git") {
                    continue;
                }
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files
    }

    fn assert_checkout_is_consistent(repository: &Repository) {
        assert_eq!(repository.state(), git2::RepositoryState::Clean);
        assert!(
            !repository.path().join("MERGE_HEAD").exists(),
            "a conflict must leave no MERGE_HEAD"
        );
        assert!(
            !repository.index().expect("index").has_conflicts(),
            "the index must hold no conflict entries"
        );
        assert_no_conflict_markers(repository.workdir().expect("workdir"));
    }

    /// #323: a conflicted merge whose remote side also changed a path outside
    /// the Vault subtree used to return before resetting, stranding
    /// MERGE_HEAD, the conflicted index, and conflict markers in the note.
    #[test]
    fn a_vault_conflict_alongside_an_outside_change_leaves_nothing_behind() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let actor = root.path().join("actor-mixed");
        let repository = Repository::clone(
            root.path()
                .join("remote.git")
                .to_str()
                .expect("remote path"),
            &actor,
        )
        .expect("actor checkout");
        commit(
            &repository,
            "outside.md",
            "remote outside\n",
            "remote outside",
        );
        commit(
            &repository,
            "vault/Home.md",
            "remote change\n",
            "remote note",
        );
        commit(
            &repository,
            "vault/New.md",
            "remote new\n",
            "remote new note",
        );
        repository
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("actor push");
        std::fs::write(config.vault_path.join("Home.md"), "local change\n").expect("local edit");

        let error =
            synchronize_managed_checkout(&config, &WriteLedger::new()).expect_err("merge conflict");

        assert_eq!(
            error,
            ManagedSyncError::Conflict {
                files: vec!["vault/Home.md".to_string()]
            }
        );
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_checkout_is_consistent(&checkout);
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Home.md")).expect("note"),
            "local change\n"
        );
        assert!(
            !config.repository_path.join("outside.md").exists(),
            "the remote's outside file must not be left behind"
        );
        assert!(
            !config.vault_path.join("New.md").exists(),
            "the remote's new note must not be left behind"
        );
        assert!(
            changed_paths(&checkout).expect("status").is_empty(),
            "the checkout is back on its local commit with nothing pending"
        );
        // And the next turn is not wedged: it reports the same conflict.
        assert!(matches!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(ManagedSyncError::Conflict { .. })
        ));
    }

    /// #323: a conflict used to hard-reset the whole working tree, reverting a
    /// note an external editor saved while the turn was running.
    #[test]
    fn a_conflict_keeps_an_external_edit_the_merge_did_not_touch() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Other.md", "# Other\n", "add other note");
        commit(&checkout, "vault/Home.md", "local change\n", "local note");
        remote_commit(
            root.path(),
            "vault/Home.md",
            "remote change\n",
            "remote conflict",
        );
        fetch(&checkout, &config).expect("fetch");
        let relation = graph(&checkout, &config).expect("graph");
        // Saved by an editor between the turn's own commit and the merge.
        std::fs::write(
            config.vault_path.join("Other.md"),
            "# Other\n\nsaved in the editor mid-turn\n",
        )
        .expect("external edit");

        let error = merge_remote(&checkout, &config, &relation).expect_err("merge conflict");

        assert!(matches!(error, ManagedSyncError::Conflict { .. }));
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_checkout_is_consistent(&checkout);
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Other.md")).expect("edited note"),
            "# Other\n\nsaved in the editor mid-turn\n"
        );
        assert_eq!(
            std::fs::read_to_string(config.vault_path.join("Home.md")).expect("note"),
            "local change\n"
        );
    }

    /// Leave `config`'s checkout mid-merge with a conflict in `vault/Home.md`,
    /// the way an operator's own `git merge` does.
    fn strand_a_conflicted_merge(root: &Path, config: &ManagedSyncConfig) -> git2::Oid {
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        commit(&checkout, "vault/Home.md", "local change\n", "local note");
        remote_commit(root, "vault/Home.md", "remote change\n", "remote conflict");
        fetch(&checkout, config).expect("fetch");
        let relation = graph(&checkout, config).expect("graph");
        let remote = checkout
            .find_annotated_commit(relation.remote_oid)
            .expect("remote commit");
        checkout.merge(&[&remote], None, None).expect("merge");
        assert_eq!(checkout.state(), git2::RepositoryState::Merge);
        assert!(
            std::fs::read_to_string(config.vault_path.join("Home.md"))
                .expect("note")
                .contains("<<<<<<<"),
            "fixture must leave markers on disk"
        );
        checkout
            .head()
            .expect("head")
            .target()
            .expect("head commit")
    }

    /// #323: a checkout left mid-merge used to pass validation, so the next
    /// commit turn committed the conflict markers as ordinary drift (dropping
    /// the merge's second parent) and the sync after it pushed them.
    #[test]
    fn a_checkout_left_mid_merge_is_refused_rather_than_committed_or_pushed() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        let before = strand_a_conflicted_merge(root.path(), &config);
        let remote_before = Repository::open_bare(root.path().join("remote.git"))
            .expect("remote")
            .head()
            .expect("remote head")
            .target();

        let expected = ManagedSyncError::OperationInProgress {
            files: vec!["vault/Home.md".to_string()],
        };
        assert_eq!(
            commit_managed_checkout(&config, &WriteLedger::new()),
            Err(expected.clone())
        );
        assert_eq!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(expected)
        );

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(checkout.head().expect("head").target(), Some(before));
        assert_eq!(
            checkout.state(),
            git2::RepositoryState::Merge,
            "the operator's evidence is left exactly as found"
        );
        let remote = Repository::open_bare(root.path().join("remote.git")).expect("remote");
        assert_eq!(remote.head().expect("remote head").target(), remote_before);
        assert!(!file_at_head(&remote, "vault/Home.md").contains("<<<<<<<"));
    }

    #[test]
    fn a_pull_only_checkout_left_mid_merge_is_refused() {
        let (root, mut config) = fixture(ManagedSyncMode::TwoWay);
        strand_a_conflicted_merge(root.path(), &config);
        config.mode = ManagedSyncMode::PullOnly;

        assert!(matches!(
            synchronize_managed_checkout(&config, &WriteLedger::new()),
            Err(ManagedSyncError::OperationInProgress { .. })
        ));
    }

    /// #323: libgit2 discards a server-side per-ref rejection unless a
    /// `push_update_reference` callback is installed, so a protected branch
    /// or a refusing hook read as a successful sync forever. The local
    /// transport reports a ref it cannot lock the same way a remote
    /// receive-pack reports a hook's refusal.
    #[test]
    fn a_push_the_remote_refuses_to_apply_fails_the_turn() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        std::fs::write(config.vault_path.join("Home.md"), "never lands\n").expect("local edit");
        let remote_git = root.path().join("remote.git");
        let remote_before = Repository::open_bare(&remote_git)
            .expect("remote")
            .head()
            .expect("remote head")
            .target();
        std::fs::write(remote_git.join("refs/heads/master.lock"), "held\n")
            .expect("hold the remote branch lock");

        let error = synchronize_managed_checkout(&config, &WriteLedger::new())
            .expect_err("a refused push is not a sync");

        let ManagedSyncError::PushRejected { reason } = &error else {
            panic!("expected a push rejection, got {error:?}");
        };
        assert!(!reason.is_empty());
        let remote = Repository::open_bare(&remote_git).expect("remote");
        assert_eq!(remote.head().expect("remote head").target(), remote_before);
    }

    #[test]
    fn a_push_rejection_reason_is_one_short_printable_line() {
        assert_eq!(
            push_rejection_reason("pre-receive hook\ndeclined\u{1b}[31m"),
            "pre-receive hook declined [31m"
        );
        assert_eq!(push_rejection_reason(" \n "), "no reason given");
        let long = push_rejection_reason(&"x".repeat(500));
        assert_eq!(long.chars().count(), 201);
        assert!(long.ends_with('…'));
    }

    fn recovery_vault_id() -> VaultId {
        "00000000-0000-4000-8000-0000000000aa"
            .parse()
            .expect("test Vault ID")
    }

    /// Put `config`'s checkout into the state a conflicting sync leaves: the
    /// local and remote sides both changed `vault/Home.md`, nothing was
    /// merged, and the local commit is the checkout's head.
    fn conflicted(root: &Path, config: &ManagedSyncConfig) {
        conflicted_as(root, config, "remote side");
    }

    fn conflicted_as(root: &Path, config: &ManagedSyncConfig, label: &str) {
        remote_commit(root, "vault/Home.md", "remote change\n", label);
        std::fs::write(config.vault_path.join("Home.md"), "local change\n").expect("local edit");
        let error =
            synchronize_managed_checkout(config, &WriteLedger::new()).expect_err("merge conflict");
        assert!(matches!(error, ManagedSyncError::Conflict { .. }));
    }

    fn remote_ref(root: &Path, reference: &str) -> Option<git2::Oid> {
        Repository::open_bare(root.join("remote.git"))
            .expect("remote")
            .refname_to_id(reference)
            .ok()
    }

    fn local_head(config: &ManagedSyncConfig) -> git2::Oid {
        Repository::open(&config.repository_path)
            .expect("checkout")
            .refname_to_id("refs/heads/master")
            .expect("local branch")
    }

    const RECOVERY_REF: &str =
        "refs/heads/hatchdoor-recovery/master/00000000-0000-4000-8000-0000000000aa";

    #[test]
    fn a_recovery_branch_is_named_by_configured_branch_and_vault_id() {
        assert_eq!(
            recovery_branch_name("main", recovery_vault_id()),
            "hatchdoor-recovery/main/00000000-0000-4000-8000-0000000000aa"
        );
    }

    #[test]
    fn publishing_puts_the_local_head_on_the_recovery_branch_and_leaves_the_configured_branch_alone()
     {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        conflicted(root.path(), &config);
        let remote_master = remote_ref(root.path(), "refs/heads/master").expect("remote master");

        let published =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect("publish");

        assert_eq!(
            published.branch,
            "hatchdoor-recovery/master/00000000-0000-4000-8000-0000000000aa"
        );
        assert_eq!(published.published_commit, local_head(&config).to_string());
        assert_eq!(
            published.conflicting_commit,
            Some(remote_master.to_string()),
            "the remote side of the conflict is the configured branch's fetched tip"
        );
        assert_eq!(
            remote_ref(root.path(), RECOVERY_REF),
            Some(local_head(&config))
        );
        assert_eq!(
            remote_ref(root.path(), "refs/heads/master"),
            Some(remote_master),
            "the configured branch on the remote is untouched"
        );
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Home.md"), "local change\n");
        assert_eq!(checkout.state(), git2::RepositoryState::Clean);
    }

    #[test]
    fn publishing_again_commits_pending_saves_and_fast_forwards_the_same_branch() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        conflicted(root.path(), &config);
        let first =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect("first publish");
        std::fs::write(config.vault_path.join("Later.md"), "later save\n").expect("later save");

        let second =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect("second publish");

        assert_eq!(first.branch, second.branch);
        assert_ne!(first.published_commit, second.published_commit);
        let head = local_head(&config);
        assert_eq!(second.published_commit, head.to_string());
        assert_eq!(remote_ref(root.path(), RECOVERY_REF), Some(head));
        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Later.md"), "later save\n");
        assert!(
            checkout
                .graph_descendant_of(head, first.published_commit.parse().expect("oid"))
                .expect("graph"),
            "the second publish extends the first"
        );
    }

    #[test]
    fn a_recovery_branch_someone_added_to_is_refused_and_left_as_it_is() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        conflicted(root.path(), &config);
        publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
            .expect("first publish");

        // Someone starts resolving on the recovery branch itself.
        let actor_path = root.path().join("actor-on-recovery");
        let actor = Repository::clone(
            root.path()
                .join("remote.git")
                .to_str()
                .expect("remote path"),
            &actor_path,
        )
        .expect("actor checkout");
        let recovery = actor
            .refname_to_id(
                "refs/remotes/origin/hatchdoor-recovery/master/00000000-0000-4000-8000-0000000000aa",
            )
            .expect("recovery branch fetched");
        actor
            .branch("work", &actor.find_commit(recovery).expect("commit"), false)
            .expect("branch");
        actor.set_head("refs/heads/work").expect("switch");
        actor
            .checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
            .expect("checkout");
        commit(&actor, "vault/Home.md", "half resolved\n", "resolving");
        actor
            .find_remote("origin")
            .expect("origin")
            .push(
                &[
                    "refs/heads/work:refs/heads/hatchdoor-recovery/master/00000000-0000-4000-8000-0000000000aa",
                ],
                None,
            )
            .expect("actor push");
        let theirs = remote_ref(root.path(), RECOVERY_REF).expect("recovery tip");

        std::fs::write(config.vault_path.join("Later.md"), "later save\n").expect("later save");
        let error =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect_err("diverged");

        assert_eq!(error, ManagedSyncError::RecoveryDiverged);
        assert_eq!(remote_ref(root.path(), RECOVERY_REF), Some(theirs));
    }

    #[test]
    fn once_the_configured_branch_holds_the_resolution_the_next_sync_succeeds_and_the_branch_stays()
    {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        conflicted(root.path(), &config);
        publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
            .expect("publish");

        // Resolve on the Git host: merge the recovery branch into master.
        let actor_path = root.path().join("actor-resolving");
        let actor = Repository::clone(
            root.path()
                .join("remote.git")
                .to_str()
                .expect("remote path"),
            &actor_path,
        )
        .expect("actor checkout");
        let ours = actor.refname_to_id("refs/heads/master").expect("master");
        let theirs = actor
            .refname_to_id(
                "refs/remotes/origin/hatchdoor-recovery/master/00000000-0000-4000-8000-0000000000aa",
            )
            .expect("recovery branch");
        std::fs::write(actor_path.join("vault/Home.md"), "resolved\n").expect("resolve");
        let mut index = actor.index().expect("index");
        index.add_path(Path::new("vault/Home.md")).expect("stage");
        index.write().expect("write index");
        let tree = actor
            .find_tree(index.write_tree().expect("tree"))
            .expect("tree");
        let signature = Signature::now("Resolver", "resolver@example.test").expect("signature");
        actor
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                "Merge recovery branch",
                &tree,
                &[
                    &actor.find_commit(ours).expect("ours"),
                    &actor.find_commit(theirs).expect("theirs"),
                ],
            )
            .expect("merge commit");
        actor
            .find_remote("origin")
            .expect("origin")
            .push(&["refs/heads/master:refs/heads/master"], None)
            .expect("push resolution");
        // A save made after publishing, on a note the resolution did not touch.
        std::fs::write(config.vault_path.join("Later.md"), "later save\n").expect("later save");

        synchronize_managed_checkout(&config, &WriteLedger::new()).expect("sync resumes");

        let checkout = Repository::open(&config.repository_path).expect("checkout");
        assert_eq!(file_at_head(&checkout, "vault/Home.md"), "resolved\n");
        assert_eq!(file_at_head(&checkout, "vault/Later.md"), "later save\n");
        assert_eq!(
            remote_ref(root.path(), "refs/heads/master"),
            Some(local_head(&config))
        );
        assert_eq!(
            remote_ref(root.path(), RECOVERY_REF),
            Some(theirs),
            "Hatchdoor never deletes or moves the recovery branch on its own"
        );

        // The next conflict publishes to the same branch as a fast-forward.
        conflicted_as(root.path(), &config, "second remote side");
        publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
            .expect("a later conflict reuses the branch");
        assert_eq!(
            remote_ref(root.path(), RECOVERY_REF),
            Some(local_head(&config))
        );
    }

    #[test]
    fn a_recovery_branch_the_remote_refuses_reports_its_reason_and_lands_nothing() {
        let (root, config) = fixture(ManagedSyncMode::TwoWay);
        conflicted(root.path(), &config);
        let refs = root
            .path()
            .join("remote.git/refs/heads/hatchdoor-recovery/master");
        std::fs::create_dir_all(&refs).expect("recovery ref directory");
        std::fs::write(
            refs.join("00000000-0000-4000-8000-0000000000aa.lock"),
            "held\n",
        )
        .expect("hold the recovery branch lock");
        let remote_master = remote_ref(root.path(), "refs/heads/master");

        let error =
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new())
                .expect_err("a refused branch is not published");

        let ManagedSyncError::RecoveryRejected { reason } = &error else {
            panic!("expected a recovery rejection, got {error:?}");
        };
        assert!(!reason.is_empty());
        assert_eq!(remote_ref(root.path(), RECOVERY_REF), None);
        assert_eq!(remote_ref(root.path(), "refs/heads/master"), remote_master);
    }

    #[test]
    fn a_pull_only_checkout_never_publishes() {
        let (root, config) = fixture(ManagedSyncMode::PullOnly);
        assert_eq!(
            publish_recovery_branch(&config, false, recovery_vault_id(), &WriteLedger::new()),
            Err(ManagedSyncError::Validation)
        );
        assert_eq!(remote_ref(root.path(), RECOVERY_REF), None);
    }
}
