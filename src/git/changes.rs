//! What a Git turn takes in from the working tree: which files changed, how each
//! one is staged, and which are left out and named instead. Shared by Local
//! history and both remote modes, so they agree on what counts as a change.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Path, PathBuf};

use git2::{IndexEntry, Repository};

use super::path_from_bytes;
use super::sync::{is_skip_worktree, skip_worktree_paths, touches_any, written_at};

/// What the disk says about a path. Only [`OnDisk::Gone`] proves that a tracked
/// file was removed: a folder without permission, or on a failing mount, says
/// nothing about the files in it (#969).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum OnDisk {
    /// Something Git tracks is at the path itself: a file, a folder, or a
    /// symbolic link, whatever it leads to.
    Here,
    /// Nothing is, or something Git does not track, such as a named pipe, which
    /// would block the turn if read. A file reached only through a link above the
    /// path is not there either: Git tracks that link, and the file may be
    /// outside the Vault (#895).
    Gone,
    /// This folder on the way to it cannot be opened, or the path itself when
    /// that is at the top.
    Unreadable(PathBuf),
}

/// Look for `path` in `workdir`, one folder at a time.
pub(super) fn look_at(workdir: &Path, path: &Path) -> OnDisk {
    let mut reached = PathBuf::new();
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let folder = reached.clone();
        reached.push(component);
        let found = match std::fs::symlink_metadata(workdir.join(&reached)) {
            Ok(found) => found,
            Err(error) if proves_gone(&error) => return OnDisk::Gone,
            Err(_) if folder.as_os_str().is_empty() => return OnDisk::Unreadable(reached),
            Err(_) => return OnDisk::Unreadable(folder),
        };
        if components.peek().is_some() {
            if !found.is_dir() {
                return OnDisk::Gone;
            }
        } else if !(found.is_file() || found.is_dir() || found.is_symlink()) {
            return OnDisk::Gone;
        }
    }
    OnDisk::Here
}

fn proves_gone(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The first folder on the way to `path` whose files cannot be listed. libgit2
/// passes over such a folder and reports every tracked file in it as deleted,
/// also when each file could still be looked up by name.
fn unlistable_folder(workdir: &Path, path: &Path) -> Option<PathBuf> {
    let mut folders = path.ancestors().skip(1).collect::<Vec<_>>();
    folders.reverse();
    folders
        .into_iter()
        .find(|folder| {
            std::fs::read_dir(workdir.join(folder)).is_err_and(|error| !proves_gone(&error))
        })
        .map(|folder| {
            if folder.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                folder.to_path_buf()
            }
        })
}

/// What stops a turn from reading or replacing what is at `path`: a folder that
/// cannot be opened, or the file itself.
pub(super) fn unreadable_at(workdir: &Path, path: &Path) -> Option<PathBuf> {
    match look_at(workdir, path) {
        OnDisk::Unreadable(folder) => Some(folder),
        OnDisk::Gone => unlistable_folder(workdir, path),
        OnDisk::Here => unlistable_folder(workdir, path).or_else(|| {
            let file = workdir.join(path);
            let is_file = std::fs::symlink_metadata(&file).is_ok_and(|found| found.is_file());
            (is_file && std::fs::File::open(&file).is_err_and(|error| !proves_gone(&error)))
                .then(|| path.to_path_buf())
        }),
    }
}

/// Whether the folder at `path` holds a repository of its own.
pub(super) fn holds_a_repository(workdir: &Path, path: &Path) -> bool {
    std::fs::symlink_metadata(workdir.join(path)).is_ok_and(|found| found.is_dir())
        && std::fs::symlink_metadata(workdir.join(path).join(".git")).is_ok()
}

/// The mode Git gives the entry of a submodule.
const SUBMODULE: u32 = 0o160_000;

