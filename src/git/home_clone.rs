//! A clone Hatchdoor makes in somebody's home folder (ADR-60 decision 7).
//!
//! The Vault list holds it as an existing Git checkout with its path, so every
//! sync after the first is that of any existing checkout. Only the first
//! download is here. Until it is done the folder is an empty repository that
//! says so in a mark of its own, and Hatchdoor downloads into it. An
//! interrupted download goes on at the next turn, with what already came in.
//!
//! A clone in the state folder is `managed_checkout`'s.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use git2::build::CheckoutBuilder;

use super::managed_checkout::{
    ManagedCheckoutError, ManagedHttpsCredentials, classify_clone_error, contained_vault_path,
    is_safe_managed_repository_url,
};

/// In the repository's own `.git`, where neither a note nor a commit reaches.
/// Empty until there is a commit whose files are being written, and then its ID.
const TO_DOWNLOAD: &str = "hatchdoor-to-download";

/// Make the empty folder `repository` the place of a clone still to come. The
/// Vault's subfolder is made in it too, since the Vault list takes no Vault
/// whose folder is not there.
pub fn prepare(repository: &Path, vault_subdirectory: Option<&Path>) -> io::Result<()> {
    // The mark comes first, so that a stop never leaves a repository here that
    // looks like somebody's own.
    let git = repository.join(".git");
    fs::create_dir_all(&git)?;
    fs::write(git.join(TO_DOWNLOAD), b"")?;
    git2::Repository::init(repository).map_err(io::Error::other)?;
    match vault_subdirectory {
        Some(subdirectory) => fs::create_dir_all(repository.join(subdirectory)),
        None => Ok(()),
    }
}

/// Whether `repository` still waits for its first download.
pub fn is_to_download(repository: &Path) -> bool {
    repository.join(".git").join(TO_DOWNLOAD).exists()
}

/// The address the clone at `repository` came from.
pub fn remote_of(repository: &Path) -> Option<String> {
    let repository = git2::Repository::open(repository).ok()?;
    let origin = repository.find_remote("origin").ok()?;
    origin.url().ok().map(str::to_string)
}

/// Whether the clone at `repository` is already one of this address, on this
/// branch when one is asked for.
pub fn is_of(repository: &Path, repository_url: &str, branch: Option<&str>) -> bool {
    let checked_out = || {
        let repository = git2::Repository::open(repository).ok()?;
        let head = repository.head().ok()?;
        head.shorthand().ok().map(str::to_string)
    };
    remote_of(repository).as_deref() == Some(repository_url)
        && branch.is_none_or(|branch| checked_out().as_deref() == Some(branch))
}

/// Whether there is more in the `.git` of `folder` than a stop right after it
/// was made leaves.
pub(super) fn has_a_repository(folder: &Path) -> bool {
    fs::read_dir(folder.join(".git")).is_ok_and(|mut inside| inside.next().is_some())
}

