//! Moving a whole folder to another place, and deleting one, for the two cases
//! in which Hatchdoor does either to a Vault (ADR-60 decisions 8 and 9).
//!
//! Between two mounts a move is a copy that is read back and compared, and the
//! original goes only once the caller is done with the rest of its change. The
//! copy is made under a name of its own and gets its real one when it is whole.
//! A caller that writes the [`Route`] down first can settle a move the server
//! stopped in. A symbolic link moves as the link it is and is never followed.

use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::rename_flags::{RenameFlag, flag_unavailable, rename_flagged_paths};

/// Where a folder goes from and to, and the names it has on the way, which
/// nothing else has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub from: PathBuf,
    pub to: PathBuf,
    /// The copy until it is whole, beside `to`.
    pub copying: PathBuf,
    /// The original of a copy until it is deleted, beside `from`.
    aside: PathBuf,
    /// What tells the folder from a copy, from an empty mount point and from
    /// whatever else has its name. `None` when it was not there.
    folder: Option<Looks>,
    /// It is known to have moved to `to`, and there is no copy of it: while
    /// something is there, that is the folder.
    left: bool,
}

/// How to know a folder again after a rename. Its number alone does not do:
/// some filesystems number a folder by its path, or anew at every start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Looks {
    inode: u64,
    /// When it was made, which not every filesystem keeps.
    made: Option<SystemTime>,
    /// The times of a few of the things directly in it.
    entries: Vec<Times>,
    /// When something was last put in it or taken out (mtime), which is all
    /// there is to go by when it is empty.
    changed: Time,
}

/// In seconds and nanoseconds.
type Time = (i64, i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Times {
    /// The ctime. A rename of the folder around it leaves it alone, and nobody
    /// can set one, so what is in a copy has a later one.
    touched: Time,
    /// The mtime, which a copy has as well.
    written: Time,
}

impl Times {
    fn of(about: &fs::Metadata) -> Self {
        Self {
            touched: (about.ctime(), about.ctime_nsec()),
            written: (about.mtime(), about.mtime_nsec()),
        }
    }
}

/// How many entries [`Looks`] keeps the times of.
const MOST_ENTRIES: usize = 32;

impl Looks {
    /// An error when `folder` is something else, a link to a folder too.
    fn of(folder: &Path) -> io::Result<Self> {
        let about = fs::symlink_metadata(folder)?;
        if !about.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(folder)?.take(MOST_ENTRIES) {
            match entry?.metadata() {
                Ok(about) => entries.push(Times::of(&about)),
                // Somebody's temporary file, gone by now.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self {
            inode: about.ino(),
            made: about.created().ok(),
            entries,
            changed: (about.mtime(), about.mtime_nsec()),
        })
    }

    /// A clock that moves on in steps could give something made right now the
    /// same times. The kernel's steps are a few milliseconds, and some
    /// filesystems keep whole seconds, or even seconds.
    fn wait_until_past(&self) {
        let times = || {
            let touched = self.entries.iter().map(|times| times.touched);
            touched.chain(self.entries.is_empty().then_some(self.changed))
        };
        let step = if times().all(|(_, nanoseconds)| nanoseconds == 0) {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(20)
        };
        let age = times().max().and_then(|(seconds, nanoseconds)| {
            let since = Duration::new(seconds.try_into().ok()?, nanoseconds.try_into().ok()?);
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH + since)
                .ok()
        });
        if age.is_none_or(|age| age < step) {
            std::thread::sleep(step);
        }
    }

    /// Whether `folder` has something in it from back then.
    fn has_what_was_in_it(&self, folder: &Path) -> bool {
        if self.entries.is_empty() {
            return is_empty(folder)
                && fs::symlink_metadata(folder).is_ok_and(|now| {
                    now.is_dir() && (now.mtime(), now.mtime_nsec()) == self.changed
                });
        }
        self.has_one_of(folder, |times| times.touched)
    }

    /// Whether `folder` has that or a copy of it.
    fn has_the_like_of_it(&self, folder: &Path) -> bool {
        self.has_one_of(folder, |times| times.written)
    }

    fn has_one_of(&self, folder: &Path, time: fn(&Times) -> Time) -> bool {
        // Not through a link.
        fs::symlink_metadata(folder).is_ok_and(|now| now.is_dir())
            && fs::read_dir(folder).is_ok_and(|entries| {
                entries
                    .filter_map(|entry| entry.ok()?.metadata().ok())
                    .map(|about| time(&Times::of(&about)))
                    .any(|now| self.entries.iter().any(|then| time(then) == now))
            })
    }

    /// Whether `folder` has its number, which an empty place on some
    /// filesystems has as well.
    fn has_its_number(&self, folder: &Path) -> bool {
        let emptied = !self.entries.is_empty() && is_empty(folder);
        !emptied
            && fs::symlink_metadata(folder)
                .is_ok_and(|about| about.is_dir() && about.ino() == self.inode)
    }
}