/// The size of the file on disk at `path` when it is over
/// [`super::MAX_OBJECT_BYTES`]. A symbolic link is judged by itself, since
/// Git stores only its target path, and so is one above `path`.
pub(super) fn too_large_on_disk(workdir: &Path, path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(workdir.join(path))
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() > super::MAX_OBJECT_BYTES)
        .filter(|_| look_at(workdir, path) == OnDisk::Here)
        .map(|metadata| metadata.len())
}

/// Whether `oid` is a file over [`super::MAX_OBJECT_BYTES`]. Reads the size
/// alone, which libgit2 gives for a file of any size. The library applies its
/// limit to packs only, but Git moves a file into one whenever it likes and
/// may keep both copies, so where the file sits now is no promise.
pub(super) fn is_too_large(repository: &Repository, oid: git2::Oid) -> bool {
    committed_size(repository, oid).is_some_and(|size| size > super::MAX_OBJECT_BYTES)
}

fn committed_size(repository: &Repository, oid: git2::Oid) -> Option<u64> {
    let (size, _) = repository.odb().ok()?.read_header(oid).ok()?;
    Some(size as u64)
}

/// One path Git's status reports as changed.
pub(super) struct Change {
    /// Relative to the repository, as raw bytes: a name that is not valid UTF-8
    /// is still a change (#638). It ends in a slash when it is a folder that
    /// holds a repository of its own, whose files Git does not list.
    pub(super) path: Vec<u8>,
    /// The status found no file there, or could not look.
    missing: bool,
    /// The file is there and what it says cannot be read.
    unreadable: bool,
}

/// Every path that differs from the index or `HEAD`, new files included.
///
/// A file marked `skip-worktree` and missing from disk is no change, though
/// libgit2 calls it deleted: a sparse checkout took it off the disk (#969).
///
/// libgit2 cannot be left alone with every file, so some entries of the shared
/// index are lent another size or mark, in memory only, for the length of the
/// read:
///
/// - One that outgrew the size limit and whose entry records no size, as for a
///   file committed empty or changed in the same moment as an index write.
///   libgit2 would read all of it, every time. Its committed size alone shows
///   that it changed (#890).
/// - One of 4 GiB or more that only looks changed, see [`look_into`]. libgit2
///   hashes the wrong number of bytes of it, and either fails the whole status
///   or calls the file changed (#969).
/// - One that cannot be read, which fails the whole status too (#969).
///
/// The last two are looked for once a status has failed or named such a file, as
/// that takes a look at every tracked file.
///
/// The shared index is read as it is in memory. libgit2 would reload one that
/// another process rewrote, which drops what is lent here, and what a commit is
/// being built from (#896). A caller that wants the index on disk reads it first.
pub(super) fn read_changes(repository: &Repository) -> Result<Vec<Change>, git2::Error> {
    let workdir = workdir(repository)?;
    let mut index = repository.index()?;
    let mut lent = Vec::new();
    for entry in index.iter().filter(|entry| entry.file_size == 0) {
        if let Some(size) = outgrown(repository, workdir, &entry) {
            lent.push((entry, size));
        }
    }
    for (entry, size) in &lent {
        index.add(&of_another_size(entry, *size))?;
    }
    let mut lent = lent.into_iter().map(|(entry, _)| entry).collect::<Vec<_>>();
    let mut unreadable = BTreeSet::new();
    let mut unchanged = Vec::new();

    let read = || {
        let mut options = git2::StatusOptions::new();
        options
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .no_refresh(true);
        repository.statuses(Some(&mut options))
    };
    let mut statuses = read();
    if statuses.is_err() {
        let settled = lent
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<BTreeSet<_>>();
        for entry in index.iter().collect::<Vec<_>>() {
            if settled.contains(&entry.path) {
                continue;
            }
            let lend = match look_into(repository, workdir, &entry) {
                Content::LeftToGit => continue,
                Content::Changed(size) => of_another_size(&entry, size),
                Content::Unchanged(checked) => {
                    unchanged.extend(checked);
                    assumed_unchanged(&entry)
                }
                Content::Unreadable => {
                    unreadable.insert(entry.path.clone());
                    assumed_unchanged(&entry)
                }
            };
            index.add(&lend)?;
            lent.push(entry);
        }
        statuses = read();
    }
    for entry in &lent {
        index.add(entry)?;
    }
    let statuses = statuses?;

    let settled = lent
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    let hidden = skip_worktree_paths(&index);
    let mut changes = Vec::new();
    for entry in statuses.iter() {
        let path = entry.path_bytes();
        let mut status = entry.status();
        let missing = status.is_wt_deleted();
        if missing && hidden.contains(path_from_bytes(path)) {
            status.remove(git2::Status::WT_DELETED);
        }
        if status.is_wt_modified()
            && !settled.contains(path)
            && let Some(entry) = index.get_path(path_from_bytes(path), 0)
        {
            match look_into_huge(repository, workdir, &entry) {
                Content::Unchanged(checked) => {
                    unchanged.extend(checked);
                    status.remove(git2::Status::WT_MODIFIED);
                }
                Content::Unreadable => {
                    unreadable.insert(entry.path);
                }
                Content::LeftToGit | Content::Changed(_) => {}
            }
        }
        if !status.is_empty() && !unreadable.contains(path) {
            changes.push(Change {
                path: path.to_vec(),
                missing,
                unreadable: false,
            });
        }
    }
    changes.extend(unreadable.into_iter().map(|path| Change {
        path,
        missing: false,
        unreadable: true,
    }));
    remember_unchanged(repository, &mut index, &unchanged);
    drop_ignored_by_hidden_files(repository, workdir, &index, &mut changes)?;
    Ok(changes)
}

