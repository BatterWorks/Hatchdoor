//! The people folder, and the home folder each person has in it (ADR-60).
//!
//! The operator makes the people folder; Hatchdoor never does, because a
//! container's own copy of it would not survive a restart. Inside it Hatchdoor
//! makes one folder per person. Nothing here decides who may ask for what:
//! `people` knows whose home folder is whose, and Vault management what goes
//! in it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::folder_listing::{is_plain_name, same_name};
use crate::vault_registry::{
    VaultId, VaultRegistryState, VaultRegistryStore, canonical_or_normalized, paths_overlap,
};

pub const PEOPLE_PATH: &str = "HATCHDOOR_PEOPLE_PATH";
const DEFAULT_PEOPLE_PATH: &str = "/data/people";
/// Where an install whose `/data` is something else can have it.
const OTHER_PEOPLE_PATH: &str = "/people";

/// Where home folders go on this instance.
#[derive(Clone)]
pub struct HomeFolders {
    /// `None` when the default place holds something else, such as the Vault
    /// mount of an older install.
    place: Option<PathBuf>,
    registry: VaultRegistryStore,
}

/// Whether home folders can be made at this moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeopleFolder {
    Ready(PathBuf),
    /// Nobody made one.
    Missing,
    /// These Vaults are the people folder, hold it or are a folder directly
    /// inside it.
    TakenBy(Vec<(VaultId, String)>),
    /// The Vault list cannot be read, so nothing says what is in the way.
    Unknown,
}

/// What an operator adds to the setup file to get a people folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetupToAdd {
    /// The line under `volumes`.
    pub volume: String,
    /// The line under `environment`, where the default place will not do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
}

/// Why a Vault does not get a folder in a home folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeFolderError {
    NoPeopleFolder(SetupToAdd),
    /// The Vaults with these names are where the home folders go.
    TakenBy(Vec<String>),
    /// Nobody is on file whose home folder it could be.
    NobodyHere,
    /// The name of the Vault cannot be that of a folder.
    NoFolderName(String),
    /// Something with that name is there.
    Taken(String),
    /// Hatchdoor may not write in this folder.
    NotWritable(PathBuf),
    /// The disk refused. The reason is for the log.
    Failed(String),
}

impl HomeFolderError {
    fn failed(error: io::Error, folder: &Path) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Self::NotWritable(folder.to_path_buf())
            }
            _ => Self::Failed(format!("'{}': {error}", folder.display())),
        }
    }
}

/// A place the people folder has to stay apart from, as the operator knows it.
pub struct ApartFrom<'a> {
    pub called: &'static str,
    pub path: &'a Path,
}