/// The Vault is no longer to come from a remote, so nothing is downloaded any
/// more, and the empty repository is its own.
pub fn give_up_download(repository: &Path) -> io::Result<()> {
    match fs::remove_file(repository.join(".git").join(TO_DOWNLOAD)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Whether `repository` is as [`prepare`] left it: no download has written a
/// file there, and nobody else has put anything in it.
pub fn is_untouched(repository: &Path, vault_subdirectory: Option<&Path>) -> bool {
    let mut folder = repository.to_path_buf();
    let mut subfolders = vault_subdirectory.into_iter().flat_map(Path::components);
    loop {
        let made = subfolders.next();
        let is_ours = |name: &OsStr| {
            made.is_some_and(|made| made.as_os_str() == name)
                || (folder == repository && name == ".git")
        };
        let Ok(mut inside) = fs::read_dir(&folder) else {
            return false;
        };
        if !inside.all(|entry| entry.is_ok_and(|entry| is_ours(&entry.file_name()))) {
            return false;
        }
        match made {
            Some(made) => folder.push(made),
            None => return is_to_download(repository),
        }
    }
}

/// Remove what [`prepare`] made in `repository`, and what an unfinished
/// download added to it. Any other file stays, and so does the folder then.
pub fn discard(repository: &Path, vault_subdirectory: Option<&Path>) -> io::Result<()> {
    let git = repository.join(".git");
    if fs::symlink_metadata(&git).is_ok_and(|about| about.is_symlink()) {
        return Err(io::Error::other(format!("'{}' is a link", git.display())));
    }
    if is_to_download(repository) {
        remove_unfinished_files(repository)?;
        // The mark goes last, and says nothing of a commit from here on: after
        // a stop this can begin again.
        let mark = git.join(TO_DOWNLOAD);
        fs::write(&mark, b"")?;
        for entry in fs::read_dir(&git)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else if entry.path() != mark {
                fs::remove_file(entry.path())?;
            }
        }
        fs::remove_file(mark)?;
    }
    // Nothing but an empty one, which a stop can leave too.
    let _ = fs::remove_dir(git);
    remove_empty_folders(repository, vault_subdirectory);
    Ok(())
}

/// Remove the files an unfinished download had written. Kept, they would go
/// to the next remote of the folder with the first commit there.
fn remove_unfinished_files(folder: &Path) -> io::Result<()> {
    let begun = fs::read_to_string(folder.join(".git").join(TO_DOWNLOAD))?;
    let Ok(commit) = git2::Oid::from_str(begun.trim()) else {
        return Ok(());
    };
    let repository = git2::Repository::open(folder).map_err(io::Error::other)?;
    let tree = repository
        .find_commit(commit)
        .and_then(|commit| commit.tree())
        .map_err(io::Error::other)?;
    let mut folders = Vec::new();
    let mut failed = None;
    tree.walk(git2::TreeWalkMode::PreOrder, |parent, entry| {
        let path = place_of(folder, parent, entry);
        if entry.kind() == Some(git2::ObjectType::Tree) {
            // Through a link it would be somebody else's file.
            if !fs::symlink_metadata(&path).is_ok_and(|there| there.is_dir()) {
                return git2::TreeWalkResult::Skip;
            }
            folders.push(path);
        } else if is_its_own(&repository, &path, entry) == Some(true)
            && let Err(error) = fs::remove_file(&path)
            && error.kind() != io::ErrorKind::NotFound
        {
            failed = Some(error);
            return git2::TreeWalkResult::Abort;
        }
        git2::TreeWalkResult::Ok
    })
    .map_err(|error| failed.take().unwrap_or_else(|| io::Error::other(error)))?;
    for made in folders.iter().rev() {
        // One that holds something else stays.
        let _ = fs::remove_dir(made);
    }
    Ok(())
}

/// Remove the folders of `subdirectory` that hold nothing, the deepest first.
fn remove_empty_folders(repository: &Path, subdirectory: Option<&Path>) {
    let folders = subdirectory.iter().flat_map(|folder| folder.ancestors());
    for folder in folders.filter(|folder| !folder.as_os_str().is_empty()) {
        // One that holds something is not empty, and that is all this asks.
        let _ = fs::remove_dir(repository.join(folder));
    }
}

/// What a first download needs.
pub struct FirstDownload<'a> {
    pub repository: &'a Path,
    pub repository_url: &'a str,
    /// `None` takes the branch the remote opens on.
    pub branch: Option<&'a str>,
    pub vault_subdirectory: Option<&'a Path>,
    pub credentials: Option<&'a ManagedHttpsCredentials>,
}

/// Download the remote into the folder [`prepare`] made. Blocking.
pub fn download(asked: &FirstDownload<'_>) -> Result<(), ManagedCheckoutError> {
    if !is_safe_managed_repository_url(asked.repository_url) {
        return Err(ManagedCheckoutError::UnsafeRepositoryUrl);
    }
    let not_ours = |_| ManagedCheckoutError::ValidationFailed;
    let repository = git2::Repository::open(asked.repository).map_err(not_ours)?;
    let branch = fetch(&repository, asked)?;
    let commit = repository
        .find_reference(&format!("refs/remotes/origin/{branch}"))
        .and_then(|reference| reference.peel_to_commit())
        .map_err(|error| match error.code() {
            git2::ErrorCode::NotFound => ManagedCheckoutError::BranchNotFound,
            _ => ManagedCheckoutError::CloneFailed,
        })?;
    // Asked of the commit, before a file of it is on disk.
    if let Some(subdirectory) = asked.vault_subdirectory {
        let tree = commit.tree().map_err(not_ours)?;
        if !is_a_folder_of(&tree, subdirectory) {
            return Err(ManagedCheckoutError::ValidationFailed);
        }
    }
    let begins = (|| {
        let mark = repository.path().join(TO_DOWNLOAD);
        let commit = commit.id().to_string();
        // Another commit than the one a stop left half written.
        if fs::read_to_string(&mark)? != commit {
            remove_unfinished_files(asked.repository)?;
        }
        fs::write(mark, commit)
    })();
    begins.map_err(|_: io::Error| ManagedCheckoutError::ValidationFailed)?;

    remove_empty_folders(asked.repository, asked.vault_subdirectory);
    let checked_out = check_out(&repository, &commit, &branch)
        .map_err(not_ours)
        .and_then(|()| {
            let root = asked
                .repository
                .canonicalize()
                .map_err(|_| ManagedCheckoutError::ValidationFailed)?;
            contained_vault_path(&root, asked.vault_subdirectory)
        });
    if let Err(error) = checked_out {
        // As before, so that the Vault can still be turned off and on.
        if let Some(subdirectory) = asked.vault_subdirectory {
            let _ = fs::create_dir_all(asked.repository.join(subdirectory));
        }
        return Err(error);
    }
    fs::remove_file(repository.path().join(TO_DOWNLOAD))
        .map_err(|_| ManagedCheckoutError::ValidationFailed)
}