const IGNORE_FILE: &str = ".gitignore";

/// Take out of `changes` each new file that a `.gitignore` keeps out which a
/// sparse checkout took off the disk. Git reads those from the index and libgit2
/// does not, so such a note would be committed (#969). Only what the hidden files
/// say is added to what libgit2 went by already: at worst a note stays out that a
/// `.gitignore` in a deeper folder lets back in.
fn drop_ignored_by_hidden_files(
    repository: &Repository,
    workdir: &Path,
    index: &git2::Index,
    changes: &mut Vec<Change>,
) -> Result<(), git2::Error> {
    let mut hidden = index
        .iter()
        .filter(is_skip_worktree)
        .filter(|entry| {
            let path = path_from_bytes(&entry.path);
            path.file_name().is_some_and(|name| name == IGNORE_FILE)
                && look_at(workdir, path) == OnDisk::Gone
        })
        .collect::<Vec<_>>();
    if hidden.is_empty() {
        return Ok(());
    }
    // The last rule that matches counts, and Git goes by the deepest folder.
    hidden.sort_by_key(|entry| path_from_bytes(&entry.path).components().count());
    repository.clear_ignore_rules()?;
    for entry in hidden {
        // One whose content is missing is looked for by `closed_ignore_file`.
        let Ok(rules) = repository.find_blob(entry.id) else {
            continue;
        };
        let folder = path_from_bytes(&entry.path)
            .parent()
            .unwrap_or(Path::new(""));
        repository.add_ignore_rule(&rules_from_the_top(
            &folder.to_string_lossy(),
            &String::from_utf8_lossy(rules.content()),
        ))?;
    }
    changes.retain(|change| {
        let path = path_from_bytes(&change.path);
        index.get_path(path, 0).is_some() || !repository.is_path_ignored(path).unwrap_or(false)
    });
    repository.clear_ignore_rules()
}

