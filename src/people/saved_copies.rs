//! Copies of the record an update leaves behind (ADR-61 decision 6), for the way
//! back to the version before it. Each is a folder in `saved-copies` in the
//! state folder, called after the version that was left and the moment. The
//! copies hold the same secrets as the files they were made from and get the
//! same protection.
//!
//! A later version that changes the format of the state folder's files calls
//! [`save`] before it writes any, with the people files among them.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::*;
use crate::instance_state::base_version;

const FOLDER: &str = "saved-copies";
/// The newest ones. More would keep old keys and tokens around for nothing.
const KEPT: usize = 3;
/// A copy under way. It gets its own name once it is whole.
const UNFINISHED: &str = ".unfinished";
/// What the copy of a release is called that kept no record of its version.
const BEFORE_VERSIONS: &str = "2.7-or-older";

/// The section of the bookkeeping file that says this instance began with
/// people, on a version of 3.0 or later.
const FRESH_SECTION: &str = "began_with_people";

/// Whether 2.x was the last to run here: there is a Vault list, which every
/// release from 2.5.0 on writes, and nothing says that a later version began it
/// or wrote the people files. True again after the trip back, once the operator
/// put the copy in place.
pub fn left_by_2x(registry_path: &Path, instance_state: &InstanceStateStore) -> bool {
    let is_fresh = || {
        instance_state
            .section::<serde_json::Value>(FRESH_SECTION)
            .is_some()
    };
    // People files beside a bookkeeping file that is gone: somebody deleted that
    // one here. A 2.x that kept none leaves ours alone.
    let lost_its_record = || {
        instance_state.last_version().is_none()
            && instance_state
                .path()
                .with_file_name(files::PEOPLE_FILE)
                .exists()
    };
    registry_path.exists() && !were_written(instance_state) && !is_fresh() && !lost_its_record()
}

/// Note that this instance begins here, before its Vault list is written. A
/// first start cut short, or a demo that becomes an instance with people, is
/// then no update from 2.x.
pub fn note_a_fresh_start(instance_state: &InstanceStateStore) {
    let began = serde_json::json!({"version": crate::config::version_string()});
    if let Err(error) = instance_state.write_section(FRESH_SECTION, &began) {
        tracing::warn!("Could not record that this instance began here: {error}");
    }
}

/// What an update leaves behind.
pub struct Record<'a> {
    /// What the operator made: the Vault list and the settings.
    pub theirs: &'a [&'a Path],
    /// What Hatchdoor notes for itself, some of it at each start.
    pub bookkeeping: &'a [&'a Path],
}

/// Save a copy of the files of `record` that exist, and drop the oldest copies.
/// When the newest one is of the same version, with the same Vault list and
/// settings, that is the copy: starts that fail one after the other must not
/// push it out.
pub fn save(
    state_dir: &Path,
    instance_state: &InstanceStateStore,
    record: &Record,
    now: SystemTime,
) -> Result<PathBuf, String> {
    let all = state_dir.join(FOLDER);
    let failed = |what: &Path, error: std::io::Error| {
        format!(
            "could not save a copy of this Hatchdoor's record in '{}': {}: {error}",
            all.display(),
            what.display()
        )
    };
    let read = |file: &Path| match std::fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(file, error)),
    };
    let label = label_of(instance_state);
    if let Some(newest) = newest_first(state_dir).into_iter().next() {
        // One of those starts notes its own version.
        let mut is_the_same =
            is_called(&newest, &label) || label == base_version(&crate::config::version_string());
        for file in record.theirs {
            let copied = newest.join(file.file_name().unwrap_or_default());
            is_the_same &= read(file)? == read(&copied).ok().flatten();
        }
        if is_the_same {
            return Ok(newest);
        }
    }
    let mut contents = Vec::new();
    for file in record.theirs.iter().chain(record.bookkeeping) {
        if let Some(bytes) = read(file)? {
            contents.push((file.file_name().unwrap_or_default(), bytes));
        }
    }

    let unfinished = all.join(UNFINISHED);
    if let Err(error) = std::fs::remove_dir_all(&unfinished)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(failed(&unfinished, error));
    }
    for folder in [&all, &unfinished] {
        make_private_folder(folder).map_err(|error| failed(folder, error))?;
    }
    for (name, bytes) in &contents {
        files::replace(&unfinished.join(name), bytes, None)?;
    }
    let copy = free_name(&all, &label, now);
    std::fs::rename(&unfinished, &copy).map_err(|error| failed(&copy, error))?;
    // The new name is on the disk once its folder is. Windows has no such step.
    #[cfg(unix)]
    std::fs::File::open(&all)
        .and_then(|folder| folder.sync_all())
        .map_err(|error| failed(&all, error))?;
    for old in newest_first(state_dir).into_iter().skip(KEPT) {
        if let Err(error) = std::fs::remove_dir_all(&old) {
            tracing::warn!("Could not remove the old copy '{}': {error}", old.display());
        }
    }
    Ok(copy)
}

