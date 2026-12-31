use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Path, PathBuf};

use git2::{Repository, Signature};

use super::changes::{LeftOut, stage_vault_drift};
use super::config::{GitConfig, GitMode};
use super::managed_task::ManagedGitOutcome;
use super::message::WriteLedger;
use crate::vault_work::{VaultWorkError, VaultWorkErrorDetail};

/// Result of the local commit phase: whether a new commit was created, and
/// the changes inside the Vault it left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    pub committed: bool,
    pub left_out: LeftOut,
}

/// All errors are non-fatal to the server; they are recorded and surfaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// Startup validation failed (not a repo, wrong branch, missing remote, etc.).
    Validation(String),
    /// A merge produced conflicts; the local commit was kept and not pushed.
    Conflict { files: Vec<String> },
    /// A remote-integrating merge was needed but the working tree has
    /// uncommitted manual edits to tracked files outside the write batch.
    /// Refused rather than force-overwriting them (silent data loss).
    DirtyWorkingTree { files: Vec<String> },
    /// The repository is in an operation Hatchdoor cannot prove it owns.
    /// The index, working tree, and operation metadata are deliberately left
    /// untouched for the operator to inspect and recover manually.
    ManualRecovery { state: String, reason: String },
    /// Network / auth / push failure. Retried on the next batch.
    Remote(String),
    /// Any other libgit2 failure.
    Other(String),
    /// Everything else was committed; these files inside the Vault were left
    /// out because their names are not valid UTF-8 (#638).
    UnsupportedFileNames { files: Vec<String> },
    /// Everything else was committed; these files and folders inside the Vault
    /// could not be opened, and stay as they were last committed (#969).
    Unreadable { files: Vec<String> },
    /// Everything else was committed; these folders inside the Vault were left
    /// out because Git treats each as a repository of its own (#969).
    NestedRepository { folders: Vec<String> },
    /// The Vault's registered repository folder holds no Git repository,
    /// so nothing was committed anywhere (#678).
    RepositoryMissing(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GitError::Validation(m) => write!(f, "git validation failed: {m}"),
            GitError::Conflict { files } => {
                write!(f, "git merge conflict (not pushed): {}", files.join(", "))
            }
            GitError::DirtyWorkingTree { files } => write!(
                f,
                "git refusing to overwrite uncommitted manual edits: {}",
                files.join(", ")
            ),
            GitError::ManualRecovery { state, reason } => write!(
                f,
                "git repository is in {state} state and requires manual recovery: {reason}"
            ),
            GitError::Remote(m) => write!(f, "git remote error: {m}"),
            GitError::Other(m) => write!(f, "git error: {m}"),
            GitError::UnsupportedFileNames { files } => {
                f.write_str(&super::undecodable_message(files))
            }
            GitError::Unreadable { files } => f.write_str(&super::unreadable_message(files)),
            GitError::NestedRepository { folders } => {
                f.write_str(&super::nested_repository_message(folders))
            }
            GitError::RepositoryMissing(m) => write!(f, "git repository missing: {m}"),
        }
    }
}

impl From<git2::Error> for GitError {
    fn from(e: git2::Error) -> Self {
        GitError::Other(e.message().to_string())
    }
}

fn signature(config: &GitConfig) -> Result<Signature<'_>, GitError> {
    Signature::now(&config.author_name, &config.author_email).map_err(GitError::from)
}

/// Startup validation: vault is a repo whose root is the vault, HEAD is on the
/// configured branch, and the configured remote exists.
pub fn validate_repo(config: &GitConfig) -> Result<(), GitError> {
    let repo = Repository::open(&config.vault_path).map_err(|e| {
        GitError::Validation(format!("cannot open vault as git repo: {}", e.message()))
    })?;

    let workdir = repo
        .workdir()
        .ok_or_else(|| GitError::Validation("repository is bare".to_string()))?;
    if !same_path(workdir, &config.vault_path) {
        return Err(GitError::Validation(format!(
            "vault path {} is not the repository root {}",
            config.vault_path.display(),
            workdir.display()
        )));
    }

    let head = repo
        .head()
        .map_err(|e| GitError::Validation(format!("cannot read HEAD: {}", e.message())))?;
    if !head.is_branch() {
        return Err(GitError::Validation("HEAD is detached".to_string()));
    }
    let head_name = head.shorthand().map_err(|e| {
        GitError::Validation(format!("cannot read HEAD branch name: {}", e.message()))
    })?;
    if head_name != config.branch {
        return Err(GitError::Validation(format!(
            "HEAD is on '{}', expected configured branch '{}'",
            head_name, config.branch
        )));
    }

    repo.find_remote(&config.remote).map_err(|e| {
        GitError::Validation(format!(
            "remote '{}' not found: {}",
            config.remote,
            e.message()
        ))
    })?;

    Ok(())
}

/// Open the repository whose root is `config.repository_path`, and no other.
/// It never searches upward: a Vault whose own `.git` is gone would otherwise
/// find whatever repository encloses it, such as a home folder kept in a
/// dotfiles repository, and commit its notes there (#678). An absent
/// repository is `RepositoryMissing`; a bare one, or a registered folder
/// that is not the repository's root, fails validation.
fn open_local_repo(config: &GitConfig) -> Result<Repository, GitError> {
    let repo = Repository::open_ext(
        &config.repository_path,
        git2::RepositoryOpenFlags::NO_SEARCH,
        std::iter::empty::<&std::ffi::OsStr>(),
    )
    .map_err(|error| {
        // Whoever owns the Vault reads the answer, and an owner who is no
        // admin is not told where on the server it is. The log is the
        // operator's.
        tracing::warn!(
            repository = %config.repository_path.display(),
            error = error.message(),
            "could not open the Git repository of a Vault"
        );
        let detail = "no Git repository in the Vault's folder".to_string();
        if error.code() == git2::ErrorCode::NotFound {
            GitError::RepositoryMissing(detail)
        } else {
            GitError::Validation(detail)
        }
    })?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| GitError::Validation("repository is bare".to_string()))?;
    if !same_path(workdir, &config.repository_path) {
        tracing::warn!(
            folder = %config.repository_path.display(),
            root = %workdir.display(),
            "the repository folder of a Vault is not the root of its repository"
        );
        return Err(GitError::Validation(
            "the Vault's folder is not the root of its Git repository".to_string(),
        ));
    }
    Ok(repo)
}

/// Local mode needs only the Vault's own non-bare repository, containing the
/// vault. Branch and remote checks are deliberately remote-only: local history
/// follows whatever branch the operator has checked out.
pub fn validate_local_repo(config: &GitConfig) -> Result<(), GitError> {
    // `open_local_repo` has proven the repository's root is this folder.
    open_local_repo(config)?;
    let vault_path = config.vault_path.canonicalize().map_err(|error| {
        GitError::Validation(format!(
            "cannot canonicalize Vault path {}: {error}",
            config.vault_path.display()
        ))
    })?;
    let workdir = config.repository_path.canonicalize().map_err(|error| {
        GitError::Validation(format!("cannot canonicalize repository root: {error}"))
    })?;
    if !vault_path.starts_with(&workdir) {
        return Err(GitError::Validation(format!(
            "vault path {} is not contained by repository root {}",
            vault_path.display(),
            workdir.display()
        )));
    }
    Ok(())
}

/// Run one local-history Git turn for an `ExistingGit` Vault in
/// `VaultGitMode::LocalHistory`: validate the enclosing checkout, then commit
/// whatever Vault-subtree drift has accumulated since the last turn. Never
/// contacts a remote, regardless of what the enclosing checkout's `origin`
/// might be — this is `dispatch_git_turn_with`'s counterpart to
/// `run_managed_git_turn` for that source/mode combination, the concrete
/// blocking `git2` operation `VaultWorkKind::Git` executes. Must run from
/// `spawn_blocking`.
///
/// Builds its own `GitMode::Local` [`GitConfig`]: `remote`, `branch`,
/// `username`, and `token` are placeholders that `validate_local_repo` and
/// `commit_local` never read for that mode (see their doc comments), so a
/// caller here needs only the Vault's registered repository folder, its
/// resolved path and commit identity, not the full settings-derived `GitConfig` the retired single-Vault lane
/// built from `HATCHDOOR_GIT_*` configuration.
///
/// `ledger` is the Vault's pending batch of write records (issue #249): the
/// batch names this commit, and goes back to the ledger untouched when the
/// turn finds nothing to commit.
///
/// Unlike the Two-way graph, this turn runs without the Vault's mutation
/// lock, which leaves a narrow window between taking the batch and
/// `commit_local` staging the working tree. A write landing inside it has its
/// content committed by this turn while its summary waits for the next one,
/// so that line arrives one commit late, and so does its origin: this commit
/// reads the write's file as an `unknown` origin (ADR-49). Deliberately not closed by taking
/// the mutation lock: this turn commits already-settled drift and must not
/// park foreground writes behind itself (ADR-18). A late line is the cheaper
/// cost, and it is why `WriteLedger::restore` puts a batch back ahead of
/// anything recorded since rather than overwriting it.
pub fn run_local_history_git_turn(
    repository_path: PathBuf,
    vault_path: PathBuf,
    author_name: String,
    author_email: String,
    ledger: &WriteLedger,
) -> Result<ManagedGitOutcome, VaultWorkError> {
    let config = GitConfig {
        repository_path,
        vault_path,
        mode: GitMode::Local,
        remote: String::new(),
        branch: String::new(),
        username: String::new(),
        token: String::new(),
        debounce_seconds: 0,
        author_name,
        author_email,
    };
    validate_local_repo(&config).map_err(classify_local_history_error)?;
    let mut left_out = LeftOut::default();
    let committed = ledger
        .commit_batch(|batch| {
            commit_local(&config, &[], |changed| {
                batch.message(&config.vault_path, changed)
            })
            .map(|outcome| {
                left_out = outcome.left_out;
                outcome.committed
            })
        })
        .map_err(classify_local_history_error)?;
    report_left_out(&left_out).map_err(classify_local_history_error)?;
    Ok(if committed {
        ManagedGitOutcome::Synchronized
    } else {
        ManagedGitOutcome::UpToDate
    })
}

/// Report what a commit left out, once the rest is committed. A turn has one
/// error, so the kinds take turns. Local history has no size limit, as nothing
/// it commits is ever downloaded.
fn report_left_out(left_out: &LeftOut) -> Result<(), GitError> {
    if !left_out.unreadable.is_empty() {
        Err(GitError::Unreadable {
            files: super::escaped_paths(&left_out.unreadable),
        })
    } else if !left_out.repositories.is_empty() {
        Err(GitError::NestedRepository {
            folders: super::escaped_paths(&left_out.repositories),
        })
    } else if !left_out.undecodable.is_empty() {
        Err(GitError::UnsupportedFileNames {
            files: super::escaped_paths(&left_out.undecodable),
        })
    } else {
        Ok(())
    }
}