/// The `rules` of a `.gitignore` in `folder` as one at the top would say them.
fn rules_from_the_top(folder: &str, rules: &str) -> String {
    let mut from_the_top = String::new();
    let mut literal = String::new();
    for character in folder.chars() {
        if matches!(character, '*' | '?' | '[' | '\\') {
            literal.push('\\');
        }
        literal.push(character);
    }
    // Git skips a byte order mark, and reads no further than a zero byte.
    let rules = rules.strip_prefix('\u{feff}').unwrap_or(rules);
    let rules = rules.split('\0').next().unwrap_or_default();
    for rule in rules.lines().filter(|rule| !rule.starts_with('#')) {
        // A rule without a name in it says nothing.
        if rule
            .trim_start_matches('!')
            .trim_matches(['/', ' ', '\t', '\r'])
            .is_empty()
        {
            continue;
        }
        if folder.is_empty() {
            from_the_top.push_str(rule);
        } else {
            let (not, pattern) = match rule.strip_prefix('!') {
                Some(pattern) => ("!", pattern),
                None => ("", rule),
            };
            // A slash anywhere but at the end ties a rule to its own folder.
            let anywhere = if pattern.trim_end().trim_end_matches('/').contains('/') {
                ""
            } else {
                "**/"
            };
            let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
            from_the_top.push_str(&format!("{not}/{literal}/{anywhere}{pattern}"));
        }
        from_the_top.push('\n');
    }
    from_the_top
}

/// The first file with ignore rules for `path` that cannot be read, under the name
/// to report it by. libgit2 goes on as if there were none, and what it ignores
/// would be committed (#969).
fn closed_ignore_file(
    repository: &Repository,
    index: &git2::Index,
    workdir: &Path,
    path: &Path,
) -> Option<PathBuf> {
    let is_closed =
        |file: &Path| std::fs::File::open(file).is_err_and(|error| !proves_gone(&error));
    if is_closed(&repository.commondir().join("info/exclude")) {
        return Some(PathBuf::from(".git/info/exclude"));
    }
    let of_the_user = repository
        .config()
        .and_then(|config| config.get_path("core.excludesfile"));
    if of_the_user.is_ok_and(|file| is_closed(&file)) {
        return Some(PathBuf::from("core.excludesFile"));
    }
    path.ancestors()
        .skip(1)
        .map(|folder| folder.join(IGNORE_FILE))
        .find(|file| {
            is_closed(&workdir.join(file))
                || look_at(workdir, file) == OnDisk::Gone
                    && index.get_path(file, 0).is_some_and(|entry| {
                        is_skip_worktree(&entry) && repository.find_blob(entry.id).is_err()
                    })
        })
}

fn workdir(repository: &Repository) -> Result<&Path, git2::Error> {
    repository
        .workdir()
        .ok_or_else(|| git2::Error::from_str("the repository has no working tree"))
}

/// The size of a file that outgrew the limit since it was committed, for an
/// `entry` that records none.
fn outgrown(repository: &Repository, workdir: &Path, entry: &IndexEntry) -> Option<u64> {
    let path = path_from_bytes(&entry.path);
    let size = too_large_on_disk(workdir, path)?;
    // The low 32 bits of an exact multiple of 4 GiB are 0 as well.
    let modified = std::fs::symlink_metadata(workdir.join(path)).ok()?.mtime();
    if size as u32 == 0 && entry.mtime.seconds() == modified as i32 {
        return None;
    }
    (committed_size(repository, entry.id)? != size).then_some(size)
}

/// `entry` with any size but the low 32 bits of the file's own, or none, which
/// libgit2 takes for a changed file without reading it.
fn of_another_size(entry: &IndexEntry, size: u64) -> IndexEntry {
    IndexEntry {
        path: entry.path.clone(),
        file_size: (size as u32).wrapping_add(1).max(1),
        ..*entry
    }
}

/// `entry` under Git's `assume-unchanged` mark, which libgit2 does not read.
fn assumed_unchanged(entry: &IndexEntry) -> IndexEntry {
    IndexEntry {
        path: entry.path.clone(),
        flags: entry.flags | ASSUME_UNCHANGED,
        ..*entry
    }
}

const ASSUME_UNCHANGED: u16 = git2::IndexEntryFlag::VALID.bits();

/// What Hatchdoor found out by itself about a tracked file.
enum Content {
    LeftToGit,
    /// It differs from its entry, and has this size.
    Changed(u64),
    /// It says what its entry says. Carries the entry as it should be, when its
    /// time or inode no longer match.
    Unchanged(Option<IndexEntry>),
    Unreadable,
}