/// Whether `folder` was made when it was, which a copy never is.
fn is_as_old(looks: &Looks, folder: &Path) -> bool {
    looks.made.is_some()
        && fs::symlink_metadata(folder).is_ok_and(|about| about.created().ok() == looks.made)
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut inside| inside.next().is_none())
}

fn holds_something(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut inside| inside.next().is_some())
}

/// A folder that stands in its new place. The caller makes the rest of its
/// change after [`MovedFolder::let_go`], and goes on with
/// [`MovedFolder::finish`] or back with [`MovedFolder::undo`].
#[must_use]
#[derive(Debug)]
pub struct MovedFolder {
    route: Route,
    keep_empty: bool,
    original: Original,
}

/// What stands where a folder came from.
#[derive(Debug)]
enum Original {
    /// Nothing, or an empty folder: the folder itself moved.
    Gone,
    /// The whole folder, of which there is a copy now. It was like this before
    /// the copy was made.
    Whole(BTreeMap<PathBuf, Glimpse>),
    /// The whole folder, as [`Route::aside`].
    Aside,
}

/// What tells that a file or folder changed, without reading it.
type Glimpse = (u64, u64, i64, i64, i64, i64);

/// Move a folder to a place where nothing is. With `keep_empty` an empty folder
/// stays where it was: a mount cannot go, and a server looks for the one its
/// Vaults are in at every start.
pub fn move_folder(route: Route, keep_empty: bool) -> io::Result<MovedFolder> {
    let Route { from, to, .. } = &route;
    refuse_a_mount_inside(from)?;
    let original = match rename_to_free_place(from, to) {
        Ok(()) => {
            if keep_empty && let Err(error) = fs::create_dir(from) {
                rename_to_free_place(to, from)?;
                return Err(error);
            }
            Original::Gone
        }
        // Another disk, or a mount, or a folder whose parent is not
        // Hatchdoor's to change.
        Err(error) if cannot_be_renamed(&error) => {
            for place in [to, &route.copying] {
                if fs::symlink_metadata(place).is_ok() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
            }
            let before = glimpses(from)?;
            let copied = copy_checked(from, &route.copying)
                .and_then(|()| rename_to_free_place(&route.copying, to));
            if let Err(error) = copied {
                if let Err(left) = remove_whole(&route.copying) {
                    let folder = route.copying.display();
                    tracing::error!(%folder, error = %left, "Could not remove an unfinished copy");
                }
                return Err(error);
            }
            Original::Whole(before)
        }
        Err(error) => return Err(error),
    };
    Ok(MovedFolder {
        route,
        keep_empty,
        original,
    })
}

/// The kernel looks at who may write in the parent before it looks for a mount.
fn cannot_be_renamed(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EXDEV | libc::EBUSY | libc::EACCES | libc::EPERM | libc::EROFS)
    )
}