/// Whether `subdirectory` is a folder of `tree` all the way down. A symbolic
/// link on the way is none, wherever it leads: a remote chooses what is in its
/// tree, and a Vault is never outside its clone.
fn is_a_folder_of(tree: &git2::Tree<'_>, subdirectory: &Path) -> bool {
    let on_the_way = subdirectory.ancestors();
    on_the_way
        .filter(|folder| !folder.as_os_str().is_empty())
        .all(|folder| {
            tree.get_path(folder)
                .is_ok_and(|entry| entry.kind() == Some(git2::ObjectType::Tree))
        })
}

/// Fetch every branch, as a clone does, and say which one to check out.
fn fetch(
    repository: &git2::Repository,
    asked: &FirstDownload<'_>,
) -> Result<String, ManagedCheckoutError> {
    super::bound_network_waits();
    let mut callbacks = git2::RemoteCallbacks::new();
    let offers = asked.credentials.map(|credentials| {
        super::offer_credentials_once(
            &mut callbacks,
            asked.repository_url,
            credentials.username.clone(),
            credentials.token.clone(),
        )
    });
    let mut options = git2::FetchOptions::new();
    options.remote_callbacks(callbacks);
    let fetched = (|| {
        // Left by a download that was cut short, of the same address or of
        // the one before it.
        if repository.find_remote("origin").is_ok() {
            repository.remote_set_url("origin", asked.repository_url)?;
        } else {
            repository.remote("origin", asked.repository_url)?;
        }
        let mut remote = repository.find_remote("origin")?;
        remote.fetch::<&str>(&[], Some(&mut options), None)?;
        Ok(remote)
    })();
    let remote = fetched.map_err(|error: git2::Error| {
        classify_clone_error(&error, offers.as_ref(), asked.branch.is_some())
    })?;
    if let Some(branch) = asked.branch {
        return Ok(branch.to_string());
    }
    // A remote without a commit has none.
    remote
        .default_branch()
        .ok()
        .and_then(|name| {
            let name = name.as_str().ok()?;
            Some(name.strip_prefix("refs/heads/")?.to_string())
        })
        .ok_or(ManagedCheckoutError::ValidationFailed)
}

/// Write the files of `commit`, and leave `branch` checked out. Files go first:
/// while no branch is, none of them counts as changed, so a download that was
/// cut short here goes on. Nothing that is in the folder is written over.
fn check_out(
    repository: &git2::Repository,
    commit: &git2::Commit<'_>,
    branch: &str,
) -> Result<(), git2::Error> {
    let safely = repository.checkout_tree(commit.as_object(), Some(CheckoutBuilder::new().safe()));
    if let Err(error) = safely {
        if !holds_only_its_own(repository, &commit.tree()?)? {
            return Err(error);
        }
        repository.checkout_tree(commit.as_object(), Some(CheckoutBuilder::new().force()))?;
    }
    repository.reference(
        &format!("refs/heads/{branch}"),
        commit.id(),
        true,
        "first download",
    )?;
    repository
        .find_branch(branch, git2::BranchType::Local)?
        .set_upstream(Some(&format!("origin/{branch}")))?;
    repository.set_head(&format!("refs/heads/{branch}"))
}