/// Settle the one file of `entry` when libgit2 would fail over it.
fn look_into(repository: &Repository, workdir: &Path, entry: &IndexEntry) -> Content {
    let Some((file, metadata)) = file_of(workdir, entry) else {
        return Content::LeftToGit;
    };
    if metadata.len() > u64::from(u32::MAX) {
        return look_into_huge(repository, workdir, entry);
    }
    // One that looks as it did is not read by libgit2 either.
    if looks_as_recorded(entry, &metadata) {
        return Content::LeftToGit;
    }
    match std::fs::File::open(&file)
        .and_then(|mut file| std::io::copy(&mut file, &mut std::io::sink()))
    {
        Err(error) if !proves_gone(&error) => Content::Unreadable,
        _ => Content::LeftToGit,
    }
}

/// Settle a file of 4 GiB or more. An index keeps the low 32 bits of a size, and
/// libgit2 hashes that many bytes of a file whose time or inode changed (#969).
///
/// The committed content can have another size without any change, as with Git
/// LFS, so a file that looks as its entry says is taken for unchanged on that
/// alone. One that does not, and has another size than was committed, is a
/// change: Git would run a filter over it here, which Hatchdoor does not do for a
/// file that may not fit in memory.
fn look_into_huge(repository: &Repository, workdir: &Path, entry: &IndexEntry) -> Content {
    let Some((file, metadata)) =
        file_of(workdir, entry).filter(|(_, metadata)| metadata.len() > u64::from(u32::MAX))
    else {
        return Content::LeftToGit;
    };
    let size = metadata.len();
    let trusts_mode = repository
        .config()
        .and_then(|config| config.get_bool("core.filemode"))
        .unwrap_or(true);
    let is_executable = |mode: u32| mode & 0o100 != 0;
    if trusts_mode && is_executable(entry.mode) != is_executable(metadata.mode())
        || entry.file_size != 0 && entry.file_size != size as u32
    {
        return Content::Changed(size);
    }
    if committed_size(repository, entry.id) != Some(size) {
        return if looks_as_recorded(entry, &metadata) {
            Content::Unchanged(None)
        } else {
            Content::Changed(size)
        };
    }
    match git2::Oid::hash_file(git2::ObjectType::Blob, &file) {
        Ok(id) if id == entry.id => Content::Unchanged(Some(recorded(entry, &metadata))),
        Ok(_) => Content::Changed(size),
        Err(_) => Content::Unreadable,
    }
}

/// The ordinary file on disk that `entry` tracks, unless its owner told Git not
/// to look at it.
fn file_of(workdir: &Path, entry: &IndexEntry) -> Option<(PathBuf, std::fs::Metadata)> {
    const STAGE: u16 = 0x3000;
    let path = path_from_bytes(&entry.path);
    if entry.mode & 0o170_000 != 0o100_000
        || entry.flags & (ASSUME_UNCHANGED | STAGE) != 0
        || is_skip_worktree(entry)
        || look_at(workdir, path) != OnDisk::Here
    {
        return None;
    }
    let file = workdir.join(path);
    let metadata = std::fs::symlink_metadata(&file).ok()?;
    metadata.is_file().then_some((file, metadata))
}

/// `entry` with what `metadata` says, cut down to 32 bits as an index does.
fn recorded(entry: &IndexEntry, metadata: &std::fs::Metadata) -> IndexEntry {
    IndexEntry {
        path: entry.path.clone(),
        ctime: git2::IndexTime::new(metadata.ctime() as i32, metadata.ctime_nsec() as u32),
        mtime: git2::IndexTime::new(metadata.mtime() as i32, metadata.mtime_nsec() as u32),
        ino: metadata.ino() as u32,
        uid: metadata.uid(),
        gid: metadata.gid(),
        file_size: metadata.len() as u32,
        ..*entry
    }
}