impl MovedFolder {
    /// Take the original of a copy out of the way, unless something in it
    /// changed since: that change is not in the copy. After an error it is
    /// where it was, whole, and all that is left to do is [`Self::undo`]. After
    /// this the folder is in its new place even when the power goes.
    pub fn let_go(&mut self) -> io::Result<()> {
        sync_names_beside(&self.route.to)?;
        let Original::Whole(before) = &self.original else {
            return Ok(());
        };
        let from = &self.route.from;
        if glimpses(from)? != *before {
            return Err(changed(from));
        }
        match rename_to_free_place(from, &self.route.aside) {
            Ok(()) => {
                self.original = Original::Aside;
                if self.keep_empty {
                    fs::create_dir(from)?;
                }
                Ok(())
            }
            // It stays where it is, and `finish` empties it.
            Err(error) if cannot_be_renamed(&error) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Where the original of a copy is, until [`Self::finish`].
    pub fn original(&self) -> Option<&Path> {
        match self.original {
            Original::Gone => None,
            Original::Whole(_) => Some(&self.route.from),
            Original::Aside => Some(&self.route.aside),
        }
    }

    /// Delete what a copy left behind. The folder is whole in its new place, so
    /// an error only means that some of it is still there.
    pub fn finish(self) -> io::Result<()> {
        let from = &self.route.from;
        match self.original {
            Original::Gone => Ok(()),
            Original::Whole(before) if glimpses(from)? != before => Err(changed(from)),
            Original::Whole(_) => delete_folder(from, true),
            Original::Aside => remove_whole(&self.route.aside),
        }
    }

    /// Put the folder back where it was.
    pub fn undo(self) -> io::Result<()> {
        let Route {
            from, to, aside, ..
        } = &self.route;
        match self.original {
            Original::Gone => {
                remove_empty(from)?;
                rename_to_free_place(to, from)
            }
            Original::Whole(_) => self.route.remove_copy(),
            Original::Aside => {
                remove_empty(from)?;
                rename_to_free_place(aside, from)?;
                self.route.remove_copy()
            }
        }
    }
}

impl Route {
    pub fn new(from: &Path, to: &Path) -> io::Result<Self> {
        let folder = match Looks::of(from) {
            Ok(looks) => {
                looks.wait_until_past();
                Some(looks)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let mut random = [0_u8; 8];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let own: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(Self {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            copying: to.with_file_name(format!(".hatchdoor-copying-{own}")),
            aside: from.with_file_name(format!(".hatchdoor-moved-{own}")),
            folder,
            left: false,
        })
    }

    /// Whether there was a folder to move.
    pub fn is_of_a_folder(&self) -> bool {
        self.folder.is_some()
    }

    /// Where the folder itself is, and an error when that cannot be told: its
    /// disk can be away.
    pub fn found(&self) -> io::Result<&Path> {
        // Nothing else has that name.
        if self.aside.is_dir() {
            return Ok(&self.aside);
        }
        let Some(looks) = &self.folder else {
            return Err(not_there(&self.from));
        };
        if self.left && self.to.is_dir() {
            return Ok(&self.to);
        }
        // The new place last: a copy on another disk can have the same number.
        let places = [(&self.from, &self.to), (&self.to, &self.from)];
        let is_its_empty_place =
            |place: &Path| place == self.from && is_empty(place) && holds_something(&self.to);
        // Something else in the old place has the number of the folder where
        // numbers go by the path.
        let is_something_else = |place: &Path, other: &Path| {
            !is_as_old(looks, place)
                && !looks.has_the_like_of_it(place)
                && looks.has_the_like_of_it(other)
        };
        places
            .iter()
            .find(|(place, _)| looks.has_what_was_in_it(place))
            .or_else(|| {
                places.iter().find(|(place, other)| {
                    looks.has_its_number(place)
                        && !is_its_empty_place(place)
                        && !is_something_else(place, other)
                })
            })
            .map(|(place, _)| place.as_path())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "neither '{}' nor '{}' is known to be the folder that was to move",
                        self.from.display(),
                        self.to.display()
                    ),
                )
            })
    }

    /// The same route, told that the folder has left its old place. `None` when
    /// it can be found without.
    pub fn of_what_left(&self) -> io::Result<Option<Self>> {
        if self.aside.is_dir() || self.found().is_ok_and(|found| found == self.to) {
            return Ok(None);
        }
        if !self.to.is_dir() {
            return Err(not_there(&self.to));
        }
        Ok(Some(Self {
            // For when it is back in its old place.
            folder: Some(Looks::of(&self.to)?),
            left: true,
            ..self.clone()
        }))
    }

    /// Whether `other` is the same move.
    pub fn is_same_move(&self, other: &Self) -> bool {
        self.copying == other.copying
    }

    /// Delete the copy at the new place, of which the original was found. It
    /// gets the name of an unfinished one first, so that what a stop leaves of
    /// it is never taken for a copy somebody wrote in.
    fn remove_copy(&self) -> io::Result<()> {
        remove_whole(&self.copying)?;
        rename_to_free_place(&self.to, &self.copying)?;
        remove_whole(&self.copying)
    }