/// Classify a [`GitError`] from [`run_local_history_git_turn`] into a
/// redacted [`VaultWorkError`], keeping the transient/non-transient split
/// the retired single-Vault task used (#185): `Remote`/`Other` are worth an
/// automatic retry, everything else needs a human or the enclosing
/// checkout's state to change first.
///
/// Only `Validation`, `RepositoryMissing`, `ManualRecovery` and `Other` are
/// actually reachable from this function's callee pair. `RepositoryMissing`
/// means the Vault's registered repository folder has no `.git` (#678); it
/// needs a person to restore the repository, so it is not retried. `ManualRecovery` comes from
/// `commit_local` refusing a checkout left mid-merge or with a conflicted
/// index (#323). #185 deleted the fetch/integrate/push half of this module,
/// and with it the merge-marker recovery `commit_local` used to run, so
/// `Conflict`, `DirtyWorkingTree`, and `Remote` have no producer left on
/// this path. All three keep an arm rather than being dropped: `GitError` is the shared error of a module `init_local_repo` and
/// `validate_repo` also raise, and its variants are not this function's to
/// narrow.
///
/// The client-facing message is fixed per code, never `error.to_string()`:
/// `GitError`'s strings carry absolute host paths (the Vault path, the
/// repository root, libgit2's own "could not find repository at '…'"), and
/// this message reaches every client through the Vault's status (#323). The
/// full error goes to the operator's log instead.
fn classify_local_history_error(error: GitError) -> VaultWorkError {
    let (code, message) = match &error {
        GitError::Validation(_) => (
            "existing_git_local_history_validation_failed",
            "this Vault's Git checkout failed validation",
        ),
        GitError::RepositoryMissing(_) => (
            "existing_git_local_history_repository_missing",
            "this Vault's Git repository is missing, so nothing was committed",
        ),
        GitError::Conflict { .. } => (
            "existing_git_local_history_conflict",
            "this Vault's Git checkout has a merge conflict",
        ),
        GitError::DirtyWorkingTree { .. } => (
            "existing_git_local_history_dirty_working_tree",
            "this Vault's Git checkout has uncommitted edits Hatchdoor will not overwrite",
        ),
        GitError::ManualRecovery { .. } => (
            "existing_git_local_history_manual_recovery_required",
            "this Vault's Git checkout is part-way through an operation that needs manual recovery",
        ),
        GitError::Remote(_) => (
            "existing_git_local_history_remote_unexpected",
            "a Local history turn unexpectedly reached a Git remote",
        ),
        GitError::Other(_) => (
            "existing_git_local_history_git_error",
            "Git could not record this Vault's local history",
        ),
        GitError::UnsupportedFileNames { files } => {
            return left_out_error(
                "existing_git_local_history_unsupported_file_names",
                &error,
                files,
            );
        }
        GitError::Unreadable { files } => {
            return left_out_error("existing_git_local_history_unreadable_files", &error, files);
        }
        GitError::NestedRepository { folders } => {
            return left_out_error(
                "existing_git_local_history_nested_repository",
                &error,
                folders,
            );
        }
    };
    tracing::warn!(code, %error, "Local history Git turn failed");
    let retryable = matches!(error, GitError::Remote(_) | GitError::Other(_));
    VaultWorkError::new(code, message, retryable)
}

/// A turn that committed everything but `files`. They are repository-relative
/// names, never host paths, so they may reach the status in full.
fn left_out_error(code: &str, error: &GitError, files: &[String]) -> VaultWorkError {
    tracing::warn!(%error, "Local history Git turn left files out");
    VaultWorkError::new(code, error.to_string(), false)
        .with_detail(VaultWorkErrorDetail::AffectedPaths(files.to_vec()))
}