fn looks_as_recorded(entry: &IndexEntry, metadata: &std::fs::Metadata) -> bool {
    let now = recorded(entry, metadata);
    entry.ctime == now.ctime
        && entry.mtime == now.mtime
        && (entry.ino, entry.uid, entry.gid) == (now.ino, now.uid, now.gid)
        && entry.file_size == now.file_size
}

/// Write down that these files were read and hold what their entries say, as
/// Git's own status does, or every turn would read gigabytes again. It also lets
/// a checkout replace such a file, since libgit2 then does not read it either.
/// Not worth failing a turn for.
///
/// Written through an index of its own: the shared one may hold a commit being
/// built, and libgit2 reads every new file again when it writes that one.
fn remember_unchanged(repository: &Repository, shared: &mut git2::Index, checked: &[IndexEntry]) {
    if checked.is_empty() {
        return;
    }
    let write = || -> Result<(), git2::Error> {
        let mut index = git2::Index::open(&repository.path().join("index"))?;
        // Git tells a file edited again in the second it was staged by the index
        // being no newer, which ends here, so such an entry loses its size.
        let written = written_at(&index);
        let recent = index
            .iter()
            .filter(|entry| i64::from(entry.mtime.seconds()) >= written)
            .collect::<Vec<_>>();
        for entry in recent {
            index.add(&IndexEntry {
                file_size: 0,
                ..entry
            })?;
        }
        for entry in checked {
            let kept = index.get_path(path_from_bytes(&entry.path), 0);
            if let Some(kept) = kept.filter(|kept| (kept.id, kept.mode) == (entry.id, entry.mode)) {
                index.add(&IndexEntry {
                    path: entry.path.clone(),
                    flags: kept.flags,
                    flags_extended: kept.flags_extended,
                    ..*entry
                })?;
            }
        }
        index.write()
    };
    let remembered = checked
        .iter()
        .try_for_each(|entry| shared.add(entry))
        .and_then(|()| write());
    if let Err(error) = remembered {
        tracing::warn!(%error, "a large unchanged file will be read again by the next Git turn");
    }
}

/// The changes a commit left out, each as a path in the repository. Reported once
/// the rest of the turn has gone through, so that none of them holds back the
/// other notes (#638, #890, #969).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Files over the size limit, which no Hatchdoor could download again.
    pub(super) too_large: Vec<Vec<u8>>,
    /// Files, or whole folders, that could not be opened. What was committed
    /// there before stays.
    pub(super) unreadable: BTreeSet<Vec<u8>>,
    /// Folders Git takes for repositories of their own.
    pub(super) repositories: BTreeSet<Vec<u8>>,
    /// Files whose names are not valid UTF-8.
    pub(super) undecodable: Vec<Vec<u8>>,
}