    /// Whether what stands at the new place is a copy with something else in it
    /// than the original.
    pub fn is_copy_changed(&self) -> io::Result<bool> {
        let folder = self.found()?;
        Ok(folder != self.to && self.to.exists() && !same(folder, &self.to)?)
    }

    /// Undo a move, wherever it stopped. What stands at the new place goes only
    /// when it is the same as the original. Otherwise it stays, and this is
    /// where.
    pub fn go_back(&self) -> io::Result<Option<&Path>> {
        let folder = self.found()?;
        remove_whole(&self.copying)?;
        if folder != self.from {
            remove_empty(&self.from)?;
            rename_to_free_place(folder, &self.from)?;
        }
        if fs::symlink_metadata(&self.to).is_err() {
            return Ok(None);
        }
        if !same(&self.from, &self.to)? {
            return Ok(Some(&self.to));
        }
        self.remove_copy()?;
        Ok(None)
    }

    /// Delete the original after everything else was done. One that could not
    /// be taken out of the way stays: nothing says any more that nobody uses
    /// it.
    pub fn clear_up(&self) -> io::Result<()> {
        if !self.aside.is_dir() {
            return Ok(());
        }
        // It is the only one while the disk of the other is away.
        if !self.to.is_dir() {
            return Err(not_there(&self.to));
        }
        remove_whole(&self.aside)
    }
}

fn not_there(folder: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("'{}' is not there", folder.display()),
    )
}

/// Until its parent is on the disk, a renamed folder can have its old name
/// again after a power cut.
fn sync_names_beside(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(parent) => sync(&File::open(parent)?),
        None => Ok(()),
    }
}

/// Not every filesystem can do this for a folder.
fn sync(opened: &File) -> io::Result<()> {
    match opened.sync_all() {
        Err(error) if matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOTSUP)) => Ok(()),
        done => done,
    }
}

/// Delete a folder of which there is another, the parts of it that were closed
/// to writing too.
fn remove_whole(folder: &Path) -> io::Result<()> {
    fn open_up(folder: &Path) -> io::Result<()> {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_up(&entry.path())?;
            }
        }
        Ok(())
    }
    let removed = match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            open_up(folder).and_then(|()| fs::remove_dir_all(folder))
        }
        done => done,
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

fn remove_empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

fn glimpses(folder: &Path) -> io::Result<BTreeMap<PathBuf, Glimpse>> {
    fn look(folder: &Path, seen: &mut BTreeMap<PathBuf, Glimpse>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let about = fs::symlink_metadata(&path)?;
            if about.is_dir() {
                look(&path, seen)?;
            }
            let glimpse = (
                about.ino(),
                about.len(),
                about.mtime(),
                about.mtime_nsec(),
                about.ctime(),
                about.ctime_nsec(),
            );
            seen.insert(path, glimpse);
        }
        Ok(())
    }
    let mut seen = BTreeMap::new();
    look(folder, &mut seen)?;
    Ok(seen)
}

fn changed(folder: &Path) -> io::Error {
    io::Error::other(format!(
        "'{}' changed while it was copied",
        folder.display()
    ))
}

/// Delete the folder `folder` with everything in it. With `keep_empty`, or when
/// it is a mount, the empty folder stays.
pub fn delete_folder(folder: &Path, keep_empty: bool) -> io::Result<()> {
    refuse_a_mount_inside(folder)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    if keep_empty {
        return Ok(());
    }
    match fs::remove_dir(folder) {
        Err(error) if error.raw_os_error() == Some(libc::EBUSY) => Ok(()),
        done => done,
    }
}

/// Another disk or folder of the host can be mounted inside. A rename would
/// take it along until the next start and no further, and a deletion would
/// empty it.
fn refuse_a_mount_inside(folder: &Path) -> io::Result<()> {
    let folder = folder.canonicalize()?;
    let mounts = match fs::read("/proc/self/mountinfo") {
        Ok(mounts) => mounts,
        // No such list on this system, so nothing to go by.
        Err(_) => return Ok(()),
    };
    let inside = mount_points(&mounts).find(|point| *point != folder && point.starts_with(&folder));
    match inside {
        None => Ok(()),
        Some(point) => Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            format!(
                "'{}' is mounted inside '{}'",
                point.display(),
                folder.display()
            ),
        )),
    }
}