/// Whether this instance came from 2.x, as far as the copies still say.
pub fn came_from_2x(state_dir: &Path) -> bool {
    newest_first(state_dir).iter().any(|copy| is_of_2x(copy))
}

/// Whether the people files name nobody yet, or are not there. Once they do, an
/// update was finished before this start.
pub fn nobody_is_on_file(state_dir: &Path) -> bool {
    match files::load(state_dir) {
        Loaded::Missing => true,
        Loaded::Usable(records) => records.people.is_empty(),
        Loaded::Damaged(_) => false,
    }
}

/// What whoever runs the server does about a people file that is damaged, with
/// the copies there are. Hatchdoor itself puts none back: that could bring back
/// a key somebody cancelled.
pub(super) fn what_to_put_back(state_dir: &Path) -> String {
    let copies = newest_first(state_dir);
    if copies.is_empty() {
        return "Put back the state folder from a backup, then restart Hatchdoor. It saved no \
                copies of its own here."
            .to_string();
    }
    let named: Vec<String> = copies
        .iter()
        .map(|copy| {
            let of_2x = if is_of_2x(copy) {
                " (from Hatchdoor 2.x, with no people in it: it is for going back to 2.x)"
            } else {
                ""
            };
            format!("'{}'{of_2x}", copy.display())
        })
        .collect();
    format!(
        "Put back the state folder from a backup, or a copy Hatchdoor saved, then restart \
         Hatchdoor. The saved copies are {}.",
        named.join(", ")
    )
}

fn is_of_2x(copy: &Path) -> bool {
    !copy.join(files::PEOPLE_FILE).exists()
}

/// Not the one under way.
fn newest_first(state_dir: &Path) -> Vec<PathBuf> {
    let Ok(folder) = std::fs::read_dir(state_dir.join(FOLDER)) else {
        return Vec::new();
    };
    let mut copies: Vec<(String, PathBuf)> = folder
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (_, moment) = name.rsplit_once('_')?;
            // Not a folder somebody else put there.
            let is_ours = moment.len() == "20270115T080000Z".len()
                && moment.starts_with(|first: char| first.is_ascii_digit())
                && moment.ends_with('Z');
            is_ours.then(|| (moment.to_string(), entry.path()))
        })
        .filter(|(_, path)| path.is_dir())
        .collect();
    copies.sort();
    copies.into_iter().rev().map(|(_, path)| path).collect()
}

/// The version being left, as the name of a copy has it.
fn label_of(instance_state: &InstanceStateStore) -> String {
    let version = instance_state.last_version();
    let version = version.as_deref().unwrap_or(BEFORE_VERSIONS);
    let fits = |each: char| each.is_ascii_alphanumeric() || matches!(each, '.' | '-');
    version
        .chars()
        .map(|each| if fits(each) { each } else { '-' })
        .collect()
}

fn is_called(copy: &Path, label: &str) -> bool {
    let name = copy.file_name().and_then(std::ffi::OsStr::to_str);
    name.and_then(|name| name.rsplit_once('_'))
        .is_some_and(|(called, _)| called == label)
}

/// `2.12.1_20270115T080000Z`, or with the seconds after it when that is taken.
/// No colons, which some of the disks people mount refuse in a name.
fn free_name(all: &Path, label: &str, now: SystemTime) -> PathBuf {
    (0..)
        .map(|later| {
            let moment = written_time(now + Duration::from_secs(later)).replace(['-', ':'], "");
            all.join(format!("{label}_{moment}"))
        })
        .find(|path| !path.exists())
        .expect("a moment with no copy")
}

fn make_private_folder(path: &Path) -> std::io::Result<()> {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(path)
}