/// Whether what stands in the folder where a file of `tree` goes is that file,
/// or the beginning of it: what a download that was cut short had written.
fn holds_only_its_own(
    repository: &git2::Repository,
    tree: &git2::Tree<'_>,
) -> Result<bool, git2::Error> {
    let Some(folder) = repository.workdir() else {
        return Ok(false);
    };
    let mut only_its_own = true;
    tree.walk(git2::TreeWalkMode::PreOrder, |parent, entry| {
        let path = place_of(folder, parent, entry);
        only_its_own = only_its_own && is_its_own(repository, &path, entry).unwrap_or(false);
        if only_its_own {
            git2::TreeWalkResult::Ok
        } else {
            git2::TreeWalkResult::Abort
        }
    })
    .or_else(|error| if only_its_own { Err(error) } else { Ok(()) })?;
    Ok(only_its_own)
}

fn place_of(folder: &Path, parent: &str, entry: &git2::TreeEntry<'_>) -> PathBuf {
    folder
        .join(parent)
        .join(OsStr::from_bytes(entry.name_bytes()))
}

/// The same for the one `entry` whose place is `path`. `None` when that cannot
/// be read.
fn is_its_own(
    repository: &git2::Repository,
    path: &Path,
    entry: &git2::TreeEntry<'_>,
) -> Option<bool> {
    let Ok(there) = fs::symlink_metadata(path) else {
        return Some(true);
    };
    if entry.kind() != Some(git2::ObjectType::Blob) {
        return Some(there.is_dir());
    }
    let blob = entry.to_object(repository).ok()?.into_blob().ok()?;
    if there.is_symlink() {
        let target = fs::read_link(path).ok()?;
        return Some(target.as_os_str().as_bytes() == blob.content());
    }
    Some(
        there.is_file()
            && without_line_ends(blob.content())
                .starts_with(&without_line_ends(&fs::read(path).ok()?)),
    )
}

