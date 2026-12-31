//! Where a new Vault goes: a folder of its own in a home folder, unless an
//! admin connects one that is there already (ADR-60 decisions 5 to 7).

use super::*;
use crate::git::{HomeClone, RetiredCheckout, home_clone};
use crate::home_folders::{self, HomeFolderError};
use crate::vault_registry::{normalize_structural_source, same_source_identity};

/// The source a new Vault is listed with, and the folder made for it.
pub(super) struct Placed {
    pub source: VaultSource,
    pub made: Option<MadeFolder>,
}

/// A folder Hatchdoor just made for a Vault that is not on the list yet.
pub(super) struct MadeFolder {
    pub path: PathBuf,
    /// Whether it waits for a download from Git, and the subfolder of it the
    /// Vault is in.
    pub clone: Option<Option<PathBuf>>,
}

impl MadeFolder {
    /// The Vault was not added after all. Whatever somebody put in the folder
    /// meanwhile stays, and the folder with it.
    pub fn take_back(&self) {
        let emptied = match &self.clone {
            Some(subdirectory) => home_clone::discard(&self.path, subdirectory.as_deref()),
            None => Ok(()),
        };
        if let Err(error) = emptied.and_then(|()| std::fs::remove_dir(&self.path)) {
            error!(
                folder = %self.path.display(),
                %error,
                "could not remove the folder made for a Vault that was not added"
            );
        }
    }
}

/// How an edit starts a clone in a home folder over.
pub(super) struct CloneReplaced {
    pub repository: PathBuf,
    pub previous_subdirectory: Option<PathBuf>,
    pub next_subdirectory: Option<PathBuf>,
}