/// Initialise a vault for explicitly-confirmed local versioning. The ignore
/// entries keep Hatchdoor's disposable cache database and durable settings
/// file out of the user's Markdown history — derived from the *actual
/// configured paths*, not a hardcoded guess, and only when those paths live
/// inside the vault. Appends to an existing `.gitignore` rather than skipping
/// it, so a vault that already has one still gets the generated files excluded
/// without hiding adjacent user content (issue #61).
pub fn init_local_repo(
    config: &GitConfig,
    cache_db_path: &Path,
    settings_file_path: &Path,
) -> Result<(), GitError> {
    let git_path = config.vault_path.join(".git");
    if git_path.exists() {
        return Err(GitError::Validation(format!(
            "cannot initialize local versioning because '{}' already exists",
            git_path.display()
        )));
    }
    let ignore_path = config.vault_path.join(".gitignore");
    let prior_ignore = match std::fs::read(&ignore_path) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(GitError::Other(format!(
                "cannot read existing .gitignore before local initialization: {error}"
            )));
        }
    };
    let repo = Repository::init(&config.vault_path)?;
    drop(repo);
    let initialized = (|| {
        ensure_gitignore_entries(&config.vault_path, cache_db_path, settings_file_path)
            .map_err(|error| GitError::Other(format!("cannot write .gitignore: {error}")))?;
        // The repository was just created in the Vault folder, so that is
        // the one to validate, whatever `repository_path` says.
        validate_local_repo(&GitConfig {
            repository_path: config.vault_path.clone(),
            ..config.clone()
        })
    })();
    if let Err(error) = initialized {
        let ignore_restore = match prior_ignore {
            Some(contents) => std::fs::write(&ignore_path, contents),
            None => match std::fs::remove_file(&ignore_path) {
                Ok(()) => Ok(()),
                Err(remove_error) if remove_error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(remove_error) => Err(remove_error),
            },
        };
        let git_restore = std::fs::remove_dir_all(&git_path);
        if let Err(restore_error) = ignore_restore.and(git_restore) {
            return Err(GitError::Other(format!(
                "local versioning setup failed ({error}) and cleanup was incomplete: {restore_error}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn ensure_gitignore_entries(
    vault_path: &Path,
    cache_db_path: &Path,
    settings_file_path: &Path,
) -> Result<(), String> {
    let mut entries = Vec::new();
    if let Some(entry) = vault_relative_ignore_entry(vault_path, cache_db_path, false) {
        entries.push(entry);
    }
    if let Some(entry) = vault_relative_ignore_entry(vault_path, settings_file_path, false) {
        entries.push(entry);
    }
    if entries.is_empty() {
        return Ok(());
    }

    let ignore_path = vault_path.join(".gitignore");
    let existing = std::fs::read_to_string(&ignore_path).unwrap_or_default();
    let existing_lines: std::collections::HashSet<&str> = existing.lines().collect();
    let missing: Vec<&String> = entries
        .iter()
        .filter(|entry| !existing_lines.contains(entry.as_str()))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    for entry in missing {
        updated.push_str(entry);
        updated.push('\n');
    }
    std::fs::write(&ignore_path, updated).map_err(|error| error.to_string())
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// A gitignore-style entry for `target` relative to `vault_path`, or `None`
/// when `target` does not live inside the vault (nothing to ignore: the file
/// is already outside the repository).
fn vault_relative_ignore_entry(
    vault_path: &Path,
    target: &Path,
    trailing_slash: bool,
) -> Option<String> {
    let vault_abs = absolutize(vault_path);
    let target_abs = absolutize(target);
    let relative = target_abs.strip_prefix(&vault_abs).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let mut pattern = relative
        .components()
        .map(|component| escape_gitignore_component(&component.as_os_str().to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/");
    if trailing_slash {
        pattern.push('/');
    }
    Some(pattern)
}

/// Quote one filesystem component for use in a Git ignore pattern. A generated
/// cache/settings filename is data, never an operator-supplied glob: escaping
/// every Git pattern metacharacter keeps the entry exact even when a configured
/// location happens to contain a wildcard, bracket, negation, comment, or
/// backslash. Separators are added only after components are escaped.
fn escape_gitignore_component(component: &str) -> String {
    let mut escaped = String::with_capacity(component.len());
    for character in component.chars() {
        if matches!(character, '*' | '?' | '[' | ']' | '!' | '#' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// True when the working tree has uncommitted drift (new, modified, or
/// deleted files, tracked or not — anything `.gitignore` does not already
/// exclude). Used at startup so turning versioning on for a vault with
/// existing edits commits that drift immediately, in both local and remote
/// mode, rather than waiting for the next write (issue #56).
pub fn has_uncommitted_changes(config: &GitConfig) -> Result<bool, GitError> {
    let repo = open_local_repo(config)?;
    let mut opts = git2::StatusOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true);
    let statuses = repo.statuses(Some(&mut opts))?;
    let vault_relative = vault_relative_path(&repo, config)?;
    Ok(statuses
        .iter()
        .any(|entry| super::status_bytes_in_vault(entry.path_bytes(), &vault_relative)))
}

fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Stage only the Vault subtree and commit if it differs from HEAD, in the
/// repository at `config.repository_path` and no other. It never
/// contacts a remote, so callers hold the vault-write lock across this.
/// Returns whether a commit was made.
///
/// `paths` (the current write batch) is retained for the commit message, but
/// staging covers all detected Vault-subtree drift, not merely the batch — see
/// `commit_working_tree`.
///
/// `message` names the commit once the Vault's drift is staged. It receives
/// the staged paths, relative to the Vault root, so a message built from a
/// write batch can tell which of them the batch accounts for (ADR-49).
pub fn commit_local(
    config: &GitConfig,
    paths: &[PathBuf],
    message: impl FnOnce(&[PathBuf]) -> String,
) -> Result<CommitOutcome, GitError> {
    let _ = paths;
    let repo = open_local_repo(config)?;
    commit_working_tree(&repo, config, message)
}

/// Stage all Vault-subtree drift from an in-memory index seeded at HEAD
/// and commit if it differs. Afterwards, bring only the committed paths in the
/// on-disk index up to the new HEAD; what an operator staged, inside the Vault
/// or outside it, stays staged and is never swept into Local history.
fn commit_working_tree(
    repo: &Repository,
    config: &GitConfig,
    message: impl FnOnce(&[PathBuf]) -> String,
) -> Result<CommitOutcome, GitError> {
    catch_up_index(repo)?;
    reject_unfinished_operation(repo)?;
    let mut index = repo.index()?;
    let head_commit = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
    let vault_relative = vault_relative_path(repo, config)?;
    let parent_tree = head_commit
        .as_ref()
        .map(|parent| parent.tree())
        .transpose()?;
    let marked = seed_index(&mut index, parent_tree.as_ref())?;
    let (changed, left_out) = stage_vault_drift(repo, &mut index, &vault_relative, &marked, false)?;
    let tree_oid = index.write_tree_to(repo)?;
    let tree = repo.find_tree(tree_oid)?;

    if parent_tree
        .as_ref()
        .is_some_and(|tree| tree.id() == tree_oid)
    {
        // nothing staged differs from HEAD
        return Ok(CommitOutcome {
            committed: false,
            left_out,
        });
    }
    note_index_base(repo, parent_tree.as_ref());
    if let Some(parent) = head_commit {
        let sig = signature(config)?;
        repo.commit(
            Some("HEAD"),
            &sig,
            &sig,
            &message(&changed),
            &tree,
            &[&parent],
        )?;
    } else {
        let sig = signature(config)?;
        repo.commit(Some("HEAD"), &sig, &sig, &message(&changed), &tree, &[])?;
    }
    // `commit` advances HEAD but does not update the index.
    refresh_index(repo, &mut index, parent_tree.as_ref(), &tree)?;
    Ok(CommitOutcome {
        committed: true,
        left_out,
    })
}

/// Fill `index` from `HEAD`'s tree, or empty it when there is none, to build a
/// commit in. Returns the paths marked `skip-worktree`, read afresh from the
/// index on disk, which a turn must not stage: a sparse checkout took them off
/// the disk, or their owner keeps edits there that are not for committing.
/// libgit2 reports the missing ones as deleted all the same (#893). The marks
/// are carried over, so a status read from this index still passes over an
/// edited one.
pub(super) fn seed_index(
    index: &mut git2::Index,
    head: Option<&git2::Tree<'_>>,
) -> Result<BTreeSet<PathBuf>, git2::Error> {
    index.read(true)?;
    let marked = skip_worktree_paths(index);
    match head {
        Some(tree) => index.read_tree(tree)?,
        None => index.clear()?,
    }
    restore_skip_worktree(index, &marked)?;
    Ok(marked)
}

/// Whether `entry` carries Git's `skip-worktree` flag.
pub(super) fn is_skip_worktree(entry: &git2::IndexEntry) -> bool {
    entry.flags_extended & SKIP_WORKTREE != 0
}

pub(super) const SKIP_WORKTREE: u16 = git2::IndexEntryExtendedFlag::SKIP_WORKTREE.bits();
const INTENT_TO_ADD: u16 = git2::IndexEntryExtendedFlag::INTENT_TO_ADD.bits();

pub(super) fn skip_worktree_paths(index: &git2::Index) -> BTreeSet<PathBuf> {
    index
        .iter()
        .filter(is_skip_worktree)
        .map(|entry| super::path_from_bytes(&entry.path).to_path_buf())
        .collect()
}

/// Put the `skip-worktree` flag back on the entries of `paths` that `index`
/// holds. Reading a tree into an index clears it from every entry.
pub(super) fn restore_skip_worktree(
    index: &mut git2::Index,
    paths: &BTreeSet<PathBuf>,
) -> Result<(), git2::Error> {
    if !paths.is_empty() {
        super::accept_missing_contents();
    }
    for path in paths {
        if let Some(mut entry) = index.get_path(path, 0) {
            entry.flags_extended |= SKIP_WORKTREE;
            index.add(&entry)?;
        }
    }
    Ok(())
}

/// Whether putting `path` in an index would touch one of `files`: it is one, or
/// it is a folder where one of them belongs or the reverse, which would take
/// that file out of the index.
pub(super) fn touches_any(files: &BTreeSet<PathBuf>, path: &Path) -> bool {
    path.ancestors().any(|ancestor| files.contains(ancestor))
        || files
            .range::<Path, _>((Bound::Included(path), Bound::Unbounded))
            .next()
            .is_some_and(|next| next.starts_with(path))
}

/// What was staged at each path: an entry, or `None` for a removal.
pub(super) type Staging = BTreeMap<PathBuf, Option<git2::IndexEntry>>;

/// Everything `index` holds otherwise than `tree`: what an operator staged, when
/// `tree` is the commit the index was last brought up to. Compared entry by
/// entry, because libgit2's own diff and status leave out a new file marked
/// `assume-unchanged`, and a merge would then commit it (#894). An entry that is
/// only announced always counts: it carries the id of an empty file, which an
/// empty note has too (#896).
///
/// A file edited again in the second it was staged can look unchanged by its
/// time and size. Git tells by the index being no newer than the file, which
/// ends once a turn writes the index again, so such an entry comes back without
/// its size, as Git itself marks it.
pub(super) fn staging(
    index: &git2::Index,
    tree: Option<&git2::Tree<'_>>,
) -> Result<Staging, git2::Error> {
    let mut committed = git2::Index::new()?;
    if let Some(tree) = tree {
        committed.read_tree(tree)?;
    }
    let mut committed = committed
        .iter()
        .map(|entry| (entry.path, (entry.id, git_mode(entry.mode))))
        .collect::<BTreeMap<_, _>>();
    let written = written_at(index);
    let mut staged = Staging::new();
    for mut entry in index.iter() {
        let same = committed.remove(&entry.path) == Some((entry.id, git_mode(entry.mode)));
        if !same || is_only_announced(&entry) {
            let path = super::path_from_bytes(&entry.path).to_path_buf();
            if i64::from(entry.mtime.seconds()) >= written {
                entry.file_size = 0;
            }
            staged.insert(path, Some(entry));
        }
    }
    staged.extend(
        committed
            .into_keys()
            .map(|path| (super::path_from_bytes(&path).to_path_buf(), None)),
    );
    Ok(staged)
}

/// The second in which `index` was last written to disk.
pub(super) fn written_at(index: &git2::Index) -> i64 {
    index
        .path()
        .and_then(|path| std::fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.mtime())
}

/// `mode` as an index records it. Trees written by very old tools hold others,
/// such as `100664`.
fn git_mode(mode: u32) -> u32 {
    match mode {
        0o100_000..=0o107_777 if mode & 0o100 != 0 => 0o100_755,
        0o100_000..=0o107_777 => 0o100_644,
        _ => mode,
    }
}

/// Whether `entry` was made by `git add -N`, which announces a path and stages
/// no content.
pub(super) fn is_only_announced(entry: &git2::IndexEntry) -> bool {
    entry.flags_extended & INTENT_TO_ADD != 0
}

/// An index entry that says nothing about the file on disk, so that Git reads
/// the file to compare it.
pub(super) fn index_entry(path: &Path, id: git2::Oid, mode: u32) -> git2::IndexEntry {
    git2::IndexEntry {
        ctime: git2::IndexTime::new(0, 0),
        mtime: git2::IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: path.as_os_str().as_bytes().to_vec(),
    }
}

/// Make `index` hold each of `entries` at its path, or nothing there. Every
/// removal comes first: on a checkout that ignores letter case, removing the old
/// name of a renamed note would take out the new one too. libgit2 also keeps
/// what lies under a folder when a file takes the folder's place, and Git takes
/// that for a broken index.
pub(super) fn set_entries<'a>(
    index: &mut git2::Index,
    entries: impl Iterator<Item = (&'a PathBuf, &'a Option<git2::IndexEntry>)> + Clone,
) -> Result<(), git2::Error> {
    for (path, _) in entries.clone().filter(|(_, entry)| entry.is_none()) {
        index.remove_path(path)?;
    }
    for (path, entry) in entries {
        if let Some(entry) = entry {
            index.remove_dir(path, 0)?;
            index.add(entry)?;
        }
    }
    Ok(())
}

/// Make `change` to the index as it is on disk and write it out. An index left
/// unwritten loses what an operator staged (#894). It is read again before every
/// try, since the process that held it may have written it.
pub(super) fn update_index(
    index: &mut git2::Index,
    change: impl Fn(&mut git2::Index) -> Result<(), git2::Error>,
) -> Result<(), git2::Error> {
    while_locked(|| {
        index.read(true)?;
        change(index)?;
        index.write()
    })
}

/// Try `operation` again for up to two seconds while another Git process holds
/// the index. An editor's `git status` locks it for an instant right after files
/// change. That process may have changed anything meanwhile, so `operation` reads
/// again whatever it goes by.
fn while_locked(mut operation: impl FnMut() -> Result<(), git2::Error>) -> Result<(), git2::Error> {
    let mut waits_left = 40;
    loop {
        match operation() {
            Err(error) if is_locked(&error) && waits_left > 0 => {
                waits_left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

/// Wait up to two seconds for another Git process to let go of the index. An
/// error when it still holds it.
pub(super) fn wait_for_index(repo: &Repository) -> Result<(), git2::Error> {
    let lock = repo.path().join("index.lock");
    while_locked(|| {
        if !lock.exists() {
            return Ok(());
        }
        Err(git2::Error::new(
            git2::ErrorCode::Locked,
            git2::ErrorClass::Index,
            "another Git process holds the index",
        ))
    })
}

/// Whether libgit2 stopped at an index another process holds.
pub(super) fn is_locked(error: &git2::Error) -> bool {
    error.code() == git2::ErrorCode::Locked && error.class() == git2::ErrorClass::Index
}

/// Names the tree the index on disk is level with but for an operator's staging,
/// from just before a turn moves `HEAD` until the index has followed. It stays
/// when the index could not be written, or the process died after `HEAD` moved,
/// and then tells what Hatchdoor left behind from what an operator staged (#896).
/// A file beside the index, in the Git folder a linked worktree has of its own.
/// Not a reference: libgit2 cannot delete one there.
const INDEX_BASE: &str = "HATCHDOOR_INDEX_BASE";

fn index_base(repo: &Repository) -> Option<git2::Tree<'_>> {
    let id = std::fs::read_to_string(repo.path().join(INDEX_BASE)).ok()?;
    repo.find_tree(git2::Oid::from_str(id.trim()).ok()?).ok()
}

/// Note that the index on disk is level with `tree`, before `HEAD` moves on from
/// it, unless it was left behind an earlier tree still. Not worth failing a turn
/// for: it is needed only if the index cannot be written either.
pub(super) fn note_index_base(repo: &Repository, tree: Option<&git2::Tree<'_>>) {
    if index_base(repo).is_some() {
        return;
    }
    write_index_base(
        repo,
        match tree {
            Some(tree) => Ok(tree.id()),
            None => repo.treebuilder(None).and_then(|empty| empty.write()),
        },
    );
}

fn write_index_base(repo: &Repository, tree: Result<git2::Oid, git2::Error>) {
    let noted = tree.map_err(std::io::Error::other).and_then(|id| {
        let written = repo.path().join(format!("{INDEX_BASE}.new"));
        std::fs::write(&written, format!("{id}\n"))?;
        std::fs::rename(written, repo.path().join(INDEX_BASE))
    });
    if let Err(error) = noted {
        tracing::warn!(%error, "could not note which commit the Git index is at");
    }
}

/// The index on disk has followed `HEAD`.
pub(super) fn forget_index_base(repo: &Repository) {
    match std::fs::remove_file(repo.path().join(INDEX_BASE)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(%error, "could not remove the note on where the Git index is at");
        }
        _ => {}
    }
}

/// Read the index from disk, and bring up what an earlier turn left behind in it.
/// A lock is not waited for: the index in memory is brought up all the same, so
/// what was left behind never reads as a change, and a later turn writes it. An
/// index that holds conflicts, or belongs to an unfinished operation, is left as
/// it is.
pub(super) fn catch_up_index(repo: &Repository) -> Result<(), git2::Error> {
    let mut index = repo.index()?;
    index.read(true)?;
    if repo.state() != git2::RepositoryState::Clean || index.has_conflicts() {
        return Ok(());
    }
    let Some(base) = index_base(repo) else {
        return Ok(());
    };
    let head = match repo.head() {
        Ok(head) => head.peel_to_tree()?,
        // A new branch with no commit yet, which nothing can lag behind.
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => {
            forget_index_base(repo);
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let since = staging(&index, Some(&base))?;
    let mut left_behind = Staging::new();
    for (path, entry) in staging(&index, Some(&head))? {
        if entry.as_ref().is_some_and(is_only_announced) {
            left_behind.insert(path, None);
        } else if !since.contains_key(&path) {
            left_behind.insert(path, entry);
        }
    }
    if left_behind.is_empty() {
        forget_index_base(repo);
        return Ok(());
    }
    seed_index(&mut index, Some(&head))?;
    let bring_up = bring_up(repo, &index, Some(&head), &head)?;
    index.read(true)?;
    bring_up(&mut index)?;
    match index.write() {
        Ok(()) => forget_index_base(repo),
        Err(error) => {
            tracing::warn!(%error, "the Git index still lags behind a Vault's last commit");
            // An operator may have brought part of it up since, with `git add` or
            // `git reset`. The next commit leaves that part behind this `HEAD`.
            let level = || {
                let mut level = git2::Index::new()?;
                level.read_tree(&head)?;
                set_entries(&mut level, left_behind.iter())?;
                level.write_tree_to(repo)
            };
            write_index_base(repo, level());
        }
    }
    Ok(())
}

/// Bring the index on disk up to `committed`, the tree `HEAD` has just moved to
/// from `parent` and which `index` holds in memory, and leave `index` as it then
/// is on disk. Waits for another Git process that holds the index.
pub(super) fn refresh_index(
    repo: &Repository,
    index: &mut git2::Index,
    parent: Option<&git2::Tree<'_>>,
    committed: &git2::Tree<'_>,
) -> Result<(), git2::Error> {
    let bring_up = bring_up(repo, index, parent, committed)?;
    update_index(index, bring_up)?;
    forget_index_base(repo);
    Ok(())
}

/// What brings an index read from disk up to `committed`, touching only the
/// paths that differ between it and `parent`, the tree staging is told by.
///
/// A repository hands out one shared index, so the HEAD-seeded one a commit
/// was built in is not the operator's: writing it back would drop whatever
/// they staged outside the Vault. This keeps the committed entries of `index`,
/// and puts only those into the one from disk (#864). It never reads the
/// working tree again, so a note that changed or went since the commit shows
/// as an ordinary unstaged change. The paths come from the two trees, which
/// name them as the index does even when the Vault folder is a submodule and
/// so a single entry itself.
///
/// A path the operator staged keeps its staged version, which may differ from
/// both the working tree and the commit. The other paths are still brought up:
/// left behind, they would read as staged back to their old version, and no
/// later turn could tell them from real staging (#894). `git add -N` only
/// announces a path and stages no content, so the commit replaces it.
///
/// An earlier turn may have left the index behind, see [`INDEX_BASE`]. A path
/// that still is as the index was before that turn was not staged by anyone, and
/// is brought up too (#896).
///
/// Conflicts are an operator's own merge, begun meanwhile, and stop this.
fn bring_up<'a>(
    repo: &'a Repository,
    index: &git2::Index,
    parent: Option<&'a git2::Tree<'a>>,
    committed: &git2::Tree<'_>,
) -> Result<impl Fn(&mut git2::Index) -> Result<(), git2::Error> + use<'a>, git2::Error> {
    let left_behind =
        index_base(repo).filter(|base| parent.is_none_or(|parent| parent.id() != base.id()));
    let mut entries = Staging::new();
    for tree in std::iter::once(parent).chain(left_behind.iter().map(Some)) {
        let diff = repo.diff_tree_to_tree(tree, Some(committed), None)?;
        for delta in diff.deltas() {
            for path in [delta.old_file().path(), delta.new_file().path()] {
                let Some(path) = path else { continue };
                entries.insert(path.to_path_buf(), index.get_path(path, 0));
            }
        }
    }
    Ok(move |index: &mut git2::Index| {
        if index.has_conflicts() {
            return Err(git2::Error::from_str("another Git process began a merge"));
        }
        let mut staged = staging(index, parent)?;
        staged.retain(|_, entry| !entry.as_ref().is_some_and(is_only_announced));
        if let Some(base) = &left_behind {
            let since = staging(index, Some(base))?;
            staged.retain(|path, _| since.contains_key(path));
        }
        let entries_kept = staged
            .iter()
            .filter(|(_, entry)| entry.is_some())
            .map(|(path, _)| path.clone())
            .collect::<BTreeSet<_>>();
        let committed = entries
            .iter()
            .filter(|(path, _)| !staged.contains_key(*path) && !touches_any(&entries_kept, path));
        // The staged ones too, for the sizes [`staging`] took off them.
        set_entries(index, committed.chain(&staged))
    })
}

/// Refuse to commit a checkout that is part-way through a merge, rebase,
/// cherry-pick or revert, or whose index holds conflict entries (#323).
/// `commit_working_tree` seeds its index from HEAD, which silently drops
/// conflict entries, and would then stage every in-Vault file still carrying
/// conflict markers as an ordinary single-parent commit. Hatchdoor cannot
/// tell an operator's hand resolution from an abandoned one, so it leaves the
/// state untouched and reports it rather than repairing it.
fn reject_unfinished_operation(repo: &Repository) -> Result<(), GitError> {
    let state = repo.state();
    let index = repo.index()?;
    if state == git2::RepositoryState::Clean && !index.has_conflicts() {
        return Ok(());
    }
    let mut files = index
        .conflicts()
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|conflict| conflict.our.or(conflict.their))
        .filter_map(|entry| std::str::from_utf8(&entry.path).ok().map(str::to_owned))
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    let reason = if files.is_empty() {
        "an unfinished Git operation must be completed or aborted first".to_string()
    } else {
        format!("unresolved conflicts in: {}", files.join(", "))
    };
    Err(GitError::ManualRecovery {
        state: format!("{state:?}"),
        reason,
    })
}

/// Return the Vault location relative to its repository's root. This is a
/// filesystem path, deliberately not a Git pathspec: a Vault name is
/// operator-controlled and must never be interpreted as a wildcard.
fn vault_relative_path(repo: &Repository, config: &GitConfig) -> Result<PathBuf, GitError> {
    let workdir = repo
        .workdir()
        .ok_or_else(|| GitError::Validation("repository is bare".to_string()))?;
    let vault_path = config.vault_path.canonicalize().map_err(|error| {
        GitError::Validation(format!("cannot canonicalize Vault path: {error}"))
    })?;
    let workdir = workdir.canonicalize().map_err(|error| {
        GitError::Validation(format!("cannot canonicalize repository root: {error}"))
    })?;
    let relative = vault_path
        .strip_prefix(&workdir)
        .map_err(|_| GitError::Validation("Vault path is outside its repository".to_string()))?;
    Ok(relative.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::super::message::WriteRecord;
    use super::*;
    use git2::Repository;
    use std::fs;
    use tempfile::TempDir;

    /// #323: a Local history failure's message reaches every client through
    /// the Vault's status, and used to carry `GitError`'s text, which embeds
    /// the Vault's absolute host path.
    #[test]
    fn a_local_history_failure_is_reported_without_the_host_path() {
        // A Vault folder outside its registered repository fails validation
        // with both host paths in the internal error.
        let root = tempfile::tempdir().expect("temp root");
        let repository = root.path().join("repository");
        Repository::init(&repository).expect("init repository");
        let vault_path = root.path().join("elsewhere");
        fs::create_dir(&vault_path).expect("Vault folder");
        let config = GitConfig {
            repository_path: repository.clone(),
            ..base_config(&vault_path)
        };

        // The internal error carries a host path, so the check below would
        // catch the client message repeating it.
        let internal = validate_local_repo(&config)
            .expect_err("a Vault outside its repository fails validation");
        assert!(
            internal.to_string().contains('/'),
            "the internal error should carry a host path: {internal}"
        );

        let error = run_local_history_git_turn(
            repository,
            vault_path,
            "Hatchdoor".to_string(),
            "hatchdoor@example.test".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("a Vault outside its repository fails validation");

        assert_eq!(error.code(), "existing_git_local_history_validation_failed");
        assert!(
            !error.message().contains('/'),
            "client-visible message leaks a host path: {}",
            error.message()
        );
    }

    /// #678: a Local history Vault nested inside another repository that
    /// loses its own `.git` used to find the outer repository by searching
    /// upward and commit its notes there. The turn now fails, names the
    /// missing repository, and leaves the outer one exactly as it was.
    #[test]
    fn a_local_history_vault_that_lost_its_repository_never_commits_into_the_enclosing_one() {
        let root = tempfile::tempdir().expect("temp root");
        let outer = root.path().join("outer");
        let outer_repo = Repository::init(&outer).expect("init outer repository");
        fs::write(outer.join("dotfile"), "outer content").expect("outer file");
        commit_all(&outer_repo, "outer commit");
        let outer_head = outer_repo.head().expect("outer head").target();

        let inner = outer.join("inner");
        Repository::init(&inner).expect("init the Vault's own repository");
        fs::write(inner.join("Note.md"), "# note\n").expect("note");
        run_local_history_git_turn(
            inner.clone(),
            inner.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect("the Vault commits into its own repository");
        fs::remove_dir_all(inner.join(".git")).expect("lose the Vault's .git");
        fs::write(inner.join("Note.md"), "# note\n\nedited\n").expect("edit note");

        let error = run_local_history_git_turn(
            inner.clone(),
            inner.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("a Vault without its repository must not commit");

        assert_eq!(
            error.code(),
            "existing_git_local_history_repository_missing"
        );
        assert!(!error.retryable());
        assert!(
            error.message().contains("repository is missing"),
            "{}",
            error.message()
        );
        assert!(
            !error.message().contains('/'),
            "client-visible message leaks a host path: {}",
            error.message()
        );
        assert_eq!(
            outer_repo.head().expect("outer head").target(),
            outer_head,
            "the enclosing repository gained no commit"
        );
        assert!(
            outer_repo
                .index()
                .expect("outer index")
                .get_path(Path::new("inner/Note.md"), 0)
                .is_none(),
            "nothing of the Vault was staged in the enclosing repository"
        );
        assert!(
            matches!(
                has_uncommitted_changes(&base_config(&inner)),
                Err(GitError::RepositoryMissing(_))
            ),
            "every Local history helper refuses the enclosing repository"
        );
    }

    /// #323: an operator part-way through resolving a merge by hand must not
    /// have the conflict markers swept into a Local history commit. Seeding
    /// the commit index from HEAD drops the conflict entries, so without a
    /// guard the marked-up note was committed as an ordinary change.
    #[test]
    fn a_local_history_turn_refuses_a_checkout_left_mid_merge() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let vault = root.path().join("notes");
        fs::create_dir(&vault).expect("vault directory");
        let sig = git2::Signature::now("Test", "test@example.invalid").expect("signature");
        let commit_note = |content: &str, parents: &[&git2::Commit<'_>]| {
            fs::write(vault.join("Home.md"), content).expect("write note");
            let mut index = repo.index().expect("index");
            index
                .add_path(Path::new("notes/Home.md"))
                .expect("stage note");
            index.write().expect("write index");
            let tree = repo
                .find_tree(index.write_tree().expect("tree"))
                .expect("find tree");
            let oid = repo
                .commit(None, &sig, &sig, content, &tree, parents)
                .expect("commit");
            repo.find_commit(oid).expect("find commit")
        };
        let base = commit_note("base\n", &[]);
        let theirs = commit_note("theirs\n", &[&base]);
        repo.reference("refs/heads/theirs", theirs.id(), true, "theirs")
            .expect("theirs branch");
        let ours = commit_note("ours\n", &[&base]);
        repo.reference("refs/heads/master", ours.id(), true, "ours")
            .expect("ours branch");
        repo.set_head("refs/heads/master").expect("head");
        repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
            .expect("checkout ours");
        let annotated = repo
            .find_annotated_commit(theirs.id())
            .expect("annotated theirs");
        repo.merge(&[&annotated], None, None).expect("start merge");
        assert!(repo.index().expect("index").has_conflicts());
        let marked = fs::read_to_string(vault.join("Home.md")).expect("marked note");
        assert!(marked.contains("<<<<<<<"), "merge left markers: {marked}");

        let error = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault.clone(),
            "Hatchdoor".to_string(),
            "hatchdoor@example.test".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("a conflicted merge must not be committed");

        assert_eq!(
            error.code(),
            "existing_git_local_history_manual_recovery_required"
        );
        assert!(!error.retryable());
        assert_eq!(
            repo.head().expect("head").target(),
            Some(ours.id()),
            "no commit was made"
        );
        assert_eq!(repo.state(), git2::RepositoryState::Merge);
        assert!(
            repo.index().expect("index").has_conflicts(),
            "the operator's merge state is left for them to finish"
        );
    }

    #[test]
    fn local_history_commits_only_the_contained_vault_subtree() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let vault_name = "notes*";
        fs::create_dir(root.path().join(vault_name)).expect("notes directory");
        fs::write(root.path().join(vault_name).join("inside.md"), "inside").expect("inside note");
        fs::create_dir(root.path().join("notes-sibling")).expect("sibling directory");
        fs::write(
            root.path().join("notes-sibling/outside.md"),
            "outside sibling",
        )
        .expect("outside sibling");
        fs::write(root.path().join("outside.md"), "outside").expect("outside file");
        let mut operator_index = repo.index().expect("operator index");
        operator_index
            .add_path(Path::new("outside.md"))
            .expect("stage outside file");
        operator_index.write().expect("preserve operator staging");
        let config = GitConfig {
            repository_path: root.path().to_path_buf(),
            vault_path: root.path().join(vault_name),
            mode: GitMode::Local,
            remote: "origin".to_string(),
            branch: "main".to_string(),
            username: String::new(),
            token: String::new(),
            debounce_seconds: 1,
            author_name: "Test".to_string(),
            author_email: "test@example.invalid".to_string(),
        };

        let outcome = commit_local(&config, &[], |_| "local Vault history".to_string())
            .expect("commit subtree");
        assert!(
            outcome.committed,
            "Local history must finish without consulting a remote"
        );
        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        let tree = head.tree().expect("tree");
        assert!(tree.get_path(Path::new("notes*/inside.md")).is_ok());
        assert!(
            tree.get_path(Path::new("notes-sibling/outside.md"))
                .is_err(),
            "pathspec syntax in a Vault name must not stage a sibling"
        );
        assert!(tree.get_path(Path::new("outside.md")).is_err());
        // A handle keeps its own copy of the index, so only a fresh one reads
        // what the turn left on disk (#864).
        let repo = Repository::open(root.path()).expect("reopen repository");
        assert!(
            repo.index()
                .expect("operator index after the turn")
                .get_path(Path::new("outside.md"), 0)
                .is_some(),
            "outside staged work remains in the operator index"
        );
        let mut status_options = git2::StatusOptions::new();
        status_options
            .include_untracked(true)
            .recurse_untracked_dirs(true);
        assert!(
            !repo
                .statuses(Some(&mut status_options))
                .expect("statuses")
                .iter()
                .any(|entry| entry.path().is_ok_and(|path| path == "notes*/inside.md")),
            "the committed Vault path is clean in the operator index"
        );
        assert!(
            root.path().join("outside.md").exists(),
            "manual outside work remains"
        );
    }

    /// #864: the index file keeps every entry outside the Vault, a partial
    /// `git add -p` and a staged removal included, while the Vault's own
    /// entries follow the commit.
    #[test]
    fn local_history_keeps_what_is_staged_outside_the_vault() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let write = |path: &str, text: &str| {
            fs::write(root.path().join(path), text).expect("write file");
        };
        fs::create_dir(root.path().join("notes")).expect("notes directory");
        write("partial.md", "committed");
        write("removed.md", "committed");
        write("notes/edited.md", "committed");
        write("notes/deleted.md", "committed");
        commit_all(&repo, "initial commit");

        write("partial.md", "staged");
        let mut operator_index = repo.index().expect("operator index");
        operator_index
            .add_path(Path::new("partial.md"))
            .expect("stage an edit");
        operator_index
            .remove_path(Path::new("removed.md"))
            .expect("stage a removal");
        operator_index.write().expect("write operator staging");
        write("partial.md", "staged and then edited");

        write("notes/edited.md", "edited");
        write("notes/new.md", "new");
        fs::remove_file(root.path().join("notes/deleted.md")).expect("delete note");
        let mut config = base_config(&root.path().join("notes"));
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;

        // The second turn finds nothing to commit and must not touch it either.
        for committed in [true, false] {
            let outcome = commit_local(&config, &[], |_| "local Vault history".to_string())
                .expect("commit subtree");
            assert_eq!(outcome.committed, committed);

            let repo = Repository::open(root.path()).expect("reopen repository");
            let head = repo.head().expect("head").peel_to_tree().expect("tree");
            let index = repo.index().expect("index on disk");
            let staged = index
                .get_path(Path::new("partial.md"), 0)
                .expect("partially staged file");
            assert_eq!(
                repo.find_blob(staged.id).expect("staged blob").content(),
                b"staged"
            );
            let mut differing = repo
                .diff_tree_to_index(Some(&head), Some(&index), None)
                .expect("diff of HEAD to the index")
                .deltas()
                .map(|delta| {
                    let path = delta.old_file().path().expect("path").to_path_buf();
                    (path, delta.status())
                })
                .collect::<Vec<_>>();
            differing.sort_by(|left, right| left.0.cmp(&right.0));
            assert_eq!(
                differing,
                vec![
                    (PathBuf::from("partial.md"), git2::Delta::Modified),
                    (PathBuf::from("removed.md"), git2::Delta::Deleted),
                ],
                "only the operator's staging differs from the new HEAD"
            );
        }
    }

    /// #864: Local history holds no write lock, so a note can change or go
    /// between the commit and the index refresh. The index then holds what was
    /// committed, and the turn does not fail over the missing file.
    #[test]
    fn a_note_changed_while_its_commit_lands_is_not_left_staged() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let notes = root.path().join("notes");
        fs::create_dir(&notes).expect("notes directory");
        fs::write(notes.join("edited.md"), "first").expect("edited note");
        fs::write(notes.join("deleted.md"), "first").expect("deleted note");
        let mut config = base_config(&notes);
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;

        // The message is asked for once the commit's tree is built.
        commit_local(&config, &[], |_| {
            fs::write(notes.join("edited.md"), "second").expect("racing edit");
            fs::remove_file(notes.join("deleted.md")).expect("racing delete");
            "local Vault history".to_string()
        })
        .expect("commit subtree");

        let repo = Repository::open(repo.path()).expect("reopen repository");
        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        assert_eq!(head.len(), 1);
        let diff = repo
            .diff_tree_to_index(Some(&head), None, None)
            .expect("diff of HEAD to the index");
        assert_eq!(diff.deltas().len(), 0, "nothing is left staged");
        let waiting = repo.statuses(None).expect("statuses");
        assert_eq!(waiting.len(), 2, "both changes wait for the next turn");
    }

    /// #864: a Vault folder that is a submodule is one index entry, which must
    /// follow the commit as a note's does.
    #[test]
    fn a_vault_folder_that_is_a_submodule_is_not_left_staged() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let notes = root.path().join("notes");
        let nested = Repository::init(&notes).expect("init nested repository");
        fs::write(notes.join("a.md"), "first").expect("note");
        commit_all(&nested, "first");
        let mut config = base_config(&notes);
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;
        let mut index = repo.index().expect("index");
        index.add_path(Path::new("notes")).expect("add submodule");
        index.write().expect("write index");
        let tree = index.write_tree().expect("write tree");
        let tree = repo.find_tree(tree).expect("tree");
        let author = signature(&config).expect("signature");
        repo.commit(Some("HEAD"), &author, &author, "initial", &tree, &[])
            .expect("initial commit");
        fs::write(notes.join("a.md"), "second").expect("edit");
        commit_all(&nested, "second");

        commit_local(&config, &[], |_| "local Vault history".to_string()).expect("commit subtree");

        let repo = Repository::open(root.path()).expect("reopen repository");
        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        let entry = head.get_path(Path::new("notes")).expect("submodule entry");
        assert_eq!(
            Some(entry.id()),
            nested.head().expect("nested head").target()
        );
        let diff = repo
            .diff_tree_to_index(Some(&head), None, None)
            .expect("diff of HEAD to the index");
        assert_eq!(diff.deltas().len(), 0, "nothing is left staged");
    }

    /// #893: a sparse checkout marks a note `skip-worktree` and takes it off
    /// the disk. That is no deletion, and a marked note's own edits are not for
    /// committing either.
    #[test]
    fn local_history_leaves_notes_marked_skip_worktree_as_committed() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let notes = root.path().join("notes");
        fs::create_dir(&notes).expect("notes directory");
        for name in ["shown.md", "absent.md", "private.md"] {
            fs::write(notes.join(name), "committed").expect("note");
        }
        commit_all(&repo, "initial commit");
        let marked = ["notes/absent.md", "notes/private.md"];
        let mut index = repo.index().expect("index");
        for path in marked {
            let mut entry = index.get_path(Path::new(path), 0).expect("entry");
            entry.flags_extended |= SKIP_WORKTREE;
            index.add(&entry).expect("mark entry");
        }
        index.write().expect("write index");
        fs::remove_file(notes.join("absent.md")).expect("hide note");
        fs::write(notes.join("private.md"), "private").expect("private edit");
        let mut config = base_config(&notes);
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;

        // The last turn finds only the marked notes and commits nothing.
        for (text, committed) in [("one", true), ("two", true), ("two", false)] {
            fs::write(notes.join("shown.md"), text).expect("edit note");
            let mut named = Vec::new();
            let outcome = commit_local(&config, &[], |changed| {
                named = changed.to_vec();
                "local Vault history".to_string()
            })
            .expect("commit subtree");
            assert_eq!(outcome.committed, committed);
            if committed {
                assert_eq!(named, [PathBuf::from("shown.md")]);
            }

            let repo = Repository::open(root.path()).expect("reopen repository");
            let head = repo.head().expect("head").peel_to_tree().expect("tree");
            let at_head = |path: &str| {
                let entry = head.get_path(Path::new(path)).expect("note at HEAD");
                let blob = repo.find_blob(entry.id()).expect("blob");
                String::from_utf8(blob.content().to_vec()).expect("text")
            };
            assert_eq!(at_head("notes/shown.md"), text);
            let index = repo.index().expect("index on disk");
            for path in marked {
                assert_eq!(at_head(path), "committed", "{path}");
                let entry = index.get_path(Path::new(path), 0).expect("entry");
                assert!(is_skip_worktree(&entry), "{path} is still marked");
            }
        }
        assert!(!notes.join("absent.md").exists());
    }

    /// Take `path` off the disk and mark it, as a sparse checkout does.
    fn hide(repo: &Repository, path: &str) {
        let mut index = repo.index().expect("index");
        let mut entry = index.get_path(Path::new(path), 0).expect("entry");
        entry.flags_extended |= SKIP_WORKTREE;
        index.add(&entry).expect("mark entry");
        index.write().expect("write index");
        fs::remove_file(repo.workdir().expect("workdir").join(path)).expect("hide file");
    }

    /// #893: `git clone --filter=blob:none --sparse` never downloads what the
    /// hidden files hold, and libgit2 refuses to add such an entry to an index.
    #[test]
    fn local_history_commits_beside_hidden_files_that_were_never_downloaded() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let notes = root.path().join("notes");
        fs::create_dir(&notes).expect("notes directory");
        fs::write(notes.join("shown.md"), "one").expect("note");
        fs::write(notes.join("hidden.md"), "hidden note").expect("note");
        fs::write(root.path().join("outside.md"), "hidden file").expect("file");
        commit_all(&repo, "initial commit");
        for path in ["notes/hidden.md", "outside.md"] {
            hide(&repo, path);
            let index = repo.index().expect("index");
            let id = index.get_path(Path::new(path), 0).expect("entry").id;
            let id = id.to_string();
            fs::remove_file(repo.path().join("objects").join(&id[..2]).join(&id[2..]))
                .expect("drop the content");
        }
        fs::write(notes.join("shown.md"), "two").expect("edit note");
        let mut config = base_config(&notes);
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;

        let outcome = commit_local(&config, &[], |_| "local Vault history".to_string())
            .expect("commit subtree");

        assert!(outcome.committed);
        let repo = Repository::open(root.path()).expect("reopen repository");
        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        for path in ["notes/hidden.md", "outside.md"] {
            assert!(head.get_path(Path::new(path)).is_ok(), "{path}");
        }
        assert_eq!(
            skip_worktree_paths(&repo.index().expect("index on disk")).len(),
            2
        );
    }

    /// #893: a folder and a file cannot share a name in a commit, so staging
    /// the one that is on disk would remove the hidden other from history.
    #[test]
    fn local_history_never_replaces_a_hidden_note_with_a_namesake() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let hidden = ["file", "folder/note.md"];
        fs::create_dir(root.path().join("folder")).expect("folder");
        for path in hidden {
            fs::write(root.path().join(path), "committed").expect("note");
        }
        commit_all(&repo, "initial commit");
        for path in hidden {
            hide(&repo, path);
        }
        fs::remove_dir(root.path().join("folder")).expect("remove folder");
        fs::write(root.path().join("folder"), "now a file").expect("file");
        fs::create_dir(root.path().join("file")).expect("now a folder");
        fs::write(root.path().join("file/note.md"), "note").expect("note");
        fs::write(root.path().join("folder.md"), "beside it").expect("note");
        let mut config = base_config(root.path());
        config.mode = GitMode::Local;

        commit_local(&config, &[], |_| "local Vault history".to_string()).expect("commit");

        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        for path in ["file", "folder/note.md", "folder.md"] {
            let entry = head.get_path(Path::new(path)).expect(path);
            assert_eq!(entry.kind(), Some(git2::ObjectType::Blob), "{path}");
        }
        assert_eq!(head.len(), 3);
    }

    /// What `repo`'s `HEAD` holds, as `path` or, for a link, `path -> target`.
    fn listed_at_head(repo: &Repository) -> Vec<String> {
        let mut listed = Vec::new();
        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        head.walk(git2::TreeWalkMode::PreOrder, |folder, entry| {
            let path = format!("{folder}{}", entry.name().expect("name"));
            if entry.filemode() == i32::from(git2::FileMode::Link) {
                let blob = repo.find_blob(entry.id()).expect("link");
                let target = std::str::from_utf8(blob.content()).expect("target");
                listed.push(format!("{path} -> {target}"));
            } else if entry.kind() == Some(git2::ObjectType::Blob) {
                listed.push(path);
            }
            git2::TreeWalkResult::Ok
        })
        .expect("walk");
        listed
    }

    /// #895: what is on disk at a path is not always the file Git tracks
    /// there. A folder or a named pipe in its place, or a link above it that
    /// leads to a file of the same name, means it is gone, and a link is there
    /// whatever it leads to.
    #[test]
    fn local_history_commits_files_links_and_folders_that_replace_each_other() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let notes = root.path().join("notes");
        fs::create_dir_all(notes.join("moved")).expect("notes directory");
        let elsewhere = tempfile::tempdir().expect("link target");
        fs::write(elsewhere.path().join("a.md"), "outside the Vault").expect("outside note");
        fs::write(notes.join("file"), "file").expect("file");
        fs::write(notes.join("emptied"), "file").expect("file");
        fs::write(notes.join("moved/a.md"), "note").expect("note");
        fs::write(notes.join("pipe"), "file").expect("file");
        symlink(elsewhere.path(), notes.join("link")).expect("link");
        symlink("file", notes.join("retargeted")).expect("link");
        commit_all(&repo, "initial commit");

        for name in ["file", "link"] {
            fs::remove_file(notes.join(name)).expect("remove");
            fs::create_dir(notes.join(name)).expect("folder");
            fs::write(notes.join(name).join("a.md"), "note").expect("note");
        }
        fs::remove_file(notes.join("emptied")).expect("remove");
        fs::create_dir(notes.join("emptied")).expect("folder");
        fs::remove_dir_all(notes.join("moved")).expect("remove folder");
        symlink(elsewhere.path(), notes.join("moved")).expect("link");
        fs::remove_file(notes.join("pipe")).expect("remove");
        let made = std::process::Command::new("mkfifo")
            .arg(notes.join("pipe"))
            .status()
            .expect("run mkfifo");
        assert!(made.success());
        fs::remove_file(notes.join("retargeted")).expect("remove");
        symlink("missing", notes.join("retargeted")).expect("link");
        symlink("missing", notes.join("new")).expect("link");
        let mut config = base_config(&notes);
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;

        // The second turn finds nothing left to commit.
        for committed in [true, false] {
            let outcome = commit_local(&config, &[], |_| "local Vault history".to_string())
                .expect("commit subtree");
            assert_eq!(outcome.committed, committed);
        }

        let repo = Repository::open(root.path()).expect("reopen repository");
        assert_eq!(
            listed_at_head(&repo),
            [
                "notes/file/a.md".to_string(),
                "notes/link/a.md".to_string(),
                format!("notes/moved -> {}", elsewhere.path().display()),
                "notes/new -> missing".to_string(),
                "notes/retargeted -> missing".to_string(),
            ]
        );
        assert_eq!(repo.statuses(None).expect("statuses").len(), 0);
    }

    #[test]
    fn local_history_preserves_staged_vault_content() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        let note = vault_path.join("inside.md");
        fs::write(&note, "operator staging").expect("staged content");
        let mut operator_index = repo.index().expect("operator index");
        operator_index
            .add_path(Path::new("notes/inside.md"))
            .expect("stage Vault content");
        operator_index.write().expect("preserve operator staging");
        fs::write(&note, "working tree content").expect("working content");
        let config = GitConfig {
            repository_path: root.path().to_path_buf(),
            vault_path,
            mode: GitMode::Local,
            remote: "origin".to_string(),
            branch: "main".to_string(),
            username: String::new(),
            token: String::new(),
            debounce_seconds: 1,
            author_name: "Test".to_string(),
            author_email: "test@example.invalid".to_string(),
        };

        for text in ["first", "second"] {
            fs::write(config.vault_path.join("other.md"), text).expect("another note");
            commit_local(&config, &[], |_| "local Vault history".to_string())
                .expect("commit working tree");
        }

        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        let tree = head.tree().expect("tree");
        let committed = tree
            .get_path(Path::new("notes/inside.md"))
            .expect("committed note")
            .to_object(&repo)
            .expect("note object")
            .peel_to_blob()
            .expect("note blob");
        assert_eq!(committed.content(), b"working tree content");
        let repo = Repository::open(root.path()).expect("reopen repository");
        let index = repo.index().expect("operator index after the turn");
        let staged = repo
            .diff_tree_to_index(Some(&tree), Some(&index), None)
            .expect("staged changes");
        assert_eq!(
            staged
                .deltas()
                .map(|delta| delta.new_file().path().expect("path").to_path_buf())
                .collect::<Vec<_>>(),
            [PathBuf::from("notes/inside.md")],
            "a note committed beside it is not left staged as its old version (#894)"
        );
        let staged = repo
            .index()
            .expect("operator index after the turn")
            .get_path(Path::new("notes/inside.md"), 0)
            .expect("preserved staged entry");
        assert_eq!(
            repo.find_blob(staged.id)
                .expect("preserved staged blob")
                .content(),
            b"operator staging",
            "Local history must not overwrite the operator's staged Vault content"
        );
    }

    /// #896: libgit2 reloads an index another process rewrote before it reads a
    /// status, which would put what was just staged there in the commit.
    #[test]
    fn a_file_staged_outside_the_vault_during_a_turn_is_not_committed() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        fs::create_dir(root.path().join("notes")).expect("notes directory");
        fs::write(root.path().join("notes/note.md"), "one").expect("note");
        commit_all(&repo, "initial commit");
        fs::write(root.path().join("notes/note.md"), "two").expect("edit note");
        fs::write(root.path().join("outside.md"), "outside").expect("outside file");
        let head = repo.head().expect("head").peel_to_tree().expect("tree");

        let mut index = repo.index().expect("index");
        let marked = seed_index(&mut index, Some(&head)).expect("seed the index");
        let operator = Repository::open(root.path()).expect("another process");
        let mut staging = operator.index().expect("operator index");
        staging.add_path(Path::new("outside.md")).expect("stage");
        staging.write().expect("write operator staging");
        stage_vault_drift(&repo, &mut index, Path::new("notes"), &marked, false)
            .expect("stage drift");

        let tree = index.write_tree_to(&repo).expect("the commit's tree");
        let tree = repo.find_tree(tree).expect("tree");
        assert!(tree.get_path(Path::new("outside.md")).is_err());
        let note = tree.get_path(Path::new("notes/note.md")).expect("note");
        assert_eq!(repo.find_blob(note.id()).expect("blob").content(), b"two");
        let config = base_config(root.path());
        let signature = signature(&config).expect("signature");
        let parent = repo.head().expect("head").peel_to_commit().expect("commit");
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "turn",
            &tree,
            &[&parent],
        )
        .expect("commit");
        refresh_index(&repo, &mut index, Some(&head), &tree).expect("refresh the index");
        assert_eq!(left_staged(root.path()), [PathBuf::from("outside.md")]);
    }

    /// #896: a linked worktree has a Git folder and an index of its own.
    #[test]
    fn a_vault_in_a_linked_worktree_commits_and_keeps_its_index_level() {
        let root = tempfile::tempdir().expect("root");
        let main = root.path().join("main");
        fs::create_dir(&main).expect("main folder");
        let repo = Repository::init(&main).expect("init repository");
        fs::write(main.join("note.md"), "one").expect("note");
        commit_all(&repo, "initial commit");
        let linked = root.path().join("linked");
        repo.worktree("linked", &linked, None)
            .expect("linked worktree");
        let mut config = base_config(&linked);
        config.repository_path = linked.clone();
        config.mode = GitMode::Local;
        let turn = |text: &str| {
            fs::write(linked.join("note.md"), text).expect("edit");
            commit_local(&config, &[], |_| "local Vault history".to_string())
        };

        assert!(turn("two").expect("a commit in the worktree").committed);
        let git_dir = Repository::open(&linked)
            .expect("worktree")
            .path()
            .to_path_buf();
        fs::write(git_dir.join("index.lock"), "").expect("lock the index");
        turn("three").expect_err("the index cannot be written");
        fs::remove_file(git_dir.join("index.lock")).expect("let go of the index");
        assert!(turn("four").expect("the next turn").committed);

        assert_eq!(left_staged(&linked), Vec::<PathBuf>::new());
        assert!(!git_dir.join(INDEX_BASE).exists());
    }

    /// #896: an operator may bring the index level between two turns that meet a
    /// lock, all of it as with `git reset` or one note as with `git add`. What the
    /// second turn leaves behind is then behind that, not behind the first turn.
    #[test]
    fn a_second_lock_after_an_operator_leveled_the_index_leaves_nothing_staged() {
        for leveled in [&["a.md", "b.md"][..], &["a.md"]] {
            let root = tempfile::tempdir().expect("repository root");
            let repo = Repository::init(root.path()).expect("init repository");
            for note in ["a.md", "b.md"] {
                fs::write(root.path().join(note), "zero").expect("note");
            }
            commit_all(&repo, "initial commit");
            let mut config = base_config(root.path());
            config.repository_path = root.path().to_path_buf();
            config.mode = GitMode::Local;
            let lock = repo.path().join("index.lock");
            let turn = |notes: &[&str], text: &str| {
                for note in notes {
                    fs::write(root.path().join(note), text).expect("edit");
                }
                commit_local(&config, &[], |_| "local Vault history".to_string())
            };
            fs::write(&lock, "").expect("lock the index");
            turn(&["a.md", "b.md"], "one").expect_err("the index cannot be written");
            fs::remove_file(&lock).expect("let go of the index");
            let operator = Repository::open(root.path()).expect("another process");
            let mut index = operator.index().expect("index");
            for note in leveled {
                index.add_path(Path::new(note)).expect("git add");
            }
            index.write().expect("write the index");
            fs::write(&lock, "").expect("lock the index");
            turn(&["a.md"], "two").expect_err("the index cannot be written");
            fs::remove_file(&lock).expect("let go of the index");

            turn(&[], "").expect("the next turn");

            assert_eq!(left_staged(root.path()), Vec::<PathBuf>::new());
        }
    }

    /// #896: a power loss can cut the file short that says where the index is.
    #[test]
    fn a_damaged_index_base_fails_no_turn() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        fs::write(root.path().join("note.md"), "one").expect("note");
        commit_all(&repo, "initial commit");
        fs::write(repo.path().join(INDEX_BASE), "").expect("damage it");
        let mut config = base_config(root.path());
        config.repository_path = root.path().to_path_buf();
        config.mode = GitMode::Local;
        fs::write(root.path().join("note.md"), "two").expect("edit");

        let outcome = commit_local(&config, &[], |_| "local Vault history".to_string());

        assert!(outcome.expect("a turn").committed);
        assert_eq!(left_staged(root.path()), Vec::<PathBuf>::new());
        assert!(!repo.path().join(INDEX_BASE).exists());
    }

    /// Every path the index on disk holds otherwise than `HEAD`.
    fn left_staged(root: &Path) -> Vec<PathBuf> {
        let repo = Repository::open(root).expect("reopen repository");
        let head = repo.head().expect("head").peel_to_tree().expect("tree");
        let index = repo.index().expect("index on disk");
        staging(&index, Some(&head))
            .expect("staging")
            .into_keys()
            .collect()
    }

    /// #896: a commit made while the index is locked leaves the index behind.
    /// Once the lock is gone, the next turn brings it up, whether it has
    /// something to commit or not, and keeps what the operator staged.
    #[test]
    fn a_turn_that_met_a_locked_index_leaves_nothing_of_its_own_staged() {
        for (turns_locked, later_edit) in [(1, true), (1, false), (2, true)] {
            let root = tempfile::tempdir().expect("repository root");
            let repo = Repository::init(root.path()).expect("init repository");
            let notes = root.path().join("notes");
            fs::create_dir(&notes).expect("notes directory");
            for note in ["edited.md", "gone.md", "staged.md"] {
                fs::write(notes.join(note), "committed").expect("note");
            }
            commit_all(&repo, "initial commit");
            for path in ["notes/staged.md", "outside.md"] {
                fs::write(root.path().join(path), "staged").expect("staged content");
                let mut index = repo.index().expect("operator index");
                index.add_path(Path::new(path)).expect("stage");
                index.write().expect("write operator staging");
            }
            fs::write(notes.join("staged.md"), "edited after that").expect("edit");
            let mut config = base_config(&notes);
            config.repository_path = root.path().to_path_buf();
            config.mode = GitMode::Local;
            let turn = || commit_local(&config, &[], |_| "local Vault history".to_string());

            fs::remove_file(notes.join("gone.md")).expect("delete note");
            let lock = repo.path().join("index.lock");
            fs::write(&lock, "").expect("lock the index");
            for number in 0..turns_locked {
                fs::write(notes.join("edited.md"), format!("locked {number}")).expect("edit");
                fs::write(notes.join(format!("new {number}.md")), "new").expect("new note");
                turn().expect_err("the index cannot be written");
            }
            fs::remove_file(&lock).expect("let go of the index");
            if later_edit {
                fs::write(notes.join("edited.md"), "later").expect("edit");
            }
            let outcome = turn().expect("the next turn");

            assert_eq!(outcome.committed, later_edit);
            let staged = ["notes/staged.md", "outside.md"].map(PathBuf::from);
            assert_eq!(left_staged(root.path()), staged);
            fs::write(notes.join("edited.md"), "last").expect("edit");
            turn().expect("a turn after that");
            assert_eq!(left_staged(root.path()), staged);
            let reopened = Repository::open(root.path()).expect("reopen");
            let entry = reopened.index().expect("index").get_path(&staged[0], 0);
            let blob = repo.find_blob(entry.expect("staged note").id);
            assert_eq!(blob.expect("blob").content(), b"staged");
        }
    }

    /// #638: one file name that is not valid UTF-8 is left out and named,
    /// and every other change in the Vault still commits.
    #[test]
    fn an_undecodable_file_name_is_left_out_and_named_while_the_rest_commits() {
        use std::os::unix::ffi::OsStrExt;
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        fs::write(root.path().join("README.md"), "root readme").expect("root readme");
        commit_all(&repo, "initial commit");
        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        let odd = vault_path.join(std::ffi::OsStr::from_bytes(b"caf\xe9-latin1.md"));
        if fs::write(&odd, "odd\n").is_err() {
            // A filesystem that refuses non-UTF-8 names cannot hold the case.
            return;
        }
        fs::write(vault_path.join("After.md"), "# after\n").expect("new note");

        let error = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("the left-out file is reported");

        assert_eq!(
            error.code(),
            "existing_git_local_history_unsupported_file_names"
        );
        assert!(!error.retryable());
        assert!(
            error.message().contains("notes/caf\\xe9-latin1.md"),
            "{}",
            error.message()
        );
        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        assert!(
            head.tree()
                .expect("tree")
                .get_path(Path::new("notes/After.md"))
                .is_ok(),
            "the decodable note was committed"
        );
    }

    /// Issue #249: a Local-history commit is named by the writes it records,
    /// and an idle turn leaves the batch alone rather than swallowing it.
    #[test]
    fn run_local_history_git_turn_names_its_commit_from_the_pending_write_batch() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        fs::write(root.path().join("README.md"), "root readme").expect("root readme");
        commit_all(&repo, "initial commit");

        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        fs::write(vault_path.join("Idea.md"), "# idea\n").expect("drift note");

        let ledger = WriteLedger::new();
        let record_idea = || {
            ledger.record(WriteRecord {
                op: "create".to_string(),
                target: "Idea".to_string(),
                affected_paths: vec![vault_path.join("Idea.md")],
                summary: Some("capture the idea".to_string()),
                origin: super::super::message::WriteOrigin::web(),
                actor: super::super::message::WriteActor::person("anna"),
            });
        };
        record_idea();

        let outcome = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &ledger,
        )
        .expect("local history turn succeeds");
        assert_eq!(outcome, ManagedGitOutcome::Synchronized);

        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        assert_eq!(
            head.message().expect("commit message"),
            "hatchdoor: create \"Idea\" (1 file)\n\n\
             - create \"Idea\": anna: capture the idea\n\n\
             Hatchdoor-Origin: web"
        );
        assert!(ledger.take().is_empty(), "a committed batch is consumed");

        // ADR-49: a path the batch does not account for, here an edit made
        // outside Hatchdoor, is an unknown origin beside the recorded one.
        fs::write(vault_path.join("Idea.md"), "# idea\n\nmore\n").expect("recorded edit");
        fs::write(vault_path.join("By hand.md"), "# by hand\n").expect("outside edit");
        record_idea();
        run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &ledger,
        )
        .expect("second local history turn succeeds");
        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        assert_eq!(
            head.message().expect("commit message"),
            "hatchdoor: create \"Idea\" (1 file)\n\n\
             - create \"Idea\": anna: capture the idea\n\n\
             Hatchdoor-Origin: web\nHatchdoor-Origin: unknown"
        );
    }

    #[test]
    fn a_local_history_turn_with_nothing_to_commit_keeps_the_batch() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        fs::write(vault_path.join("Idea.md"), "# idea\n").expect("note");
        commit_all(&repo, "initial commit");

        let ledger = WriteLedger::new();
        ledger.record(WriteRecord {
            op: "create".to_string(),
            target: "Idea".to_string(),
            affected_paths: vec![vault_path.join("Idea.md")],
            summary: Some("already committed by someone else".to_string()),
            origin: super::super::message::WriteOrigin::web(),
            actor: super::super::message::WriteActor::person("anna"),
        });

        let outcome = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path,
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &ledger,
        )
        .expect("local history turn succeeds");

        assert_eq!(outcome, ManagedGitOutcome::UpToDate);
        assert_eq!(
            ledger.take().len(),
            1,
            "an idle turn must not swallow writes the next commit still owes a line to"
        );
    }

    /// `run_local_history_git_turn` is `dispatch_git_turn_with`'s
    /// `ExistingGit` + `VaultGitMode::LocalHistory` counterpart to
    /// `run_managed_git_turn`. The composed `vault_runtime` test exercises it
    /// through the full async dispatch path; this proves its own contract
    /// directly: repository root and Vault root differ, accumulated
    /// Vault-subtree drift lands in a new commit, and manual work sitting
    /// outside the Vault in the same enclosing checkout is left completely
    /// untouched rather than force-checked-out or swept in (issue #94's
    /// third and fourth acceptance criteria).
    #[test]
    fn run_local_history_git_turn_commits_contained_drift_and_leaves_outside_work_untouched() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        // A HEAD commit unrelated to the Vault, so the repository root and
        // Vault root genuinely differ and there is a parent to commit atop.
        fs::write(root.path().join("README.md"), "root readme").expect("root readme");
        commit_all(&repo, "initial commit");

        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        // Drift inside the Vault subtree, uncommitted before the turn runs.
        fs::write(vault_path.join("Idea.md"), "# idea\n").expect("drift note");
        // Manual work directly in the repository root, outside the Vault,
        // uncommitted: must never be staged, committed, or discarded.
        fs::write(root.path().join("outside.md"), "manual outside work").expect("outside file");

        let outcome = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path.clone(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect("local history turn succeeds");
        assert_eq!(outcome, ManagedGitOutcome::Synchronized);

        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        assert_eq!(head.parent_count(), 1, "exactly one new commit was made");
        let tree = head.tree().expect("tree");
        assert!(
            tree.get_path(Path::new("notes/Idea.md")).is_ok(),
            "the Vault-subtree drift was committed"
        );
        assert!(
            tree.get_path(Path::new("outside.md")).is_err(),
            "work outside the Vault must never be swept into Local history"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("outside.md")).expect("outside file survives"),
            "manual outside work",
            "manual outside work must survive byte-for-byte, never force-checked-out over"
        );
        let mut status_options = git2::StatusOptions::new();
        status_options
            .include_untracked(true)
            .recurse_untracked_dirs(true);
        assert!(
            repo.statuses(Some(&mut status_options))
                .expect("statuses")
                .iter()
                .any(|entry| entry.path().is_ok_and(|path| path == "outside.md")
                    && entry.status().contains(git2::Status::WT_NEW)),
            "the outside file remains untracked, exactly as the operator left it"
        );

        // A second turn with nothing new to commit reports UpToDate.
        let second = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path,
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect("second local history turn succeeds");
        assert_eq!(second, ManagedGitOutcome::UpToDate);
    }

    /// Direct proof of issue #94's fourth acceptance criterion for a tracked
    /// (not merely untracked) manual edit: an uncommitted change to a file
    /// already inside the Vault subtree is committed with its edited
    /// content, never reverted or discarded — there is no interrupted-merge
    /// hard reset in `GitMode::Local` (that recovery path is gated to
    /// `GitMode::Remote` in `commit_local`) to force-checkout over it.
    #[test]
    fn run_local_history_git_turn_preserves_an_uncommitted_tracked_edit_instead_of_discarding_it() {
        let root = tempfile::tempdir().expect("repository root");
        let repo = Repository::init(root.path()).expect("init repository");
        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");
        fs::write(vault_path.join("Idea.md"), "v1").expect("initial note content");
        commit_all(&repo, "initial commit");

        // A manual, uncommitted edit to the already-tracked file.
        fs::write(vault_path.join("Idea.md"), "v2 - manual edit").expect("manual edit");

        let outcome = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path,
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect("local history turn succeeds");
        assert_eq!(outcome, ManagedGitOutcome::Synchronized);

        let head = repo.head().expect("head").peel_to_commit().expect("commit");
        let committed = head
            .tree()
            .expect("tree")
            .get_path(Path::new("notes/Idea.md"))
            .expect("committed note")
            .to_object(&repo)
            .expect("note object")
            .peel_to_blob()
            .expect("note blob");
        assert_eq!(
            committed.content(),
            b"v2 - manual edit",
            "the manual edit was committed, not discarded or reverted to v1"
        );
    }

    #[test]
    fn run_local_history_git_turn_classifies_a_bare_repository_as_non_retryable() {
        // A bare repository has no working tree to version, so
        // `validate_local_repo`'s "repository is bare" check must reject it.
        let root = tempfile::tempdir().expect("bare repository directory");
        Repository::init_bare(root.path()).expect("init bare repository");
        let vault_path = root.path().join("notes");
        fs::create_dir(&vault_path).expect("notes directory");

        let error = run_local_history_git_turn(
            root.path().to_path_buf(),
            vault_path,
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
        .expect_err("bare repository has no working tree to version");
        assert_eq!(error.code(), "existing_git_local_history_validation_failed");
        assert!(!error.retryable());
    }

    fn local_turn(vault: &Path) -> Result<ManagedGitOutcome, VaultWorkError> {
        run_local_history_git_turn(
            vault.to_path_buf(),
            vault.to_path_buf(),
            "Test".to_string(),
            "test@example.invalid".to_string(),
            &WriteLedger::new(),
        )
    }

    fn assert_left_out(
        result: Result<ManagedGitOutcome, VaultWorkError>,
        code: &str,
        files: &[&str],
    ) {
        let error = result.expect_err("something was left out");
        assert_eq!(error.code(), code);
        assert!(!error.retryable());
        assert!(error.message().contains(files[0]), "{}", error.message());
        assert_eq!(
            error.detail(),
            Some(&VaultWorkErrorDetail::AffectedPaths(
                files.iter().map(|&file| file.to_owned()).collect()
            ))
        );
    }

    /// #969: libgit2 skips a folder it cannot open and calls its notes deleted.
    #[test]
    fn local_history_never_commits_notes_in_a_closed_folder_as_deleted() {
        use crate::git::changes::tests::{Closed, is_root};
        if is_root() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let repo = Repository::init(root.path()).expect("init");
        fs::create_dir_all(root.path().join("private/deep")).expect("folder");
        for note in ["private/deep/a.md", "Gone.md", "Closed.md"] {
            fs::write(root.path().join(note), "note\n").expect("note");
        }
        local_turn(root.path()).expect("first commit");
        let closed = [
            Closed::new(&root.path().join("private"), 0o000),
            Closed::new(&root.path().join("Closed.md"), 0o000),
        ];
        fs::remove_file(root.path().join("Gone.md")).expect("delete");
        fs::write(root.path().join("New.md"), "new\n").expect("new note");

        assert_left_out(
            local_turn(root.path()),
            "existing_git_local_history_unreadable_files",
            &["Closed.md", "private"],
        );

        assert_eq!(
            listed_at_head(&repo),
            ["Closed.md", "New.md", "private/deep/a.md"]
        );
        drop(closed);
        assert_eq!(local_turn(root.path()), Ok(ManagedGitOutcome::UpToDate));
        fs::remove_dir_all(root.path().join("private")).expect("really delete it");
        local_turn(root.path()).expect("commit the removal");
        assert_eq!(listed_at_head(&repo), ["Closed.md", "New.md"]);
    }

    /// #969: Git names such a folder `sub/`, which libgit2 cannot stage. Another
    /// one, whose `.git` is not a repository, is named the same way.
    #[test]
    fn a_repository_inside_the_vault_is_left_out_of_local_history() {
        for (make, replaces_a_file) in [
            ("commit", false),
            ("commit", true),
            ("init", false),
            ("init", true),
            ("broken", false),
        ] {
            let root = tempfile::tempdir().expect("root");
            let repo = Repository::init(root.path()).expect("init");
            let sub = root.path().join("sub");
            fs::write(root.path().join("Home.md"), "home\n").expect("note");
            if replaces_a_file {
                fs::write(&sub, "a file\n").expect("file");
            }
            local_turn(root.path()).expect("first commit");
            if replaces_a_file {
                fs::remove_file(&sub).expect("remove file");
            }
            fs::create_dir(&sub).expect("folder");
            fs::write(sub.join("Inner.md"), "inner\n").expect("inner note");
            match make {
                "broken" => fs::create_dir(sub.join(".git")).expect("empty .git"),
                _ => {
                    let inner = Repository::init(&sub).expect("inner repository");
                    if make == "commit" {
                        commit_all(&inner, "inner commit");
                    }
                }
            }
            for text in ["one\n", "two\n"] {
                fs::write(root.path().join("Home.md"), text).expect("edit");
                assert_left_out(
                    local_turn(root.path()),
                    "existing_git_local_history_nested_repository",
                    &["sub"],
                );
                assert_eq!(listed_at_head(&repo), ["Home.md"], "{make}");
                let head = repo.head().expect("head").peel_to_tree().expect("tree");
                let entry = head.get_path(Path::new("Home.md")).expect("note");
                assert_eq!(
                    repo.find_blob(entry.id()).expect("blob").content(),
                    text.as_bytes()
                );
            }
        }
    }

    /// #969: Git does not look inside a repository of its own, so notes of a
    /// Vault kept in one were never committed and nothing said so.
    #[test]
    fn a_vault_inside_a_nested_repository_is_told_nothing_is_committed() {
        for tracked in [false, true] {
            let root = tempfile::tempdir().expect("root");
            let repo = Repository::init(root.path()).expect("init");
            let sub = root.path().join("sub");
            let inner = Repository::init(&sub).expect("inner repository");
            fs::create_dir(sub.join("vault")).expect("vault");
            fs::write(sub.join("vault/Note.md"), "note\n").expect("note");
            commit_all(&inner, "inner commit");
            if tracked {
                let mut index = repo.index().expect("index");
                index.add_path(Path::new("sub")).expect("submodule");
                index.write().expect("write index");
                commit_all(&repo, "submodule");
            }

            assert_left_out(
                run_local_history_git_turn(
                    root.path().to_path_buf(),
                    sub.join("vault"),
                    "Test".to_string(),
                    "test@example.invalid".to_string(),
                    &WriteLedger::new(),
                ),
                "existing_git_local_history_nested_repository",
                &["sub"],
            );
        }
    }

    fn base_config(vault: &Path) -> GitConfig {
        GitConfig {
            repository_path: vault.to_path_buf(),
            vault_path: vault.to_path_buf(),
            mode: super::super::config::GitMode::Remote,
            remote: "origin".to_string(),
            branch: "main".to_string(),
            username: "hatchdoor".to_string(),
            token: "unused-local".to_string(),
            debounce_seconds: 30,
            author_name: "Hatchdoor".to_string(),
            author_email: "hatchdoor@localhost".to_string(),
        }
    }

    /// Create a bare "remote" plus a working clone on branch `main` with one commit,
    /// the remote named `origin`. Returns (tmp, work_dir, remote_dir).
    fn init_repo_with_remote() -> (TempDir, PathBuf, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let remote_dir = tmp.path().join("remote.git");
        Repository::init_bare(&remote_dir).unwrap();

        let work_dir = tmp.path().join("work");
        let repo = Repository::init(&work_dir).unwrap();
        // Force the initial branch to `main`.
        repo.set_head("refs/heads/main").unwrap();
        fs::write(work_dir.join("Home.md"), "# Home\n").unwrap();
        commit_all(&repo, "initial");
        repo.remote("origin", remote_dir.to_str().unwrap()).unwrap();
        // Push the initial commit so the remote has `main`.
        let mut remote = repo.find_remote("origin").unwrap();
        remote
            .push(&["refs/heads/main:refs/heads/main"], None)
            .unwrap();
        drop(remote);
        drop(repo);
        // A bare repository created by libgit2 can retain an unborn `master`
        // HEAD even after `main` is pushed. Point HEAD at the fixture branch so
        // follow-up clones reliably check out the commit on every host.
        Repository::open_bare(&remote_dir)
            .unwrap()
            .set_head("refs/heads/main")
            .unwrap();
        (tmp, work_dir, remote_dir)
    }

    fn commit_all(repo: &Repository, message: &str) {
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = Signature::now("Test", "test@localhost").unwrap();
        let parents: Vec<git2::Commit> = match repo.head().ok().and_then(|h| h.target()) {
            Some(oid) => vec![repo.find_commit(oid).unwrap()],
            None => vec![],
        };
        let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parent_refs)
            .unwrap();
    }

    #[test]
    fn validate_accepts_well_formed_repo() {
        let (_tmp, work, _remote) = init_repo_with_remote();
        let config = base_config(&work);
        assert!(validate_repo(&config).is_ok());
    }

    #[test]
    fn validate_rejects_non_repo() {
        let tmp = TempDir::new().unwrap();
        let config = base_config(tmp.path());
        let err = validate_repo(&config).unwrap_err();
        assert!(matches!(err, GitError::Validation(_)));
    }

    #[test]
    fn validate_rejects_wrong_branch() {
        let (_tmp, work, _remote) = init_repo_with_remote();
        let mut config = base_config(&work);
        config.branch = "release".to_string();
        let err = validate_repo(&config).unwrap_err();
        assert!(matches!(err, GitError::Validation(_)));
    }

    #[test]
    fn local_mode_initializes_and_commits_without_a_remote() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();
        let cache_db_path = vault.join("data/cache/hatchdoor-cache.sqlite3");
        let settings_file_path = vault.join("data/cache/settings.json");
        init_local_repo(&config, &cache_db_path, &settings_file_path)
            .expect("initialize local history");
        std::fs::write(vault.join("Home.md"), "# Home\n").unwrap();

        let outcome = commit_local(&config, &[vault.join("Home.md")], |_| {
            "hatchdoor: local Home".to_string()
        })
        .expect("commit locally");
        assert!(outcome.committed);
        assert!(vault.join(".git").exists());
        assert_eq!(
            std::fs::read_to_string(vault.join(".gitignore")).unwrap(),
            "data/cache/hatchdoor-cache.sqlite3\ndata/cache/settings.json\n"
        );
    }

    #[test]
    fn init_local_repo_appends_to_an_existing_gitignore_instead_of_skipping_it() {
        // Issue #61: a vault that already has its own .gitignore must not end
        // up committing the cache database just because Hatchdoor declined to
        // touch a file that already existed.
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        std::fs::write(vault.join(".gitignore"), "*.tmp\n").unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();

        let cache_db_path = vault.join("data/cache/hatchdoor-cache.sqlite3");
        let settings_file_path = vault.join("data/cache/settings.json");
        init_local_repo(&config, &cache_db_path, &settings_file_path)
            .expect("initialize local history");

        let contents = std::fs::read_to_string(vault.join(".gitignore")).unwrap();
        assert!(contents.contains("*.tmp"), "kept the operator's own entry");
        assert!(
            contents.contains("data/cache/hatchdoor-cache.sqlite3"),
            "appended the cache database entry: {contents}"
        );
        assert!(
            contents.contains("data/cache/settings.json"),
            "appended the settings file entry: {contents}"
        );
    }

    #[test]
    fn one_turn_commits_a_whole_batch_of_writes_as_a_single_commit() {
        // #177's "ONE Git commit covers the whole batch" acceptance criterion.
        // `batch` itself contains no Git handling by design: it writes Markdown
        // exactly as the standalone tools do, and holds each touched Vault's
        // mutation lock for the whole call so a sync turn cannot run between two
        // of its items. What that buys is asserted here, at the layer that
        // actually makes commits — a turn finding N dirty files makes one commit
        // carrying all N, never one per file.
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();
        init_local_repo(
            &config,
            &vault.join("data/cache/hatchdoor-cache.sqlite3"),
            &vault.join("data/cache/settings.json"),
        )
        .expect("initialize local history");

        // A first turn, so the batch below has a parent commit to hang from.
        std::fs::write(vault.join("Home.md"), "# Home\n").unwrap();
        commit_local(&config, &[], |_| "hatchdoor: seed".to_string()).expect("seed commit");
        let before = Repository::open(&vault)
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id();

        // Stand in for one batch call: several note writes, no turn between them.
        std::fs::create_dir_all(vault.join("Inbox")).unwrap();
        for (path, contents) in [
            ("Inbox/One.md", "# One\n"),
            ("Inbox/Two.md", "# Two\n"),
            ("Inbox/Three.md", "# Three\n"),
        ] {
            std::fs::write(vault.join(path), contents).unwrap();
        }

        let outcome = commit_local(&config, &[], |_| "hatchdoor: batch".to_string())
            .expect("commit the batch");
        assert!(outcome.committed);

        let repo = Repository::open(&vault).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(
            head.parent(0).unwrap().id(),
            before,
            "the batch must add exactly one commit, not one per written note"
        );

        let tree = head.tree().unwrap();
        for path in ["Inbox/One.md", "Inbox/Two.md", "Inbox/Three.md"] {
            assert!(
                tree.get_path(Path::new(path)).is_ok(),
                "{path} must be inside that single commit"
            );
        }
    }

    #[test]
    fn init_local_repo_ignores_nothing_when_cache_and_settings_live_outside_the_vault() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();

        let outside = temp.path().join("data/cache/hatchdoor-cache.sqlite3");
        let outside_settings = temp.path().join("data/cache/settings.json");
        init_local_repo(&config, &outside, &outside_settings).expect("initialize local history");

        assert!(
            !vault.join(".gitignore").exists(),
            "nothing inside the vault needs ignoring"
        );
    }

    #[test]
    fn init_local_repo_ignores_exact_root_and_nested_generated_sidecars() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();

        let root_cache = vault.join(".hatchdoor-cache.sqlite3");
        let root_settings = vault.join(".hatchdoor-settings.json");
        init_local_repo(&config, &root_cache, &root_settings).expect("initialize root sidecars");

        let root_ignore = std::fs::read_to_string(vault.join(".gitignore")).unwrap();
        let entries: std::collections::HashSet<_> =
            root_ignore.lines().map(str::to_owned).collect();
        assert!(entries.contains(".hatchdoor-cache.sqlite3"));
        assert!(entries.contains(".hatchdoor-settings.json"));

        let nested_vault = temp.path().join("nested-vault");
        std::fs::create_dir(&nested_vault).unwrap();
        let mut nested_config = base_config(&nested_vault);
        nested_config.mode = GitMode::Local;
        nested_config.token.clear();
        let nested_cache = nested_vault.join(".hatchdoor/cache/cache.sqlite3");
        let nested_settings = nested_vault.join(".hatchdoor/settings.json");
        init_local_repo(&nested_config, &nested_cache, &nested_settings)
            .expect("initialize nested sidecars");

        let nested_ignore = std::fs::read_to_string(nested_vault.join(".gitignore")).unwrap();
        let entries: std::collections::HashSet<_> =
            nested_ignore.lines().map(str::to_owned).collect();
        assert!(entries.contains(".hatchdoor/cache/cache.sqlite3"));
        assert!(entries.contains(".hatchdoor/settings.json"));
        assert!(
            !entries.contains(".hatchdoor/cache/"),
            "a generated database must not hide unrelated user files in its directory"
        );
    }

    #[test]
    fn init_local_repo_ignores_only_literal_configured_sidecars_with_git_metacharacters() {
        let temp = TempDir::new().unwrap();
        let root_vault = temp.path().join("root-vault");
        std::fs::create_dir(&root_vault).unwrap();
        let mut root_config = base_config(&root_vault);
        root_config.mode = GitMode::Local;
        root_config.token.clear();
        let root_cache = root_vault.join("cache*.sqlite3");
        let root_settings = root_vault.join("settings[old].json");
        init_local_repo(&root_config, &root_cache, &root_settings).expect("initialize root");
        let root_repo = Repository::open(&root_vault).expect("open root repository");
        assert_git_ignore_exact(
            &root_repo,
            std::path::Path::new("cache*.sqlite3"),
            std::path::Path::new("cachex.sqlite3"),
        );
        assert_git_ignore_exact(
            &root_repo,
            std::path::Path::new("settings[old].json"),
            std::path::Path::new("settingsold.json"),
        );

        let nested_vault = temp.path().join("nested-vault");
        let nested_dir = nested_vault.join("#sidecars");
        std::fs::create_dir(&nested_vault).unwrap();
        std::fs::create_dir(&nested_dir).unwrap();
        let mut nested_config = base_config(&nested_vault);
        nested_config.mode = GitMode::Local;
        nested_config.token.clear();
        let nested_cache = nested_dir.join("cache?.sqlite3");
        let nested_settings = nested_dir.join("!settings.json");
        init_local_repo(&nested_config, &nested_cache, &nested_settings)
            .expect("initialize nested");
        let nested_repo = Repository::open(&nested_vault).expect("open nested repository");
        assert_git_ignore_exact(
            &nested_repo,
            std::path::Path::new("#sidecars/cache?.sqlite3"),
            std::path::Path::new("#sidecars/cachex.sqlite3"),
        );
        assert_git_ignore_exact(
            &nested_repo,
            std::path::Path::new("#sidecars/!settings.json"),
            std::path::Path::new("#sidecars/xsettings.json"),
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn init_local_repo_escapes_backslashes_in_configured_sidecars() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let mut config = base_config(&vault);
        config.mode = GitMode::Local;
        config.token.clear();
        let cache = vault.join(r"cache\generated.sqlite3");
        let settings = vault.join(r"settings\generated.json");
        init_local_repo(&config, &cache, &settings).expect("initialize local history");

        let repo = Repository::open(&vault).expect("open repository");
        assert_git_ignore_exact(
            &repo,
            std::path::Path::new(r"cache\generated.sqlite3"),
            std::path::Path::new("cachegenerated.sqlite3"),
        );
        assert_git_ignore_exact(
            &repo,
            std::path::Path::new(r"settings\generated.json"),
            std::path::Path::new("settingsgenerated.json"),
        );
    }

    fn assert_git_ignore_exact(repo: &Repository, generated: &Path, adjacent_user_file: &Path) {
        assert!(
            repo.status_should_ignore(generated)
                .expect("evaluate generated sidecar ignore"),
            "configured generated sidecar '{}' must be ignored",
            generated.display()
        );
        assert!(
            !repo
                .status_should_ignore(adjacent_user_file)
                .expect("evaluate adjacent user file ignore"),
            "adjacent user file '{}' must not match the generated-sidecar pattern",
            adjacent_user_file.display()
        );
    }
}