/// A checkout can write other line ends than the commit has, as
/// `.gitattributes` says.
fn without_line_ends(text: &[u8]) -> Vec<u8> {
    text.iter().copied().filter(|byte| *byte != b'\r').collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A remote with one commit on `main`, holding `Home.md` and
    /// `notes/Plan.md`.
    fn remote(root: &TempDir) -> String {
        let source = root.path().join("source");
        fs::create_dir_all(source.join("notes")).expect("folder");
        fs::write(source.join("Home.md"), "# Home\n").expect("note");
        fs::write(source.join("notes/Plan.md"), "beans\n").expect("note");
        let repository = git2::Repository::init(&source).expect("repository");
        let mut index = repository.index().expect("index");
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .expect("add");
        let tree = index.write_tree().expect("tree");
        let tree = repository.find_tree(tree).expect("tree");
        let who = git2::Signature::now("Test", "test@example.com").expect("signature");
        repository
            .commit(Some("refs/heads/main"), &who, &who, "first", &tree, &[])
            .expect("commit");
        repository.set_head("refs/heads/main").expect("head");
        source.display().to_string()
    }

    fn placed(root: &TempDir, subdirectory: Option<&Path>) -> std::path::PathBuf {
        let folder = root.path().join("home/Garden");
        fs::create_dir_all(&folder).expect("folder");
        prepare(&folder, subdirectory).expect("prepare");
        folder
    }

    fn asking<'a>(folder: &'a Path, url: &'a str) -> FirstDownload<'a> {
        FirstDownload {
            repository: folder,
            repository_url: url,
            branch: None,
            vault_subdirectory: None,
            credentials: None,
        }
    }

    #[test]
    fn the_first_download_leaves_an_ordinary_checkout() {
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        let folder = placed(&root, None);
        assert!(is_to_download(&folder));

        download(&asking(&folder, &url)).expect("download");
        assert!(!is_to_download(&folder));
        assert_eq!(
            fs::read_to_string(folder.join("notes/Plan.md")).expect("note"),
            "beans\n"
        );
        let repository = git2::Repository::open(&folder).expect("repository");
        assert_eq!(repository.head().expect("head").shorthand(), Ok("main"));
        assert_eq!(repository.statuses(None).expect("status").len(), 0);
    }

    #[test]
    fn a_download_cut_short_while_it_wrote_files_goes_on() {
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        let folder = placed(&root, None);
        fs::write(folder.join("Home.md"), "# Home\n").expect("the file it had written");
        fs::create_dir(folder.join("notes")).expect("folder");
        fs::write(folder.join("notes/Plan.md"), "be").expect("the file it was writing");
        download(&asking(&folder, &url)).expect("download");
        let repository = git2::Repository::open(&folder).expect("repository");
        assert_eq!(repository.statuses(None).expect("status").len(), 0);
    }

    #[test]
    fn a_file_somebody_put_in_the_folder_is_not_written_over() {
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        let folder = placed(&root, None);
        fs::write(folder.join("Home.md"), "mine\n").expect("file");
        assert_eq!(
            download(&asking(&folder, &url)),
            Err(ManagedCheckoutError::ValidationFailed)
        );
        assert_eq!(
            fs::read_to_string(folder.join("Home.md")).expect("file"),
            "mine\n"
        );
        assert!(is_to_download(&folder));
    }

    #[test]
    fn a_subfolder_or_branch_the_remote_does_not_have_downloads_nothing() {
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        let subdirectory = Path::new("plans/old");
        let folder = placed(&root, Some(subdirectory));
        let wrong_folder = FirstDownload {
            vault_subdirectory: Some(subdirectory),
            ..asking(&folder, &url)
        };
        assert_eq!(
            download(&wrong_folder),
            Err(ManagedCheckoutError::ValidationFailed)
        );
        assert!(folder.join(subdirectory).is_dir());
        assert!(!folder.join("Home.md").exists());
        let wrong_branch = FirstDownload {
            branch: Some("trunk"),
            ..asking(&folder, &url)
        };
        assert_eq!(
            download(&wrong_branch),
            Err(ManagedCheckoutError::BranchNotFound)
        );

        discard(&folder, Some(subdirectory)).expect("discard");
        assert_eq!(fs::read_dir(&folder).expect("folder").count(), 0);
    }

    /// One more commit on `main` of the remote that [`remote`] made.
    fn commit_all(url: &str) {
        let repository = git2::Repository::open(url).expect("repository");
        let mut index = repository.index().expect("index");
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .expect("add");
        index.update_all(["*"], None).expect("remove");
        let tree = index.write_tree().expect("tree");
        let tree = repository.find_tree(tree).expect("tree");
        let who = git2::Signature::now("Test", "test@example.com").expect("signature");
        let head = repository.head().expect("head").peel_to_commit();
        repository
            .commit(
                Some("HEAD"),
                &who,
                &who,
                "more",
                &tree,
                &[&head.expect("commit")],
            )
            .expect("commit");
    }

    #[test]
    fn a_subfolder_that_is_or_goes_through_a_link_is_refused_before_a_file_is_written() {
        let root = TempDir::new().expect("folder");
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir_all(elsewhere.join("deeper")).expect("folder");
        let url = remote(&root);
        std::os::unix::fs::symlink(&elsewhere, Path::new(&url).join("away")).expect("link");
        std::os::unix::fs::symlink("notes", Path::new(&url).join("near")).expect("link");
        commit_all(&url);
        for subdirectory in ["away", "away/deeper", "near", "Home.md"] {
            let subdirectory = Path::new(subdirectory);
            let folder = placed(&root, Some(subdirectory));
            let asked = FirstDownload {
                vault_subdirectory: Some(subdirectory),
                ..asking(&folder, &url)
            };
            assert_eq!(
                download(&asked),
                Err(ManagedCheckoutError::ValidationFailed),
                "{subdirectory:?}"
            );
            let inside = fs::symlink_metadata(folder.join(subdirectory)).expect("still there");
            assert!(inside.is_dir(), "{subdirectory:?}");
            assert!(!folder.join("notes").exists());
            discard(&folder, Some(subdirectory)).expect("discard");
            fs::remove_dir(&folder).expect("empty");
        }
    }

    #[test]
    fn a_later_commit_cannot_lead_the_vault_out_of_its_clone() {
        use crate::vault_registry::VaultGitMode;
        let root = TempDir::new().expect("folder");
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir(&elsewhere).expect("folder");
        let url = remote(&root);
        let folder = placed(&root, Some(Path::new("notes")));
        let turn = |mode| {
            crate::git::run_existing_git_remote_turn(
                folder.clone(),
                folder.join("notes"),
                Some(url.clone()),
                None,
                mode,
                None,
                "Test".to_string(),
                "test@example.com".to_string(),
                &Default::default(),
            )
        };
        turn(VaultGitMode::TwoWay).expect("the first download");
        fs::remove_dir_all(Path::new(&url).join("notes")).expect("remove");
        std::os::unix::fs::symlink(&elsewhere, Path::new(&url).join("notes")).expect("link");
        commit_all(&url);
        for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
            turn(mode).expect_err("the Vault would be somewhere else");
            assert!(folder.join("notes/Plan.md").is_file(), "{mode:?}");
        }
        // By way of a second link too.
        let notes = Path::new(&url).join("notes");
        fs::remove_file(&notes).expect("remove");
        std::os::unix::fs::symlink("./out", &notes).expect("link");
        std::os::unix::fs::symlink("../elsewhere", Path::new(&url).join("out")).expect("link");
        commit_all(&url);
        turn(VaultGitMode::TwoWay).expect_err("the Vault would be somewhere else");
        assert!(folder.join("notes/Plan.md").is_file());

        // Nor into Git's own folder, to a file, or to nothing.
        for target in [".git", ".git/refs", "Home.md", "nowhere"] {
            fs::remove_file(&notes).expect("remove");
            std::os::unix::fs::symlink(target, &notes).expect("link");
            commit_all(&url);
            turn(VaultGitMode::TwoWay).expect_err(target);
            assert!(folder.join("notes/Plan.md").is_file(), "{target}");
        }

        // One that stays inside is as good as a folder.
        fs::remove_file(&notes).expect("remove");
        fs::create_dir(Path::new(&url).join("pages")).expect("folder");
        fs::write(Path::new(&url).join("pages/Plan.md"), "peas\n").expect("note");
        std::os::unix::fs::symlink("pages", &notes).expect("link");
        commit_all(&url);
        turn(VaultGitMode::TwoWay).expect("it is inside");
        assert_eq!(
            fs::read_to_string(folder.join("notes/Plan.md")).expect("note"),
            "peas\n"
        );
    }

    #[test]
    fn what_an_unfinished_download_wrote_goes_with_it_and_nothing_else() {
        use std::os::unix::fs::PermissionsExt;
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        // Not on disk as they are in the commit.
        fs::write(
            Path::new(&url).join(".gitattributes"),
            "*.md text eol=crlf\n",
        )
        .expect("file");
        commit_all(&url);
        let folder = placed(&root, None);
        let closed = folder.join("notes");
        fs::create_dir(&closed).expect("folder");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o555)).expect("closed");
        download(&asking(&folder, &url)).expect_err("it cannot write there");
        assert_eq!(
            fs::read_to_string(folder.join("Home.md")).expect("it had begun"),
            "# Home\r\n"
        );
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("open");
        fs::write(folder.join("mine.md"), "mine").expect("file");

        discard(&folder, None).expect("discard");
        assert!(!folder.join("Home.md").exists());
        assert!(!closed.exists());
        assert!(folder.join("mine.md").is_file());
    }

    #[test]
    fn a_subfolder_of_the_remote_is_there_after_the_download() {
        let root = TempDir::new().expect("folder");
        let url = remote(&root);
        let folder = placed(&root, Some(Path::new("notes")));
        download(&FirstDownload {
            vault_subdirectory: Some(Path::new("notes")),
            ..asking(&folder, &url)
        })
        .expect("download");
        assert!(folder.join("notes/Plan.md").is_file());
    }

    /// A stop can come after each thing either of them does.
    #[test]
    fn a_half_made_or_half_removed_place_can_still_be_removed() {
        let root = TempDir::new().expect("folder");
        let begun = root.path().join("begun");
        fs::create_dir_all(begun.join(".git")).expect("folder");
        discard(&begun, None).expect("discard");
        assert_eq!(fs::read_dir(&begun).expect("folder").count(), 0);

        let folder = placed(&root, None);
        fs::remove_file(folder.join(".git/HEAD")).expect("half removed");
        fs::remove_dir_all(folder.join(".git/objects")).expect("half removed");
        discard(&folder, None).expect("discard");
        assert_eq!(fs::read_dir(&folder).expect("folder").count(), 0);
    }

    #[test]
    fn a_link_to_a_place_still_to_be_downloaded_is_not_followed() {
        let root = TempDir::new().expect("folder");
        let folder = placed(&root, None);
        let other = root.path().join("other");
        fs::create_dir(&other).expect("folder");
        std::os::unix::fs::symlink(folder.join(".git"), other.join(".git")).expect("link");
        discard(&other, None).expect_err("a link");
        assert!(folder.join(".git/HEAD").is_file());
    }
}