impl VaultCollectionManagement<'_> {
    /// Where the Vault goes that `asked` describes, making the folder when it
    /// is to have a new one.
    pub(super) fn place(
        &self,
        name: &str,
        asked: DescribedSource,
    ) -> Result<Placed, VaultOperationError> {
        match asked {
            DescribedSource::NewFolder {} => {
                let home = self.state.people.home_of(&self.access);
                let made = home
                    .and_then(|home| home_folders::make_folder(&home, name.trim()))
                    .map_err(|error| self.home_error(error))?;
                Ok(Placed {
                    source: VaultSource::Local { path: made.clone() },
                    made: Some(MadeFolder {
                        path: made,
                        clone: None,
                    }),
                })
            }
            DescribedSource::ManagedGit { .. } => self.place_clone(name, asked),
            DescribedSource::Local { .. } | DescribedSource::ExistingGit { .. } => {
                if self.access.chooses_folders().is_err() {
                    return Err(self.folder_needs_admin(None));
                }
                let source = asked
                    .resolved_against(None)
                    .ok_or_else(|| no_folder_named(None))?;
                self.ensure_folder_allowed(&source, None, None)?;
                self.ensure_no_home(&source, None)?;
                Ok(Placed { source, made: None })
            }
        }
    }

    /// Whether a clone may go where 2.x put it when there is no home for it:
    /// one of an admin, and before the setup one of the token of 2.x.
    fn may_go_to_the_state_folder(&self, error: &HomeFolderError) -> bool {
        match error {
            HomeFolderError::NoPeopleFolder(_) | HomeFolderError::TakenBy(_) => {
                self.access.runs_the_instance().is_ok()
            }
            HomeFolderError::NobodyHere => self.access.chooses_folders().is_ok(),
            _ => false,
        }
    }

    /// Only an admin, or an admin key, names a folder of the server. An agent
    /// hears which level its key has and which one that takes.
    pub(super) fn folder_needs_admin(&self, vault_id: Option<VaultId>) -> VaultOperationError {
        if let Err(refused @ Refused::TokenFrom2xIsLimited) = self.access.chooses_folders() {
            return VaultOperationError::refused(&refused, vault_id);
        }
        let mut message =
            "Only an admin can choose a folder on the server for a Vault. Nothing changed."
                .to_string();
        if let Err(refused @ Refused::KeyTooLow { .. }) = self.access.key_has(KeyLevel::Admin) {
            message = format!("{message} {}", refused.told().message);
        }
        VaultOperationError::new("vault_folder_needs_admin", message, vault_id, false)
    }

    /// A Git import goes into the home folder of whoever makes it. Where there
    /// is none to go to, one of an admin or an admin key goes where 2.x put it,
    /// and so does one of the token of 2.x while there is no person yet.
    pub(super) fn place_clone(
        &self,
        name: &str,
        asked: DescribedSource,
    ) -> Result<Placed, VaultOperationError> {
        let in_the_state_folder = asked
            .resolved_against(None)
            .ok_or_else(|| self.folder_needs_admin(None))?;
        let in_the_state_folder = normalize_structural_source(in_the_state_folder)
            .map_err(|error| registry_error(error, None))?;
        let VaultSource::ManagedGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } = in_the_state_folder.clone()
        else {
            return Err(self.folder_needs_admin(None));
        };
        let home = match self.state.people.home_of(&self.access) {
            Ok(home) => home,
            Err(error) if self.may_go_to_the_state_folder(&error) => {
                return Ok(Placed {
                    source: in_the_state_folder,
                    made: None,
                });
            }
            Err(error) => return Err(self.home_error(error)),
        };
        let path = home_folders::make_folder(&home, name.trim())
            .map_err(|error| self.home_error(error))?;
        let made = MadeFolder {
            path: path.clone(),
            clone: Some(vault_subdirectory.clone()),
        };
        if let Err(error) = home_clone::prepare(&path, vault_subdirectory.as_deref()) {
            made.take_back();
            return Err(internal_error(error.to_string(), None));
        }
        Ok(Placed {
            source: VaultSource::ExistingGit {
                repository_path: path,
                repository_url: Some(repository_url),
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
            made: Some(made),
        })
    }

    /// Refuse a source on the people folder or on a home folder: the Vaults
    /// inside would be part of it. One the Vault is on already may stay.
    pub(super) fn ensure_no_home(
        &self,
        source: &VaultSource,
        previous: Option<&VaultSource>,
    ) -> Result<(), VaultOperationError> {
        let (Some(homes), Some(folders)) = (
            self.state.people.home_folders(),
            LocalFolders::resolved(source),
        ) else {
            return Ok(());
        };
        let stays = previous.and_then(LocalFolders::resolved).as_ref() == Some(&folders);
        let takes_one = homes.takes_a_home(&folders.checked) || homes.takes_a_home(&folders.read);
        if stays || !takes_one {
            return Ok(());
        }
        Err(VaultOperationError::new(
            "vault_folder_is_a_home",
            "People's own Vaults are kept in this folder, so it can't be a Vault itself. Choose a folder inside someone's home folder, or one elsewhere.",
            None,
            false,
        ))
    }

    /// What somebody is told who gets no folder in a home folder.
    pub(super) fn home_error(&self, error: HomeFolderError) -> VaultOperationError {
        let (code, message) = match error {
            HomeFolderError::NoPeopleFolder(add) => {
                let variable = add.variable.map_or_else(String::new, |line| {
                    format!(" Add this line under `environment` too: {line}")
                });
                (
                    "no_people_folder",
                    format!(
                        "This server has no place for home folders yet. Whoever runs it can add this line under `volumes` in its setup file, then restart Hatchdoor: {}{variable}",
                        add.volume
                    ),
                )
            }
            HomeFolderError::TakenBy(vaults) => (
                "no_people_folder",
                if self.access.runs_the_instance().is_ok() {
                    format!(
                        "There is no place for home folders: a Vault is in the way ({}). Disconnect it, or move its folder.",
                        vaults.join(", ")
                    )
                } else {
                    "This server has no place for home folders right now. Ask an admin.".to_string()
                },
            ),
            HomeFolderError::NobodyHere => (
                "no_people_folder",
                "Nobody has set this server up yet, so there is no home folder to put a Vault in."
                    .to_string(),
            ),
            HomeFolderError::NoFolderName(name) => (
                "vault_name_is_no_folder_name",
                format!(
                    "A folder can't be called \"{name}\". Choose a name for the Vault that doesn't start with a dot and has no slash in it."
                ),
            ),
            HomeFolderError::Taken(name) => (
                "vault_folder_taken",
                format!("There is a folder called \"{name}\" there already. Choose another name."),
            ),
            HomeFolderError::NotWritable(folder) => (
                "people_folder_not_writable",
                if self.access.runs_the_instance().is_ok() {
                    format!(
                        "Hatchdoor can't write in {}, so it can't make a folder there. Whoever runs this server has to give the people folder to Hatchdoor's user, which on a Docker install is `sudo chown -R 65532:65532 people` next to the setup file.",
                        folder.display()
                    )
                } else {
                    "This server can't make folders for Vaults right now. Ask an admin to look at it."
                        .to_string()
                },
            ),
            HomeFolderError::Failed(detail) => return internal_error(detail, None),
        };
        VaultOperationError::new(code, message, None, false)
    }

    /// The folder of this Vault when Hatchdoor cloned a repository into it.
    pub(super) fn own_clone(&self, vault_id: VaultId, source: &VaultSource) -> Option<PathBuf> {
        let cloned_into = self.state.people.cloned_into(vault_id)?;
        let on = LocalFolders::as_written(source)?;
        (on.checked == cloned_into).then_some(cloned_into)
    }

    /// Whether `next` makes the clone Hatchdoor keeps in `repository` one of
    /// another address, branch or subfolder, so that it has to start over.
    pub(super) fn clone_replaced(
        &self,
        repository: &Path,
        previous: &VaultSource,
        next: &VaultSource,
    ) -> Option<CloneReplaced> {
        let VaultSource::ExistingGit {
            repository_path,
            repository_url: Some(url),
            branch,
            vault_subdirectory,
            mode: VaultGitMode::PullOnly | VaultGitMode::TwoWay,
            ..
        } = next
        else {
            return None;
        };
        if same_source_identity(previous, next) {
            return None;
        }
        let previous_subdirectory = LocalFolders::as_written(previous)
            .and_then(|on| Some(on.read.strip_prefix(repository).ok()?.to_path_buf()))
            .filter(|subdirectory| !subdirectory.as_os_str().is_empty());
        let same_remote = match previous {
            VaultSource::ExistingGit {
                repository_url: Some(before),
                branch: branch_before,
                mode: VaultGitMode::PullOnly | VaultGitMode::TwoWay,
                ..
            } => before == url && branch_before == branch,
            _ => home_clone::is_of(repository, url, branch.as_deref()),
        };
        if repository_path != repository
            || (same_remote && previous_subdirectory == *vault_subdirectory)
        {
            return None;
        }
        Some(CloneReplaced {
            repository: repository.to_path_buf(),
            previous_subdirectory,
            next_subdirectory: vault_subdirectory.clone(),
        })
    }

    /// Set that clone aside and leave an empty place for the next one.
    pub(super) fn retire_home_clone(
        &self,
        vault_id: VaultId,
        replaced: &CloneReplaced,
        pending: &PendingEdit<'_>,
    ) -> Result<Option<RetiredCheckout>, VaultOperationError> {
        let (author_name, author_email) = self.commits_as(pending);
        crate::git::retire_home_clone(
            &self.managed_state_directory(),
            vault_id,
            &replaced.previous(),
            pending.previous.git_mode(),
            &author_name,
            &author_email,
            replaced.next_subdirectory.as_deref(),
        )
        .map_err(|error| {
            let folder = self.source_folder(vault_id, pending.previous);
            let why = without_the_folders(error.message(), pending.previous, &folder);
            VaultOperationError::new(
                "checkout_set_aside_failed",
                format!(
                    "Nothing changed: the notes this Vault has now could not be set aside, so they stay where they are. {why}"
                ),
                Some(vault_id),
                error.retryable(),
            )
        })
    }

    /// The edit was not saved after [`Self::retire_home_clone`].
    pub(super) fn restore_home_clone(
        &self,
        vault_id: VaultId,
        replaced: &CloneReplaced,
        retired: Option<&RetiredCheckout>,
    ) {
        let next = replaced.next_subdirectory.as_deref();
        let restored = match retired {
            Some(retired) => crate::git::restore_home_clone(
                &self.managed_state_directory(),
                vault_id,
                &replaced.previous(),
                next,
                retired,
            )
            .map_err(|error| error.message().to_string()),
            // It was still to be downloaded.
            None => home_clone::discard(&replaced.repository, next)
                .and_then(|()| {
                    let before = replaced.previous_subdirectory.as_deref();
                    home_clone::prepare(&replaced.repository, before)
                })
                .map_err(|error| error.to_string()),
        };
        if let Err(error) = restored {
            error!(
                %vault_id,
                archive = ?retired.map(|retired| retired.archive.display().to_string()),
                %error,
                "could not put a set-aside clone back after a failed save"
            );
        }
    }
}

impl CloneReplaced {
    fn previous(&self) -> HomeClone<'_> {
        HomeClone {
            repository: &self.repository,
            vault_subdirectory: self.previous_subdirectory.as_deref(),
        }
    }
}

pub(super) fn no_folder_named(vault_id: Option<VaultId>) -> VaultOperationError {
    VaultOperationError::new(
        "invalid_vault_definition",
        "Say which folder on the server the Vault is in.",
        vault_id,
        false,
    )
}