/// Make `index` hold every changed, non-ignored path inside the Vault as it is on
/// disk. Returns those paths, relative to the Vault root, and what was left out.
///
/// `index` is the repository's shared one, filled from `HEAD` in memory. Working
/// from status entries rather than a pathspec keeps special characters in the
/// Vault's folder literal. A path that touches one of the `marked` files
/// ([`touches_any`]) is no change (#893). With `limit_size`, a file over the
/// limit is left out, unless `HEAD` holds its content already (#890).
pub(super) fn stage_vault_drift(
    repository: &Repository,
    index: &mut git2::Index,
    vault_relative: &Path,
    marked: &BTreeSet<PathBuf>,
    limit_size: bool,
) -> Result<(Vec<PathBuf>, LeftOut), git2::Error> {
    let workdir = workdir(repository)?;
    let mut left_out = not_seen_by_git(index, workdir, vault_relative);
    let changes = read_changes(repository)?
        .into_iter()
        .filter(|change| {
            super::status_bytes_in_vault(&change.path, vault_relative)
                // The Vault itself lies in a repository Git does not look into.
                || own_repository(&change.path).is_some_and(|folder| vault_relative.starts_with(folder))
        })
        .filter(|change| !touches_any(marked, path_from_bytes(&change.path)))
        .collect::<Vec<_>>();
    // Read before anything is staged, while the index still says what `HEAD`
    // holds at these paths.
    let committed_large = changes
        .iter()
        .filter_map(|change| index.get_path(path_from_bytes(&change.path), 0))
        .map(|entry| entry.id)
        .filter(|oid| is_too_large(repository, *oid))
        .collect::<Vec<_>>();
    // A name that is gone may be the old one of a file that has to wait under its
    // new one, and committing half of that rename would push a deletion.
    let mut ignore_rules_unknown = false;
    let mut waiting = BTreeSet::new();
    let (gone, present): (Vec<_>, Vec<_>) = changes.into_iter().partition(|change| change.missing);
    let mut staged = Vec::new();
    for change in present.into_iter().chain(gone) {
        let path = path_from_bytes(&change.path);
        if change.missing
            && (ignore_rules_unknown
                || index
                    .get_path(path, 0)
                    .is_some_and(|entry| waiting.contains(&entry.ino)))
        {
            continue;
        }
        let is_new = index.get_path(path, 0).is_none();
        if let Some(folder) = own_repository(&change.path) {
            left_out.repositories.insert(bytes_of(folder));
        } else if change.unreadable {
            left_out.unreadable.insert(change.path);
        } else if limit_size
            && let Some(size) = too_large_on_disk(workdir, path)
            && !is_committed_already(repository, &workdir.join(path), size, &committed_large)
        {
            left_out.too_large.push(change.path);
        } else if path.to_str().is_none() {
            left_out.undecodable.push(change.path);
        } else if is_new && let Some(file) = closed_ignore_file(repository, index, workdir, path) {
            left_out.unreadable.insert(bytes_of(&file));
            ignore_rules_unknown = true;
        } else {
            match stage_path(index, workdir, path, change.missing)? {
                Staged::Done => {
                    staged.push(path.strip_prefix(vault_relative).unwrap_or(path).to_owned());
                }
                Staged::Unreadable(closed) => {
                    if is_new && let Ok(found) = std::fs::symlink_metadata(workdir.join(path)) {
                        waiting.insert(found.ino() as u32);
                    }
                    left_out.unreadable.insert(bytes_of(&closed));
                }
                Staged::OwnRepository => {
                    left_out.repositories.insert(change.path);
                }
            }
        }
    }
    Ok((staged, left_out))
}