/// The fifth field of each line, in which the kernel writes a space, a tab, a
/// line end and a backslash as an octal number.
fn mount_points(mounts: &[u8]) -> impl Iterator<Item = PathBuf> {
    mounts.split(|byte| *byte == b'\n').filter_map(|line| {
        let written = line.split(|byte| *byte == b' ').nth(4)?;
        let mut path = Vec::with_capacity(written.len());
        let mut rest = written;
        while let Some((&byte, after)) = rest.split_first() {
            let number = after.get(..3).filter(|_| byte == b'\\');
            let escaped = number
                .and_then(|digits| std::str::from_utf8(digits).ok())
                .and_then(|digits| u8::from_str_radix(digits, 8).ok());
            path.push(escaped.unwrap_or(byte));
            rest = if escaped.is_some() {
                &after[3..]
            } else {
                after
            };
        }
        Some(PathBuf::from(OsString::from_vec(path)))
    })
}

pub(crate) fn rename_to_free_place(from: &Path, to: &Path) -> io::Result<()> {
    let name = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    match rename_flagged_paths(&name(from)?, &name(to)?, RenameFlag::NoReplace) {
        Err(error)
            if to
                .parent()
                .is_some_and(|parent| flag_unavailable(parent, RenameFlag::NoReplace, &error)) =>
        {
            // This filesystem cannot do both in one step (ADR-26).
            match fs::symlink_metadata(to) {
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(missing) if missing.kind() == io::ErrorKind::NotFound => fs::rename(from, to),
                Err(error) => Err(error),
            }
        }
        done => done,
    }
}

/// Copy `from` to `to`, then read both and compare.
fn copy_checked(from: &Path, to: &Path) -> io::Result<()> {
    copy(from, to)?;
    if same(from, to)? {
        Ok(())
    } else {
        Err(changed(from))
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let about = fs::symlink_metadata(from)?;
    let kind = about.file_type();
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if kind.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let name = entry?.file_name();
            copy(&from.join(&name), &to.join(&name))?;
        }
    } else if kind.is_file() {
        // The permissions come with it.
        fs::copy(from, to)?;
    } else {
        return Err(io::Error::other(format!(
            "'{}' is neither a file nor a folder",
            from.display()
        )));
    }
    // What a note was last changed is part of it, and a folder's permissions
    // come last: they can forbid writing in it.
    let copied = File::open(to)?;
    copied.set_modified(about.modified()?)?;
    sync(&copied)?;
    fs::set_permissions(to, about.permissions())
}