impl HomeFolders {
    /// Read `configured`, the value of [`PEOPLE_PATH`]. A path the operator
    /// chose that overlaps one of `others` is an error, which refuses the
    /// start. When only the default does, there is no people folder.
    pub fn at_configured_path(
        configured: Option<&str>,
        others: &[ApartFrom<'_>],
        registry: VaultRegistryStore,
    ) -> Result<Self, String> {
        let chosen = configured.map(str::trim).filter(|path| !path.is_empty());
        let place = PathBuf::from(chosen.unwrap_or(DEFAULT_PEOPLE_PATH));
        let resolved = canonical_or_normalized(&place);
        let overlapping = others
            .iter()
            .find(|other| paths_overlap(&resolved, &canonical_or_normalized(other.path)));
        let place = match overlapping {
            None => Some(place),
            Some(_) if chosen.is_none() => None,
            Some(other) => {
                return Err(format!(
                    "{PEOPLE_PATH} is '{}', which holds or sits inside {} ('{}'). Give the people \
                     folder a place of its own.",
                    place.display(),
                    other.called,
                    other.path.display()
                ));
            }
        };
        Ok(Self { place, registry })
    }

    pub fn people_folder(&self) -> PeopleFolder {
        let Some(place) = &self.place else {
            return PeopleFolder::Missing;
        };
        if !place.is_dir() {
            return PeopleFolder::Missing;
        }
        let place = canonical_or_normalized(place);
        let Ok(VaultRegistryState::Ready(listed)) = self.registry.load() else {
            return PeopleFolder::Unknown;
        };
        let in_the_way: Vec<_> = listed
            .definitions()
            .filter(|vault| {
                let root = canonical_or_normalized(&self.registry.vault_path(vault));
                takes_the_people_folder(&root, &place)
            })
            .map(|vault| (vault.vault_id(), vault.name().to_string()))
            .collect();
        if in_the_way.is_empty() {
            PeopleFolder::Ready(place)
        } else {
            PeopleFolder::TakenBy(in_the_way)
        }
    }

    /// What gives a Compose install a people folder.
    pub fn setup_to_add(&self) -> SetupToAdd {
        match &self.place {
            Some(place) => SetupToAdd {
                volume: format!("- ./people:{}", place.display()),
                variable: None,
            },
            // The default place is inside something else here, so the folder
            // needs another one, and Hatchdoor has to be told.
            None => SetupToAdd {
                volume: format!("- ./people:{OTHER_PEOPLE_PATH}"),
                variable: Some(format!("{PEOPLE_PATH}: {OTHER_PEOPLE_PATH}")),
            },
        }
    }

    /// Whether a Vault with `folder` as its own would leave no room for home
    /// folders: the people folder, one that holds it, or a home folder.
    pub fn takes_a_home(&self, folder: &Path) -> bool {
        self.place.as_deref().is_some_and(|place| {
            takes_the_people_folder(
                &canonical_or_normalized(folder),
                &canonical_or_normalized(place),
            )
        })
    }

    /// Where the home folder called `name` is, made when it is not there.
    pub fn home(&self, name: &str) -> Result<PathBuf, HomeFolderError> {
        match self.people_folder() {
            PeopleFolder::Ready(place) => {
                let on_disk = self
                    .make_home(name)
                    .map_err(|error| HomeFolderError::failed(error, &place))?;
                Ok(place.join(on_disk.as_deref().unwrap_or(name)))
            }
            PeopleFolder::Missing => Err(HomeFolderError::NoPeopleFolder(self.setup_to_add())),
            PeopleFolder::TakenBy(vaults) => Err(HomeFolderError::TakenBy(
                vaults.into_iter().map(|(_, name)| name).collect(),
            )),
            PeopleFolder::Unknown => Err(HomeFolderError::Failed(
                "the Vault list cannot be read, so nothing says where home folders can go"
                    .to_string(),
            )),
        }
    }

    /// The home folder called `name`, made when it is not there. A folder with
    /// the same name in other capitals or with its accents encoded another way
    /// is that folder, so this answers with the name it has on disk. `None`
    /// without a people folder.
    pub fn make_home(&self, name: &str) -> io::Result<Option<String>> {
        let PeopleFolder::Ready(place) = self.people_folder() else {
            return Ok(None);
        };
        let on_disk = match name_on_disk(&place, name)? {
            Some(there) => there,
            None => {
                fs::create_dir(place.join(name))?;
                name.to_string()
            }
        };
        // Never through a link: it could lead anywhere on the server.
        if !fs::symlink_metadata(place.join(&on_disk))?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("'{on_disk}' in the people folder is not a folder"),
            ));
        }
        Ok(Some(on_disk))
    }
}

/// The place for a folder called `name` in the home folder `home`, when that
/// is a plain name and nothing there has it, in other capitals either.
pub(crate) fn free_place(home: &Path, name: &str) -> Result<PathBuf, HomeFolderError> {
    if !is_plain_name(name) {
        return Err(HomeFolderError::NoFolderName(name.to_string()));
    }
    match name_on_disk(home, name).map_err(|error| HomeFolderError::failed(error, home))? {
        Some(there) => Err(HomeFolderError::Taken(there)),
        None => Ok(home.join(name)),
    }
}

/// Make the folder `place`, which [`free_place`] picked.
pub(crate) fn make_folder(place: &Path) -> Result<(), HomeFolderError> {
    let (home, name) = (place.parent().unwrap_or(place), place.file_name());
    fs::create_dir(place).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => {
            HomeFolderError::Taken(name.unwrap_or_default().to_string_lossy().into_owned())
        }
        _ => HomeFolderError::failed(error, home),
    })
}

/// Whether a Vault at `root` leaves no room for home folders in `place`: it is
/// the people folder, holds it, or is a home folder itself.
pub(crate) fn takes_the_people_folder(root: &Path, place: &Path) -> bool {
    place.starts_with(root) || root.parent() == Some(place)
}

/// The entry of `place` that has this name, the exact spelling first.
fn name_on_disk(place: &Path, name: &str) -> io::Result<Option<String>> {
    let mut same: Vec<String> = Vec::new();
    for entry in fs::read_dir(place)? {
        if let Ok(there) = entry?.file_name().into_string()
            && same_name(&there, name)
        {
            same.push(there);
        }
    }
    same.sort_by_key(|there| (there != name, there.clone()));
    Ok(same.into_iter().next())
}
