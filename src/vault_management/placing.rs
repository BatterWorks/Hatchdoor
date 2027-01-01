//! Where a new Vault goes: a folder of its own in a home folder, unless an
//! admin connects one that is there already (ADR-60 decisions 5 to 7).

use super::*;
use crate::folder_move::Route;
use crate::git::{HomeClone, RetiredCheckout, home_clone};
use crate::home_folders::{self, HomeFolderError};
use crate::vault_registry::{
    MoveUnderWay, Purpose, normalize_structural_source, same_source_identity,
};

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
    pub(super) fn clone_starts_over(
        &self,
        repository: &Path,
        previous: &VaultSource,
        next: &VaultSource,
    ) -> bool {
        let VaultSource::ExistingGit {
            repository_path,
            repository_url: Some(url),
            branch,
            vault_subdirectory,
            mode: VaultGitMode::PullOnly | VaultGitMode::TwoWay,
            ..
        } = next
        else {
            return false;
        };
        if same_source_identity(previous, next) {
            return false;
        }
        let same_subdirectory =
            subdirectory_in(repository, previous) == vault_subdirectory.as_deref();
        let same_remote = match previous {
            VaultSource::ExistingGit {
                repository_url: Some(before),
                branch: branch_before,
                mode: VaultGitMode::PullOnly | VaultGitMode::TwoWay,
                ..
            } => before == url && branch_before == branch,
            _ => home_clone::is_of(repository, url, branch.as_deref()),
        };
        repository_path == repository && !(same_remote && same_subdirectory)
    }

    /// Set that clone aside and leave an empty place for the next one. Once
    /// `noted` holds something, [`end_set_aside`] has to follow, whatever this
    /// or the save came to.
    pub(super) fn retire_home_clone(
        &self,
        vault_id: VaultId,
        repository: &Path,
        pending: &PendingEdit<'_>,
        noted: &mut Option<MoveUnderWay>,
    ) -> Result<Option<RetiredCheckout>, VaultOperationError> {
        let (author_name, author_email) = self.commits_as(pending);
        crate::git::retire_home_clone(
            &self.managed_state_directory(),
            vault_id,
            &home_clone_at(repository, pending.previous, pending.next),
            pending.previous.git_mode(),
            &author_name,
            &author_email,
            |route, downloaded| self.note_set_aside(vault_id, pending, route, downloaded, noted),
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

    /// Write down that an edit is about to move the clone of a Vault.
    pub(super) fn note_set_aside(
        &self,
        vault_id: VaultId,
        pending: &PendingEdit<'_>,
        route: &Route,
        downloaded: bool,
        noted: &mut Option<MoveUnderWay>,
    ) -> std::io::Result<()> {
        // The caller may be somebody who is not told where the state folder is.
        let unusable = |error: VaultRegistryError| {
            error!(%vault_id, %error, "Could not note that the clone of a Vault moves");
            std::io::Error::other("Hatchdoor could not note the move. Its log says why.")
        };
        let moves = self
            .state
            .vault_registry
            .moves_under_way()
            .map_err(unusable)?;
        if let Some(earlier) = moves.get(&vault_id) {
            clear_earlier(vault_id, earlier, pending.previous)?;
        }
        let under_way = MoveUnderWay {
            source: pending.previous.clone(),
            // Only a Vault that is off becomes one of another repository.
            enabled: false,
            route: route.clone(),
            purpose: Purpose::SetAside {
                next: pending.next.clone(),
                downloaded,
                saved: false,
            },
        };
        *noted = Some(under_way.clone());
        pending.note_move(vault_id, under_way).map_err(unusable)
    }

    /// Before an edit gives a Vault another source. A clone that an earlier one
    /// set aside, and that still has to go back, is found by the source it had:
    /// that one has to stay on the list until then.
    pub(super) fn end_earlier_set_aside(
        &self,
        vault_id: VaultId,
        pending: &PendingEdit<'_>,
    ) -> Result<(), VaultOperationError> {
        // One that cannot be read is in the log since the start.
        let moves = self.state.vault_registry.moves_under_way();
        let Some(earlier) = moves.unwrap_or_default().remove(&vault_id) else {
            return Ok(());
        };
        if matches!(earlier.purpose, Purpose::Gift { .. }) {
            return Ok(());
        }
        clear_earlier(vault_id, &earlier, pending.previous).map_err(|error| {
            VaultOperationError::new(
                "checkout_set_aside_failed",
                format!("Nothing changed. {error}"),
                Some(vault_id),
                false,
            )
        })
    }

    /// End what [`Self::note_set_aside`] wrote down. What cannot be ended stays
    /// on file, and the next start tries again.
    pub(super) fn end_noted(&self, vault_id: VaultId, noted: &MoveUnderWay) {
        let registry = &self.state.vault_registry;
        let ended = end_set_aside(registry, vault_id, noted).and_then(|_| {
            registry
                .forget_move_along(vault_id, &noted.route)
                .map_err(|error| error.to_string())
        });
        if let Err(error) = ended {
            error!(
                %vault_id,
                from = %noted.route.from.display(),
                to = %noted.route.to.display(),
                %error,
                "Could not end the move of a set-aside clone. The next start tries again"
            );
        }
    }
}

/// Whether the change a clone was set aside for was saved, for a Vault that is
/// `listed` like this. Another edit can have followed it, so this asks whether
/// the old source is gone. No edit takes that away before the change has ended
/// ([`VaultCollectionManagement::end_earlier_set_aside`]).
fn is_change_saved(under_way: &MoveUnderWay, listed: &VaultSource) -> bool {
    matches!(under_way.purpose, Purpose::SetAside { saved: true, .. })
        || !same_source_identity(&under_way.source, listed)
}

/// [`is_change_saved`] as the list and the removed Vaults say now.
pub(super) fn is_change_on_file(
    registry: &VaultRegistryStore,
    vault_id: VaultId,
    under_way: &MoveUnderWay,
) -> Result<bool, String> {
    let VaultRegistryState::Ready(listed) = registry.load().map_err(|error| error.to_string())?
    else {
        return Err("the list of Vaults can't be read".to_string());
    };
    if let Some(listed) = listed.definition(vault_id) {
        return Ok(is_change_saved(under_way, listed.source()));
    }
    let removed = registry.removed().map_err(|error| error.to_string())?;
    Ok(removed
        .iter()
        .map(|removed| &removed.definition)
        .any(|removed| {
            removed.vault_id() == vault_id && is_change_saved(under_way, removed.source())
        }))
}

/// Delete what an earlier move of a Vault left behind, of which only one record
/// is kept. An error when that one still has to go back: nothing else moves
/// then, or the record of where the notes are would be lost.
pub(super) fn clear_earlier(
    vault_id: VaultId,
    earlier: &MoveUnderWay,
    listed: &VaultSource,
) -> std::io::Result<()> {
    let is_done = match earlier.purpose {
        Purpose::Gift { given, .. } => given,
        Purpose::SetAside { .. } => is_change_saved(earlier, listed),
    };
    if !is_done {
        return Err(std::io::Error::other(
            "An earlier move of its folder has not ended yet. Restart Hatchdoor, and look in its log if this stays so.",
        ));
    }
    // What cannot be deleted must not keep the Vault from ever moving again.
    if let Err(error) = earlier.route.clear_up() {
        error!(%vault_id, route = ?earlier.route, %error, "Could not clear up an earlier move of a Vault");
    }
    Ok(())
}

/// End the setting aside of a clone, wherever it stopped. When the list no longer
/// has the old source, the change stands and the old clone stays in its archive.
/// Otherwise the clone goes back to its place.
pub(super) fn end_set_aside(
    registry: &VaultRegistryStore,
    vault_id: VaultId,
    under_way: &MoveUnderWay,
) -> Result<(), String> {
    let MoveUnderWay {
        source,
        route,
        purpose:
            Purpose::SetAside {
                next,
                downloaded,
                saved,
            },
        ..
    } = under_way
    else {
        return Err("it is no clone that was set aside".to_string());
    };
    let words = |error: std::io::Error| error.to_string();
    if is_change_on_file(registry, vault_id, under_way)? {
        let cleared = route.clear_up().map_err(words);
        // A later edit can give the Vault its old source again.
        if cleared.is_err() && !saved {
            let under_way = MoveUnderWay {
                purpose: Purpose::SetAside {
                    next: next.clone(),
                    downloaded: *downloaded,
                    saved: true,
                },
                ..under_way.clone()
            };
            registry
                .note_move(vault_id, under_way)
                .map_err(|error| error.to_string())?;
        }
        return cleared;
    }
    let home = match source {
        VaultSource::ManagedGit { .. } => None,
        _ => Some(home_clone_at(&route.from, source, next)),
    };
    // A place for the next clone is made only once the old one has left it.
    // That is written down before the place goes, for a stop after it.
    let mut known = None;
    if home.is_some() && *downloaded && home_clone::is_to_download(&route.from) {
        known = route.of_what_left().map_err(words)?;
    }
    if let Some(route) = &known {
        let under_way = MoveUnderWay {
            route: route.clone(),
            ..under_way.clone()
        };
        registry
            .note_move(vault_id, under_way)
            .map_err(|error| error.to_string())?;
    }
    crate::git::put_clone_back(
        state_directory_of(registry),
        vault_id,
        known.as_ref().unwrap_or(route),
        *downloaded,
        home.as_ref(),
    )
    .map_err(|error| error.message().to_string())
}

/// The clone in `repository`, for a Vault that goes from `previous` to `next`.
fn home_clone_at<'a>(
    repository: &'a Path,
    previous: &'a VaultSource,
    next: &'a VaultSource,
) -> HomeClone<'a> {
    HomeClone {
        repository,
        vault_subdirectory: subdirectory_in(repository, previous),
        next_subdirectory: subdirectory_in(repository, next),
    }
}

/// The folder inside `repository` that `source` has its notes in.
fn subdirectory_in<'a>(repository: &Path, source: &'a VaultSource) -> Option<&'a Path> {
    match source {
        VaultSource::Local { path } => path
            .strip_prefix(repository)
            .ok()
            .filter(|subdirectory| !subdirectory.as_os_str().is_empty()),
        VaultSource::ExistingGit {
            vault_subdirectory, ..
        }
        | VaultSource::ManagedGit {
            vault_subdirectory, ..
        } => vault_subdirectory.as_deref(),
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