fn same(one: &Path, other: &Path) -> io::Result<bool> {
    let (first, second) = (fs::symlink_metadata(one)?, fs::symlink_metadata(other)?);
    if first.file_type() != second.file_type() {
        return Ok(false);
    }
    if first.is_symlink() {
        return Ok(fs::read_link(one)? == fs::read_link(other)?);
    }
    if first.is_dir() {
        let names = |folder: &Path| -> io::Result<Vec<OsString>> {
            let entries = fs::read_dir(folder)?;
            let mut names: Vec<_> = entries
                .map(|entry| Ok(entry?.file_name()))
                .collect::<io::Result<_>>()?;
            names.sort();
            Ok(names)
        };
        let here = names(one)?;
        if here != names(other)? {
            return Ok(false);
        }
        for name in here {
            if !same(&one.join(&name), &other.join(&name))? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if first.len() != second.len() {
        return Ok(false);
    }
    let (mut one, mut other) = (File::open(one)?, File::open(other)?);
    let (mut left, mut right) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    loop {
        let read = one.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        other.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    fn vault(folder: &Path) {
        fs::create_dir_all(folder.join("notes")).expect("folder");
        fs::write(folder.join("Home.md"), "# Home\n").expect("note");
        fs::write(folder.join("notes/Plan.md"), "beans\n").expect("note");
        fs::set_permissions(folder.join("Home.md"), fs::Permissions::from_mode(0o640))
            .expect("mode");
        symlink("/etc/hostname", folder.join("away")).expect("link");
    }

    fn route(from: &Path, to: &Path) -> Route {
        Route::new(from, to).expect("route")
    }

    /// The same move, of a folder that has the number of `like` by now, or one
    /// nothing else has.
    fn numbered(mut way: Route, like: Option<&Path>) -> Route {
        let looks = way.folder.as_mut().expect("a folder");
        looks.inode = like.map_or(u64::MAX, |folder| {
            fs::metadata(folder).expect("folder").ino()
        });
        way
    }

    #[test]
    fn a_folder_moves_only_to_a_free_place_and_can_go_back() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        vault(&from);
        fs::create_dir(&to).expect("taken");
        assert!(move_folder(route(&from, &to), false).is_err());
        assert!(from.join("Home.md").is_file());
        fs::remove_dir(&to).expect("free");

        let moved = move_folder(route(&from, &to), true).expect("move");
        assert!(to.join("notes/Plan.md").is_file());
        assert_eq!(fs::read_dir(&from).expect("kept").count(), 0);
        moved.undo().expect("undo");
        assert!(from.join("notes/Plan.md").is_file());
        assert!(!to.exists());
    }

    /// `/dev/shm` is a disk of its own on Linux.
    #[test]
    fn between_two_disks_the_original_goes_only_at_the_end() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        let changed = fs::metadata(from.join("Home.md"))
            .and_then(|about| about.modified())
            .expect("time");

        let mut moved = move_folder(route(&from, &to), false).expect("move");
        assert!(from.join("Home.md").is_file());
        let about = fs::metadata(to.join("Home.md")).expect("copied");
        assert_eq!(about.modified().expect("time"), changed);
        assert_eq!(about.permissions().mode() & 0o777, 0o640);
        assert_eq!(
            fs::read_link(to.join("away")).expect("still a link"),
            Path::new("/etc/hostname")
        );
        moved.let_go().expect("let go");
        assert!(!from.exists());
        moved.finish().expect("finish");
        assert_eq!(fs::read_dir(here.path()).expect("folder").count(), 0);
        assert!(Path::new("/etc/hostname").exists());

        let mut back = move_folder(route(&to, &from), false).expect("move");
        back.let_go().expect("let go");
        back.undo().expect("undo");
        assert!(to.join("Home.md").is_file());
        assert!(!from.exists());
    }

    #[test]
    fn what_changed_in_the_original_since_the_copy_keeps_it() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        for path in ["notes/Plan.md", "notes/New.md"] {
            let mut moved = move_folder(route(&from, &to), false).expect("move");
            fs::write(from.join(path), "peas!\n").expect("write");
            moved.let_go().expect_err("the copy does not have it");
            moved.undo().expect("undo");
            assert!(!to.exists());
            assert_eq!(
                fs::read_to_string(from.join(path)).expect("note"),
                "peas!\n"
            );
        }
    }

    /// What is not in the original any more is in the copy.
    #[test]
    fn a_copy_goes_whatever_became_of_the_original() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        let mut moved = move_folder(route(&from, &to), false).expect("move");
        fs::remove_file(from.join("notes/Plan.md")).expect("remove");
        moved.let_go().expect_err("the copy has more");
        moved.undo().expect("undo");
        assert_eq!(fs::read_dir(there.path()).expect("folder").count(), 0);
        assert!(from.join("Home.md").is_file());
    }

    /// As with a Vault that is the mount of a Docker install, whose parent is
    /// root's.
    #[test]
    fn a_folder_whose_parent_is_somebody_elses_is_emptied() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        let locked = |mode| {
            fs::set_permissions(here.path(), fs::Permissions::from_mode(mode)).expect("mode");
        };
        locked(0o555);
        let done = move_folder(route(&from, &to), true).and_then(|mut moved| {
            moved.let_go()?;
            assert_eq!(moved.original(), Some(from.as_path()));
            moved.finish()
        });
        locked(0o755);
        done.expect("moved");
        assert!(to.join("notes/Plan.md").is_file());
        assert_eq!(fs::read_dir(&from).expect("kept").count(), 0);
    }

    #[test]
    fn a_copy_leaves_alone_what_is_in_its_way() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        let way = route(&from, &to);
        for taken in [&way.copying, &way.to] {
            fs::create_dir(taken).expect("somebody else's");
            fs::write(taken.join("mine.md"), "mine").expect("file");
            move_folder(way.clone(), false).expect_err("taken");
            assert!(taken.join("mine.md").is_file());
            assert!(from.join("notes/Plan.md").is_file());
            fs::remove_dir_all(taken).expect("free");
        }
        let left = fs::read_dir(there.path()).expect("folder").count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_copy_with_a_folder_closed_to_writing_goes_too() {
        let here = TempDir::new().expect("folder");
        let Ok(there) = TempDir::new_in("/dev/shm") else {
            return;
        };
        let (from, to) = (here.path().join("garden"), there.path().join("garden"));
        vault(&from);
        let closed = |mode| {
            fs::set_permissions(from.join("notes"), fs::Permissions::from_mode(mode)).expect("mode")
        };
        closed(0o555);
        let undone = move_folder(route(&from, &to), false).and_then(MovedFolder::undo);
        closed(0o755);
        undone.expect("undo");
        assert_eq!(fs::read_dir(there.path()).expect("folder").count(), 0);
        assert!(from.join("notes/Plan.md").is_file());
    }

    /// As when the disk of the new place is away at the next start.
    #[test]
    fn the_original_stays_while_the_new_place_is_not_there() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        vault(&from);
        let way = route(&from, &to);
        fs::rename(&from, &way.aside).expect("let go");
        way.clear_up().expect_err("the only one");
        assert!(way.aside.join("Home.md").is_file());
        copy(&way.aside, &to).expect("there again");
        way.clear_up().expect("cleared");
        assert!(!way.aside.exists() && to.join("Home.md").is_file());
    }

    #[test]
    fn a_move_that_stopped_anywhere_goes_back() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        vault(&from);
        let way = route(&from, &to);
        let is_back = || {
            assert_eq!(way.go_back().expect("back"), None);
            assert!(from.join("notes/Plan.md").is_file());
            assert_eq!(fs::read_dir(root.path()).expect("folder").count(), 1);
        };
        // Not begun, then in the middle of a copy.
        is_back();
        fs::create_dir_all(way.copying.join("notes")).expect("the beginning of a copy");
        fs::write(way.copying.join("notes/Plan.md"), "be").expect("half a note");
        is_back();

        copy(&from, &to).expect("copied");
        is_back();
        copy(&from, &to).expect("copied");
        fs::rename(&from, &way.aside).expect("let go");
        is_back();

        fs::rename(&from, &to).expect("renamed");
        fs::create_dir(&from).expect("the empty mount");
        is_back();
    }

    /// Where a folder's number goes by its path, whatever is in the old place
    /// has the number the folder had there.
    #[test]
    fn another_folder_with_the_number_of_the_first_is_not_taken_for_it() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("other/garden"));
        fs::create_dir(root.path().join("other")).expect("folder");
        vault(&from);
        let way = route(&from, &to);
        fs::rename(&from, &to).expect("move");
        fs::create_dir(&from).expect("folder");
        fs::write(from.join("Mine.md"), "somebody's own").expect("note");
        // As after a change of owner of everything there.
        for entry in fs::read_dir(&to).expect("folder") {
            // A rename touches a link itself.
            let path = entry.expect("entry").path();
            let other = root.path().join("touched");
            fs::rename(&path, &other).expect("away");
            fs::rename(&other, &path).expect("and back");
        }
        let way = numbered(way, Some(&from));
        let error = way.go_back().expect_err("it cannot be told");
        for place in [&from, &to] {
            assert!(error.to_string().contains(&place.display().to_string()));
        }
        assert!(from.join("Mine.md").is_file() && to.join("notes/Plan.md").is_file());
    }

    /// A Vault of one note, which somebody edited after the stop.
    #[test]
    fn an_original_with_nothing_as_it_was_is_still_told_from_its_copy() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("copy"));
        fs::create_dir(&from).expect("folder");
        if fs::metadata(&from).expect("folder").created().is_err() {
            return;
        }
        fs::write(from.join("Home.md"), "porridge").expect("note");
        let way = route(&from, &to);
        copy(&from, &to).expect("copy");
        fs::write(from.join("Home.md"), "porridge and beans").expect("edit");
        assert_eq!(way.go_back().expect("back"), Some(to.as_path()));
        assert!(from.is_dir());
    }

    /// A stop in the middle of deleting a copy must not leave half of it with
    /// the name of a whole one.
    #[test]
    fn a_copy_that_cannot_be_deleted_stays_whole_until_it_can() {
        let root = TempDir::new().expect("folder");
        let parent = root.path().join("other");
        let (from, to) = (root.path().join("garden"), parent.join("garden"));
        fs::create_dir(&parent).expect("folder");
        vault(&from);
        let way = route(&from, &to);
        copy(&from, &to).expect("copy");
        let close = |mode| {
            fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).expect("mode");
        };
        close(0o555);
        way.go_back().expect_err("closed");
        assert!(same(&from, &to).expect("compared"));
        close(0o755);
        assert_eq!(way.go_back().expect("back"), None);
        assert_eq!(fs::read_dir(&parent).expect("folder").count(), 0);
        assert!(from.join("notes/Plan.md").is_file());
    }

    #[test]
    fn an_empty_folder_goes_back_too() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        fs::create_dir(&from).expect("folder");
        let way = route(&from, &to);
        copy(&from, &to).expect("copied");
        assert_eq!(way.go_back().expect("back"), None);
        assert!(from.is_dir() && !to.exists());
    }

    /// As on a filesystem that numbers a folder by its path, or anew at every
    /// start.
    #[test]
    fn a_folder_with_another_number_is_found_by_what_is_in_it() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        vault(&from);
        let way = route(&from, &to);
        let way = numbered(way, None);
        assert_eq!(way.found().expect("not begun"), from);
        fs::rename(&from, &to).expect("renamed");
        assert_eq!(way.found().expect("moved"), to);
        // Somebody else's folder has the number by now.
        fs::create_dir(&from).expect("folder");
        fs::write(from.join("Other.md"), "other").expect("note");
        let way = numbered(way, Some(&from));
        assert_eq!(way.found().expect("moved"), to);
        way.go_back().expect_err("its place is taken");
        assert!(from.join("Other.md").is_file() && to.join("Home.md").is_file());

        // Neither is it: a copy, and an empty place where a disk was.
        fs::remove_dir_all(&from).expect("free");
        fs::rename(&to, &from).expect("back");
        copy(&from, &to).expect("copied");
        fs::rename(&from, root.path().join("away")).expect("away");
        fs::create_dir(&from).expect("the mount point");
        let way = numbered(way, Some(&from));
        way.go_back().expect_err("it can't be told");
        fs::remove_dir_all(&to).expect("its disk is away too");
        way.go_back().expect_err("it can't be told");
    }

    #[test]
    fn an_empty_folder_with_another_number_is_found_too() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        fs::create_dir(&from).expect("folder");
        let way = route(&from, &to);
        let way = numbered(way, None);
        fs::rename(&from, &to).expect("renamed");
        assert_eq!(way.go_back().expect("back"), None);
        assert!(from.is_dir() && !to.exists());
    }

    #[test]
    fn going_back_deletes_nothing_that_is_nowhere_else() {
        let root = TempDir::new().expect("folder");
        let (from, to) = (root.path().join("garden"), root.path().join("home"));
        vault(&from);
        let way = route(&from, &to);
        copy(&from, &to).expect("copied");
        fs::write(to.join("notes/Plan.md"), "peas!\n").expect("somebody wrote in the copy");
        assert!(way.is_copy_changed().expect("read"));
        assert_eq!(way.go_back().expect("back"), Some(to.as_path()));
        assert_eq!(
            fs::read_to_string(to.join("notes/Plan.md")).expect("note"),
            "peas!\n"
        );

        // The disk of the original is away: an empty folder is in its place.
        let away = root.path().join("away");
        fs::rename(&from, &away).expect("away");
        fs::create_dir(&from).expect("the mount point");
        way.go_back().expect_err("not there");
        way.clear_up().expect("nothing to do");
        assert!(to.join("Home.md").is_file());
        assert_eq!(fs::read_dir(&from).expect("empty").count(), 0);
    }

    #[test]
    fn a_mount_point_is_read_as_the_kernel_writes_it() {
        let listed = b"36 35 98:0 /mnt1 /data/my\\040notes rw,noatime - ext4 /dev/root rw\n";
        assert_eq!(
            mount_points(listed).collect::<Vec<_>>(),
            [Path::new("/data/my notes")]
        );
    }

    #[test]
    fn deleting_a_folder_leaves_what_a_link_in_it_leads_to() {
        let root = TempDir::new().expect("folder");
        let (folder, other) = (root.path().join("garden"), root.path().join("other"));
        vault(&folder);
        fs::create_dir(&other).expect("folder");
        fs::write(other.join("kept.md"), "kept").expect("file");
        symlink(&other, folder.join("notes/other")).expect("link");
        delete_folder(&folder, false).expect("delete");
        assert!(!folder.exists());
        assert!(other.join("kept.md").is_file());
    }
}