fn bytes_of(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

/// The folder a status path names when it ends in a slash: one that holds a
/// repository of its own, and is not a submodule yet.
fn own_repository(path: &[u8]) -> Option<&Path> {
    path.strip_suffix(b"/").map(path_from_bytes)
}

/// What no status says about the Vault: an ordinary folder with files in it where
/// a submodule was, which libgit2 reads as a submodule that was not downloaded,
/// and a Vault kept inside a submodule, whose notes belong to that one's history
/// (#969).
pub(super) fn not_seen_by_git(
    index: &git2::Index,
    workdir: &Path,
    vault_relative: &Path,
) -> LeftOut {
    let mut left_out = LeftOut::default();
    for entry in index.iter().filter(|entry| entry.mode == SUBMODULE) {
        let path = path_from_bytes(&entry.path);
        if vault_relative.starts_with(path) && vault_relative != path {
            left_out.repositories.insert(entry.path);
            continue;
        }
        if !super::status_bytes_in_vault(&entry.path, vault_relative)
            || look_at(workdir, path) != OnDisk::Here
            || holds_a_repository(workdir, path)
        {
            continue;
        }
        match std::fs::read_dir(workdir.join(path)) {
            Ok(mut files) => {
                if files.next().is_some() {
                    left_out.repositories.insert(entry.path);
                }
            }
            Err(error) if !proves_gone(&error) => {
                left_out.unreadable.insert(entry.path);
            }
            _ => {}
        }
    }
    left_out
}

enum Staged {
    Done,
    /// This file or folder cannot be opened, so nothing was staged.
    Unreadable(PathBuf),
    /// The path is a submodule whose commit cannot be told.
    OwnRepository,
}

/// Make `index` hold what is on disk at the changed `path`, or remove the entry
/// when the tracked file is gone. A folder in its place is such a removal: the
/// files inside are changes of their own (#895), or belong to a repository of
/// their own. The folder of a submodule is staged as an entry of its own.
fn stage_path(
    index: &mut git2::Index,
    workdir: &Path,
    path: &Path,
    missing: bool,
) -> Result<Staged, git2::Error> {
    if missing && let Some(folder) = unlistable_folder(workdir, path) {
        return Ok(Staged::Unreadable(folder));
    }
    match look_at(workdir, path) {
        OnDisk::Unreadable(folder) => return Ok(Staged::Unreadable(folder)),
        OnDisk::Gone => {}
        OnDisk::Here if workdir.join(path).is_symlink() || !workdir.join(path).is_dir() => {
            match index.add_path(path) {
                Ok(()) => return Ok(Staged::Done),
                Err(error) => match look_at(workdir, path) {
                    // Removed since.
                    OnDisk::Gone => {}
                    _ => {
                        return unreadable_at(workdir, path)
                            .map(Staged::Unreadable)
                            .ok_or(error);
                    }
                },
            }
        }
        OnDisk::Here => {
            let is_submodule = index
                .get_path(path, 0)
                .is_some_and(|entry| entry.mode == SUBMODULE);
            if is_submodule {
                return Ok(match index.add_path(path) {
                    Ok(()) => Staged::Done,
                    Err(_) => Staged::OwnRepository,
                });
            }
        }
    }
    index.remove_path(path)?;
    Ok(Staged::Done)
}

/// Whether `file` is one of the `committed` too-large files under a new name
/// or mode. Committing that adds nothing the repository does not hold, and
/// leaving it out would push a rename as a deletion (#890). The file is read
/// only when its size matches one of them.
fn is_committed_already(
    repository: &Repository,
    file: &Path,
    size: u64,
    committed: &[git2::Oid],
) -> bool {
    committed
        .iter()
        .any(|oid| committed_size(repository, *oid) == Some(size))
        && git2::Oid::hash_file(git2::ObjectType::Blob, file)
            .is_ok_and(|oid| committed.contains(&oid))
}

#[cfg(test)]
pub(super) mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Permissions stop nobody who runs as root.
    pub(in crate::git) fn is_root() -> bool {
        // SAFETY: `geteuid` reads the process's effective user and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }

    /// A file or folder with other permissions until this is dropped.
    pub(in crate::git) struct Closed(PathBuf, std::fs::Permissions);

    impl Closed {
        pub(in crate::git) fn new(path: &Path, mode: u32) -> Self {
            let before = std::fs::metadata(path).expect("metadata").permissions();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
            Self(path.to_path_buf(), before)
        }
    }

    impl Drop for Closed {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, self.1.clone());
        }
    }

    #[test]
    fn only_a_missing_file_or_folder_proves_a_file_gone() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir(root.path().join("folder")).expect("folder");
        std::fs::write(root.path().join("folder/note.md"), "").expect("note");
        std::os::unix::fs::symlink("folder", root.path().join("link")).expect("link");
        let look = |path: &str| look_at(root.path(), Path::new(path));

        assert_eq!(look("folder/note.md"), OnDisk::Here);
        assert_eq!(look("folder"), OnDisk::Here);
        assert_eq!(look("link"), OnDisk::Here);
        for gone in [
            "link/note.md",
            "folder/no.md",
            "no/a.md",
            "folder/note.md/a",
        ] {
            assert_eq!(look(gone), OnDisk::Gone, "{gone}");
        }
        // A name no disk can hold says nothing about a file either way.
        let long = "n".repeat(300);
        assert_eq!(
            look(&format!("folder/{long}")),
            OnDisk::Unreadable(PathBuf::from("folder"))
        );

        if !is_root() {
            let _closed = Closed::new(&root.path().join("folder"), 0o000);
            assert_eq!(
                look("folder/deep/note.md"),
                OnDisk::Unreadable(PathBuf::from("folder"))
            );
        }
    }
}
