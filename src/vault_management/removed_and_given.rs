//! What an admin does about a Vault as a whole: bring back one that was
//! removed, delete its files, and give one to somebody else (ADR-60 decisions
//! 8 and 9).
//!
//! A folder moves or goes only when it is the Vault and nothing more:
//! [`WholeFolder`] is where that is settled for both.

use super::placing::{clear_earlier, end_set_aside, is_change_on_file};
use super::*;
use crate::folder_move::{self, MovedFolder, Route, delete_folder, move_folder};
use crate::git::{ManagedCheckoutLease, home_clone};
use crate::home_folders;
use crate::people::PeopleAccess;
use crate::vault_registry::{
    FirstContent, HeldVault, MadeFolder, MoveUnderWay, Purpose, RemovedVault,
    canonical_or_normalized,
};
use crate::vault_runtime_state::VaultRuntimeStateStore;

/// The removed Vaults, for the admins.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct RemovedVaults {
    pub registry_revision: u64,
    pub vaults: Vec<RemovedVaultSummary>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct RemovedVaultSummary {
    pub vault_id: VaultId,
    pub name: String,
    pub removed_at: String,
    /// Whose it is when it comes back. `None` when they are gone.
    pub owner: Option<RemovedVaultOwner>,
    pub folder: PathBuf,
    pub folder_present: bool,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct RemovedVaultOwner {
    pub person_id: String,
    pub sign_in_name: String,
}

/// The folder a Vault is in, when it can move or go without taking anything
/// else along.
struct WholeFolder {
    path: PathBuf,
    /// Hatchdoor made it by cloning a repository.
    cloned: bool,
}

/// A Vault on its way to somebody else.
struct Gift {
    vault_id: VaultId,
    before: VaultDefinition,
    folder: WholeFolder,
    place: PathBuf,
    /// The ID of the new owner.
    to: String,
}

/// What stands in the home folder of the new owner.
enum Moved {
    Folder(MovedFolder),
    /// The place of a clone that is still to be downloaded.
    Made(MadeFolder),
}

impl Moved {
    fn let_go(&mut self) -> std::io::Result<()> {
        match self {
            Self::Folder(moved) => moved.let_go(),
            Self::Made(_) => Ok(()),
        }
    }

    fn original(&self) -> Option<PathBuf> {
        match self {
            Self::Folder(moved) => moved.original().map(Path::to_path_buf),
            Self::Made(_) => None,
        }
    }

    fn undo(self) -> std::io::Result<()> {
        match self {
            Self::Folder(moved) => moved.undo(),
            Self::Made(made) => {
                made.take_back();
                Ok(())
            }
        }
    }

    fn finish(self) -> std::io::Result<()> {
        match self {
            Self::Folder(moved) => moved.finish(),
            Self::Made(_) => Ok(()),
        }
    }
}

fn folder_not_moved(vault_id: VaultId, error: &std::io::Error) -> VaultOperationError {
    error!(%vault_id, %error, "Could not move the folder of a Vault");
    refused(
        "vault_folder_not_moved",
        format!("The folder could not be moved, so nothing changed. {error}"),
        vault_id,
    )
}

/// End what a server left half done that stopped while the folder of a Vault
/// moved. In the middle of a gift the Vault goes back to where it was, or, when
/// it has its new owner already, only the old folder still has to go. In the
/// middle of a changed Git address [`end_set_aside`] says what happens. Before
/// the first Vault runs.
pub(crate) fn settle_stopped_moves(registry: &VaultRegistryStore, people: &PeopleAccess) {
    let moves = match registry.moves_under_way() {
        Ok(moves) => moves,
        Err(error) => {
            error!(%error, "Could not read which Vaults were on the move");
            return;
        }
    };
    for (vault_id, under_way) in moves {
        let route = &under_way.route;
        let settled = match &under_way.purpose {
            Purpose::SetAside { saved, .. } => {
                // It belongs to the address the Vault had before (#802), until
                // the first start that gets here.
                if !saved && is_change_on_file(registry, vault_id, &under_way) == Ok(true) {
                    forget_last_sync(registry, vault_id);
                }
                end_set_aside(registry, vault_id, &under_way)
            }
            Purpose::Gift { given: true, .. } => {
                route.clear_up().map_err(|error| error.to_string())
            }
            Purpose::Gift { new_owner, .. } => {
                let owner = people.owner_of(vault_id);
                if owner.is_some_and(|owner| owner.id == *new_owner) {
                    end_a_made_gift(registry, vault_id, &under_way, new_owner)
                } else if people.is_damaged() {
                    Err("the people files don't say who owns it".to_string())
                } else {
                    back_from_a_stopped_move(registry, people, vault_id, &under_way)
                }
            }
        };
        let settled = settled.and_then(|()| {
            let forgotten = registry.forget_move(vault_id);
            forgotten.map_err(|error| error.to_string())
        });
        match settled {
            Ok(()) => {
                warn!(%vault_id, "Settled a Vault that was on the move when the server stopped")
            }
            Err(error) => error!(
                %vault_id,
                from = %route.from.display(),
                to = %route.to.display(),
                %error,
                "A Vault was on the move when the server stopped, and could not be settled. The next start tries again"
            ),
        }
    }
}

/// The Vault has its new owner. That is written down first: when the old folder
/// cannot go yet, everybody who reads it later has to know, whoever owns the
/// Vault by then.
fn end_a_made_gift(
    registry: &VaultRegistryStore,
    vault_id: VaultId,
    under_way: &MoveUnderWay,
    new_owner: &str,
) -> Result<(), String> {
    let given = MoveUnderWay {
        purpose: Purpose::Gift {
            new_owner: new_owner.to_string(),
            given: true,
        },
        ..under_way.clone()
    };
    registry
        .note_move(vault_id, given)
        .map_err(|error| error.to_string())?;
    under_way
        .route
        .clear_up()
        .map_err(|error| error.to_string())
}

fn forget_last_sync(registry: &VaultRegistryStore, vault_id: VaultId) {
    let remembered = VaultRuntimeStateStore::beside_registry(registry.path());
    if let Err(error) = remembered.forget(vault_id) {
        warn!(%vault_id, %error, "Could not forget the last sync of a Vault");
    }
}

/// The Vault stays in the folder it was given along `route`. A clone that
/// Hatchdoor made is still one there.
fn keep_as_own_clone(
    registry: &VaultRegistryStore,
    people: &PeopleAccess,
    vault_id: VaultId,
    under_way: &MoveUnderWay,
) -> Result<(), String> {
    let MoveUnderWay { source, route, .. } = under_way;
    let was_managed = matches!(source, VaultSource::ManagedGit { .. });
    let was_its_own = people
        .cloned_into(vault_id)
        .is_some_and(|clone| clone == canonical_or_normalized(&route.from));
    if !was_managed && !was_its_own {
        return Ok(());
    }
    people
        .note_clone_moved(vault_id, canonical_or_normalized(&route.to))
        .map_err(|refused| refused.told().message)?;
    if was_managed {
        crate::git::managed_checkout::forget_receipt(state_directory_of(registry), vault_id);
    }
    Ok(())
}

fn back_from_a_stopped_move(
    registry: &VaultRegistryStore,
    people: &PeopleAccess,
    vault_id: VaultId,
    under_way: &MoveUnderWay,
) -> Result<(), String> {
    let MoveUnderWay { source, route, .. } = under_way;
    let VaultRegistryState::Ready(listed) = registry.load().map_err(|error| error.to_string())?
    else {
        return Err("the list of Vaults can't be read".to_string());
    };
    let listed = listed.definition(vault_id);
    // The Vault can have run since, and somebody can have edited it: another
    // release did, or a disk was away at an earlier start.
    let is_edited = listed.as_ref().is_some_and(|listed| {
        listed.source() != source && *listed.source() != in_folder(source, &route.to)
    });
    let words = |error: std::io::Error| error.to_string();
    let is_there = listed.as_ref().is_none_or(|listed| {
        canonical_or_normalized(&registry.vault_path(listed))
            .starts_with(canonical_or_normalized(&route.to))
    });
    if route.is_of_a_folder() {
        if is_there && (is_edited || route.is_copy_changed().map_err(words)?) {
            warn!(
                %vault_id,
                folder = %route.to.display(),
                original = ?route.found().ok().filter(|original| *original != route.to),
                "A Vault keeps the folder it was moving to, because its notes changed there"
            );
            return keep_as_own_clone(registry, people, vault_id, under_way);
        }
        if let Some(copy) = route.go_back().map_err(words)? {
            warn!(
                %vault_id,
                folder = %copy.display(),
                "A copy of a Vault was not deleted, because it is not the same as the Vault"
            );
        }
    } else {
        let clone = match source {
            VaultSource::ManagedGit {
                vault_subdirectory, ..
            } => vault_subdirectory.clone(),
            _ => None,
        };
        let kept = is_edited && is_there;
        for path in [&route.copying, &route.to] {
            if !(kept && path == &route.to) && home_clone::is_to_download(path) {
                MadeFolder {
                    path: path.clone(),
                    holds: FirstContent::Clone {
                        vault_subdirectory: clone.clone(),
                    },
                }
                .take_back();
            }
        }
        if kept {
            keep_as_own_clone(registry, people, vault_id, under_way)?;
        }
    }
    let Some(held) = registry.hold(vault_id) else {
        return Err("somebody holds it".to_string());
    };
    // Another release can have taken it off the list.
    if let Some(listed) = listed.filter(|_| !is_edited) {
        let enabled = under_way.enabled || listed.enabled();
        registry
            .settle(&held, source.clone(), enabled)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn refused(code: &'static str, message: String, vault_id: VaultId) -> VaultOperationError {
    VaultOperationError::new(code, message, Some(vault_id), false)
}

impl VaultCollectionManagement {
    pub fn removed_vaults(&self) -> Result<RemovedVaults, VaultOperationError> {
        self.ensure_admin()?;
        let people = &self.state.people;
        let registry = &self.state.vault_registry;
        let removed = registry
            .removed()
            .map_err(|error| registry_error(error, None))?;
        let vaults = removed.into_iter().map(|vault| {
            let folder = self.folder_of(&vault.definition);
            RemovedVaultSummary {
                vault_id: vault.definition.vault_id(),
                name: vault.definition.name().to_string(),
                removed_at: vault.removed_at,
                owner: people.owner_of(vault.definition.vault_id()).map(|owner| {
                    RemovedVaultOwner {
                        person_id: owner.id,
                        sign_in_name: owner.sign_in_name,
                    }
                }),
                folder_present: folder.is_dir(),
                folder,
            }
        });
        Ok(RemovedVaults {
            vaults: vaults.collect(),
            registry_revision: self.listed()?.revision(),
        })
    }

    /// Put a removed Vault back as it was. Its owner has it again, and what it
    /// was shared as stays ended.
    pub async fn bring_back(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        let core = self.clone();
        to_the_end(async move {
            core.bring_back_now(vault_id, expected_registry_revision)
                .await
        })
        .await
    }

    async fn bring_back_now(
        &self,
        vault_id: VaultId,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, VaultOperationError> {
        self.ensure_admin()?;
        let removed = self.removed_one(vault_id)?;
        self.ensure_no_home(removed.definition.source(), None)?;
        let snapshot = self
            .state
            .vault_registry
            .bring_back(expected_registry_revision, vault_id)
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        let people = &self.state.people;
        let vault = named(&removed.definition);
        if let Err(refused) = people.vault_came_back(&self.access, vault).await {
            // Whoever it was shared with before could open it by what is left
            // on file, so it goes again.
            let gone = self.back_among_the_removed(vault_id, &removed.removed_at);
            if let Err(error) = gone.await {
                error!(%vault_id, ?error, "Could not take back that a Vault came back");
            }
            return Err(internal_error(format!("{refused:?}"), Some(vault_id)));
        }
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, Some(vault_id)))?;
        Ok(self.mutation_response(&snapshot, Some(vault_id)))
    }

    /// Whatever else changed in the list meanwhile.
    async fn back_among_the_removed(
        &self,
        vault_id: VaultId,
        removed_at: &str,
    ) -> Result<(), VaultOperationError> {
        let _leaving = self.state.vaults.begin_leaving(vault_id);
        loop {
            let revision = self.listed()?.revision();
            let registry = &self.state.vault_registry;
            match registry.remove(revision, vault_id, removed_at.to_string()) {
                Err(VaultRegistryError::RevisionConflict { .. }) => continue,
                done => {
                    let snapshot = done.map_err(|error| registry_error(error, Some(vault_id)))?;
                    // Another change can have started it meanwhile.
                    return self
                        .reconcile_after_commit(&snapshot)
                        .await
                        .map_err(|error| internal_error(error, Some(vault_id)));
                }
            }
        }
    }

    /// Give a Vault to somebody else, which moves its folder into their home
    /// folder. The owner changes once the folder is there.
    pub async fn give_away(
        &self,
        vault_id: VaultId,
        to: String,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, SharingRefused> {
        self.ensure_admin()?;
        self.shared_vault(vault_id)?;
        // Whoever asked can go away meanwhile, and the Vault has to end up in
        // one of the two places.
        let core = self.clone();
        to_the_end(async move { core.give(vault_id, to, expected_registry_revision).await }).await
    }

    async fn give(
        &self,
        vault_id: VaultId,
        to: String,
        expected_registry_revision: u64,
    ) -> Result<VaultMutationResponse, SharingRefused> {
        let people = &self.state.people;
        let held = self.hold(vault_id)?;
        let home_name = people
            .ready_to_own(vault_id, &to)
            .map_err(|refused| sharing_refused(vault_id, refused))?;
        let home = match (people.home_folders(), home_name) {
            (Some(homes), Some(name)) => homes.home(&name),
            _ => Err(home_folders::HomeFolderError::NobodyHere),
        }
        .map_err(|error| self.home_error(error))?;
        let listed = self.listed()?;
        if listed.revision() != expected_registry_revision {
            let error = VaultRegistryError::RevisionConflict {
                expected: expected_registry_revision,
                actual: listed.revision(),
            };
            return Err(registry_error(error, Some(vault_id)).into());
        }
        let before = listed
            .definition(vault_id)
            .ok_or_else(|| vault_not_found(vault_id))?;
        let folder = self.whole_folder(&before, &listed)?;
        let managed = matches!(before.source(), VaultSource::ManagedGit { .. });
        let stays = folder.path.parent() == Some(canonical_or_normalized(&home).as_path());
        let name = match folder.path.file_name().and_then(|name| name.to_str()) {
            Some(name) if !managed => name.to_string(),
            _ => before.name().trim().to_string(),
        };
        let place = if stays {
            folder.path.clone()
        } else {
            home_folders::free_place(&home, &name).map_err(|error| self.home_error(error))?
        };
        held.with_folder(&folder.path);
        held.with_folder(&place);

        let gift = Gift {
            vault_id,
            before,
            folder,
            place,
            to,
        };
        let (snapshot, left_behind) = if stays {
            self.change_owner(&gift).await?;
            (listed, None)
        } else {
            self.move_to_the_new_owner(&held, &gift).await?
        };
        drop(held);
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, Some(vault_id)))?;
        self.state.vaults.notify_access_changed(vec![vault_id]);
        info!(%vault_id, folder = %gift.place.display(), "A Vault has a new owner");
        let mut response = self.mutation_response(&snapshot, Some(vault_id));
        response.left_behind = left_behind;
        Ok(response)
    }

    async fn change_owner(&self, gift: &Gift) -> Result<(), SharingRefused> {
        let cloned_into = (gift.folder.cloned).then(|| canonical_or_normalized(&gift.place));
        let people = &self.state.people;
        people
            .give_vault(
                &self.access,
                named(&gift.before),
                gift.to.clone(),
                cloned_into,
            )
            .await
            .map_err(|refused| sharing_refused(gift.vault_id, refused))?;
        // Whoever added it and could not be saved as its owner is not that now.
        self.forget_add(gift.vault_id, None);
        Ok(())
    }

    /// Move the folder, and with it the owner. Whatever goes wrong before the
    /// owner changed, the Vault and its folder go back to where they were, at
    /// the next start of the server if need be. Answers with the old folder
    /// when some of a copied original is still there.
    async fn move_to_the_new_owner(
        &self,
        held: &HeldVault,
        gift: &Gift,
    ) -> Result<(VaultRegistrySnapshot, Option<PathBuf>), SharingRefused> {
        let vault_id = gift.vault_id;
        let registry = &self.state.vault_registry;
        let source = gift.before.source();
        self.clear_an_earlier_move(gift)
            .await
            .map_err(|error| folder_not_moved(vault_id, &error))?;
        let route = Route::new(&gift.folder.path, &gift.place)
            .map_err(|error| folder_not_moved(vault_id, &error))?;
        let mut under_way = MoveUnderWay {
            source: source.clone(),
            enabled: gift.before.enabled(),
            route,
            purpose: Purpose::Gift {
                new_owner: gift.to.clone(),
                given: false,
            },
        };
        registry
            .note_move(vault_id, under_way.clone())
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        let mut moved = None;
        let snapshot = match self
            .try_to_move(held, gift, &mut under_way, &mut moved)
            .await
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let back = match moved {
                    Some(moved) => off_the_async_threads(move || moved.undo()).await,
                    None => Ok(()),
                };
                if let Err(error) = &back {
                    error!(%vault_id, %error, "Could not move the folder of a Vault back");
                }
                self.settle(held, source.clone(), gift.before.enabled())
                    .await?;
                if back.is_ok() {
                    self.forget_move(vault_id);
                }
                return Err(error);
            }
        };
        if matches!(source, VaultSource::ManagedGit { .. }) {
            crate::git::managed_checkout::forget_receipt(&self.managed_state_directory(), vault_id);
        }
        let original = moved.as_ref().and_then(Moved::original);
        // Written down before the original goes: from here on a start of the
        // server never brings it back, whoever owns the Vault by then.
        under_way.purpose = Purpose::Gift {
            new_owner: gift.to.clone(),
            given: true,
        };
        let finished = match (registry.note_move(vault_id, under_way), moved) {
            (Err(error), _) => {
                // What is on file would take the Vault back.
                self.forget_move(vault_id);
                Err(std::io::Error::other(error))
            }
            (Ok(()), Some(moved)) => off_the_async_threads(move || moved.finish()).await,
            (Ok(()), None) => Ok(()),
        };
        let left_behind = match finished {
            Ok(()) => {
                self.forget_move(vault_id);
                None
            }
            // The Vault is whole in its new place. The next start tries again.
            Err(error) => {
                error!(
                    %vault_id,
                    folder = ?original,
                    %error,
                    "Could not remove the folder a Vault was copied from"
                );
                original
            }
        };
        Ok((snapshot, left_behind))
    }

    async fn try_to_move(
        &self,
        held: &HeldVault,
        gift: &Gift,
        under_way: &mut MoveUnderWay,
        moved: &mut Option<Moved>,
    ) -> Result<VaultRegistrySnapshot, SharingRefused> {
        let vault_id = gift.vault_id;
        let source = gift.before.source();
        // Off the list of running Vaults first, which waits for whatever is
        // being written or synced in it.
        self.settle(held, source.clone(), false).await?;
        self.wait_until_still(vault_id).await;
        if !under_way.route.is_of_a_folder() {
            // Its first download can have ended while this waited.
            under_way.route = Route::new(&gift.folder.path, &gift.place)
                .map_err(|error| folder_not_moved(vault_id, &error))?;
            self.state
                .vault_registry
                .note_move(vault_id, under_way.clone())
                .map_err(|error| registry_error(error, Some(vault_id)))?;
        }
        *moved = Some(self.move_whole(gift, under_way.route.clone()).await?);
        // Last of all before the list says where it is: from here on nothing
        // else is to change in the old folder.
        let mut going = moved.take();
        let (going, let_go) = off_the_async_threads(move || {
            let let_go = going.as_mut().map_or(Ok(()), Moved::let_go);
            Ok((going, let_go))
        })
        .await
        .map_err(|error| folder_not_moved(vault_id, &error))?;
        *moved = going;
        let_go.map_err(|error| folder_not_moved(vault_id, &error))?;
        let source = in_folder(source, &gift.place);
        let snapshot = self
            .state
            .vault_registry
            .settle(held, source, gift.before.enabled())
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        self.change_owner(gift).await?;
        Ok(snapshot)
    }

    /// Delete what an earlier gift of this Vault left behind, of which only this
    /// one record is kept. An error when a clone that was set aside still has to
    /// go back.
    async fn clear_an_earlier_move(&self, gift: &Gift) -> std::io::Result<()> {
        let vault_id = gift.vault_id;
        let moves = self.state.vault_registry.moves_under_way();
        let Some(earlier) = moves.ok().and_then(|mut moves| moves.remove(&vault_id)) else {
            return Ok(());
        };
        let Purpose::Gift { given, .. } = earlier.purpose else {
            let listed = gift.before.source().clone();
            let clear = move || clear_earlier(vault_id, &earlier, &listed);
            return off_the_async_threads(clear).await;
        };
        let route = earlier.route.clone();
        if !given
            && gift
                .folder
                .path
                .starts_with(canonical_or_normalized(&route.to))
        {
            // Somebody chose to go on with the copy.
            return Ok(());
        }
        let cleared = off_the_async_threads(move || {
            if given {
                earlier.route.clear_up()
            } else {
                earlier.route.go_back().map(drop)
            }
        });
        if let Err(error) = cleared.await {
            error!(%vault_id, ?route, %error, "Could not clear up an earlier move of a Vault");
        }
        Ok(())
    }

    fn forget_move(&self, vault_id: VaultId) {
        if let Err(error) = self.state.vault_registry.forget_move(vault_id) {
            error!(%vault_id, %error, "Could not note that a Vault is no longer on the move");
        }
    }

    /// Save where a held Vault is and whether it runs, and wait until the
    /// running Vaults follow.
    async fn settle(
        &self,
        held: &HeldVault,
        source: VaultSource,
        enabled: bool,
    ) -> Result<(), VaultOperationError> {
        let snapshot = self
            .state
            .vault_registry
            .settle(held, source, enabled)
            .map_err(|error| registry_error(error, None))?;
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, None))
    }

    async fn move_whole(&self, gift: &Gift, route: Route) -> Result<Moved, VaultOperationError> {
        let vault_id = gift.vault_id;
        // A managed clone that was not downloaded yet has no folder. Its new
        // place waits for the download instead.
        let (state_directory, subdirectory) = match gift.before.source() {
            VaultSource::ManagedGit {
                vault_subdirectory, ..
            } => (
                Some(self.managed_state_directory()),
                vault_subdirectory.clone(),
            ),
            _ => (None, None),
        };
        let keep_empty = self.is_the_mount(&gift.folder.path);
        off_the_async_threads(move || {
            let lease = state_directory
                .map(|state| ManagedCheckoutLease::acquire(state, vault_id))
                .transpose()
                .map_err(std::io::Error::other)?;
            if lease.is_some() && !route.is_of_a_folder() {
                std::fs::create_dir(&route.copying)?;
                let ready = home_clone::prepare(&route.copying, subdirectory.as_deref());
                let mut made = MadeFolder {
                    path: route.copying,
                    holds: FirstContent::Clone {
                        vault_subdirectory: subdirectory,
                    },
                };
                let ready =
                    ready.and_then(|()| folder_move::rename_to_free_place(&made.path, &route.to));
                if let Err(error) = ready {
                    made.take_back();
                    return Err(error);
                }
                made.path = route.to;
                return Ok(Moved::Made(made));
            }
            move_folder(route, keep_empty).map(Moved::Folder)
        })
        .await
        .map_err(|error| folder_not_moved(vault_id, &error))
    }

    /// Wait for what a Vault that is turned off or removed was still doing. The
    /// change that turned it off waits too, but it can be somebody else's, and
    /// still be waiting.
    pub(super) async fn wait_until_still(&self, vault_id: VaultId) {
        self.state.vaults.wait_for_retired(vault_id).await;
        self.state
            .vault_work
            .wait_for_vault_safe_boundary(vault_id)
            .await;
    }

    /// Delete the files of a removed Vault, for good. Only an admin does, who
    /// proves that it is them, so no agent ever can.
    pub async fn delete_files(
        &self,
        vault_id: VaultId,
        proof: Option<String>,
    ) -> Result<(), SharingRefused> {
        let people = &self.state.people;
        people
            .prove_admin(&self.access, proof)
            .await
            .map_err(SharingRefused::Person)?;
        let core = self.clone();
        to_the_end(async move { core.delete(vault_id).await }).await
    }

    async fn delete(&self, vault_id: VaultId) -> Result<(), SharingRefused> {
        let registry = &self.state.vault_registry;
        let held = self.hold(vault_id)?;
        let definition = self.removed_one(vault_id)?.definition;
        held.with_folder(&self.folder_of(&definition));
        let folder = self.whole_folder(&definition, &self.listed()?)?;
        self.wait_until_still(vault_id).await;
        let not_deleted = |error: std::io::Error| {
            error!(%vault_id, %error, "Could not delete the files of a removed Vault");
            refused(
                "vault_files_not_deleted",
                format!("Not every file could be deleted. {error}"),
                vault_id,
            )
        };
        // What an earlier move left behind of it goes too, while there is a
        // record of where that is.
        let moves = registry.moves_under_way().unwrap_or_default();
        if let Some(earlier) = moves.get(&vault_id).cloned() {
            let registry = registry.clone();
            let cleared = off_the_async_threads(move || match earlier.purpose {
                Purpose::Gift { given: false, .. } => Ok(false),
                Purpose::Gift { given: true, .. } => earlier.route.clear_up().map(|()| true),
                Purpose::SetAside { .. } => end_set_aside(&registry, vault_id, &earlier)
                    .map(|()| true)
                    .map_err(std::io::Error::other),
            });
            if cleared.await.map_err(not_deleted)? {
                self.forget_move(vault_id);
            }
        }
        let managed = matches!(definition.source(), VaultSource::ManagedGit { .. });
        if folder.path.exists() || !managed {
            let keep_empty = self.is_the_mount(&folder.path);
            let path = folder.path.clone();
            let state_directory = managed.then(|| self.managed_state_directory());
            off_the_async_threads(move || {
                let _lease = state_directory
                    .map(|state| ManagedCheckoutLease::acquire(state, vault_id))
                    .transpose()
                    .map_err(std::io::Error::other)?;
                delete_folder(&path, keep_empty)
            })
            .await
            .map_err(not_deleted)?;
        }
        if managed {
            crate::git::managed_checkout::forget_receipt(&self.managed_state_directory(), vault_id);
        }
        // One removed twice, connected again in between, has the same folder.
        let removed = registry
            .removed()
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        let gone: Vec<NamedVault> = removed
            .iter()
            .filter(|vault| {
                vault.definition.vault_id() == vault_id
                    || self.folder_of(&vault.definition) == folder.path
            })
            .map(|vault| named(&vault.definition))
            .collect();
        let ids: Vec<VaultId> = gone.iter().map(|vault| vault.id).collect();
        registry
            .forget_removed(&ids)
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        let people = &self.state.people;
        people
            .vault_files_deleted(&self.access, gone)
            .await
            .map_err(|refused| sharing_refused(vault_id, refused))
    }

    /// Take a removed Vault whose folder is gone off the list of removed ones,
    /// and with it the settings and the sign-in for Git that were kept to bring
    /// it back. That is for good, so no agent does it.
    pub async fn forget_removed(&self, vault_id: VaultId) -> Result<(), SharingRefused> {
        self.state
            .people
            .admin_in_person(&self.access)
            .map_err(|refused| sharing_refused(vault_id, refused))?;
        let _held = self.hold(vault_id)?;
        let definition = self.removed_one(vault_id)?.definition;
        let folder = self.folder_of(&definition);
        let is_there = folder.try_exists().map_err(|error| {
            error!(%vault_id, folder = %folder.display(), %error, "Could not look for the folder of a removed Vault");
            refused(
                "vault_folder_unavailable",
                "Hatchdoor can't look for the folder of this Vault right now, so it stays on this list.".to_string(),
                vault_id,
            )
        })?;
        if is_there {
            return Err(refused(
                "vault_folder_is_there",
                "The folder of this Vault is on the server, so it stays on this list. Bring it back, or delete its files.".to_string(),
                vault_id,
            )
            .into());
        }
        self.state
            .vault_registry
            .forget_removed(&[vault_id])
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        let people = &self.state.people;
        people
            .vault_forgotten(&self.access, named(&definition))
            .await
            .map_err(|refused| sharing_refused(vault_id, refused))
    }

    fn removed_one(&self, vault_id: VaultId) -> Result<RemovedVault, VaultOperationError> {
        let removed = self.state.vault_registry.removed();
        removed
            .map_err(|error| registry_error(error, Some(vault_id)))?
            .into_iter()
            .find(|vault| vault.definition.vault_id() == vault_id)
            .ok_or_else(|| vault_not_found(vault_id))
    }

    fn hold(&self, vault_id: VaultId) -> Result<HeldVault, VaultOperationError> {
        self.state
            .vault_registry
            .hold(vault_id)
            .ok_or_else(|| definition_error(VaultDefinitionError::FolderOnTheMove, Some(vault_id)))
    }

    pub(super) fn listed(&self) -> Result<VaultRegistrySnapshot, VaultOperationError> {
        match self.state.vault_registry.load() {
            Ok(VaultRegistryState::Ready(snapshot)) => Ok(snapshot),
            Ok(VaultRegistryState::Recovery(recovery)) => Err(recovery_error(&recovery)),
            Err(error) => Err(internal_error(error.to_string(), None)),
        }
    }

    /// The Vault mount, which stays when a Vault on it goes.
    fn is_the_mount(&self, folder: &Path) -> bool {
        canonical_or_normalized(&self.state.vault_mount_root) == folder
    }

    /// The folder a Vault takes up: its repository, where it is in one.
    fn folder_of(&self, definition: &VaultDefinition) -> PathBuf {
        let folder = match LocalFolders::as_written(definition.source()) {
            Some(folders) => folders.checked,
            None => self
                .managed_state_directory()
                .join("vaults")
                .join(definition.vault_id().to_string())
                .join("repository"),
        };
        canonical_or_normalized(&folder)
    }

    fn whole_folder(
        &self,
        definition: &VaultDefinition,
        listed: &VaultRegistrySnapshot,
    ) -> Result<WholeFolder, VaultOperationError> {
        let vault_id = definition.vault_id();
        let path = self.folder_of(definition);
        if matches!(definition.source(), VaultSource::ManagedGit { .. }) {
            return Ok(WholeFolder { path, cloned: true });
        }
        if !path.is_dir() {
            return Err(refused(
                "vault_folder_unavailable",
                format!(
                    "The folder {} isn't there right now, so nothing changed. If it is on another disk, connect that first.",
                    path.display()
                ),
                vault_id,
            ));
        }
        self.state
            .vault_registry
            .ensure_outside_instance_state(definition.source())
            .map_err(|error| registry_error(error, Some(vault_id)))?;
        self.ensure_no_home(definition.source(), None)?;

        // One that is removed counts only for what is in this folder: whoever
        // deletes the outer one first is told of the inner one.
        let in_the_way = |other: &VaultDefinition, is_listed: bool| {
            let other = self.folder_of(other);
            let is_inside = other != path && other.starts_with(&path);
            is_inside || (is_listed && path.starts_with(&other))
        };
        let removed = self.state.vault_registry.removed();
        let removed = removed.map_err(|error| registry_error(error, Some(vault_id)))?;
        let another = listed
            .definitions()
            .filter(|other| other.vault_id() != vault_id)
            .map(|other| (other, true))
            .chain(removed.into_iter().map(|other| (other.definition, false)))
            .find(|(other, is_listed)| in_the_way(other, *is_listed));
        if let Some((another, _)) = another {
            return Err(refused(
                "vault_folder_holds_another",
                format!(
                    "The Vault \"{}\" is in this folder too, or around it, so nothing changed.",
                    another.name()
                ),
                vault_id,
            ));
        }

        let cloned = self.own_clone(vault_id, definition.source()).is_some();
        let in_a_part = matches!(
            definition.source(),
            VaultSource::ExistingGit {
                vault_subdirectory: Some(_),
                ..
            }
        );
        if !cloned && (in_a_part || is_part_of_a_repository(&path)) {
            return Err(refused(
                "vault_is_part_of_a_repository",
                "This Vault is one part of a larger Git repository, and its folder can't be taken out of that. Nothing changed.".to_string(),
                vault_id,
            ));
        }
        Ok(WholeFolder { path, cloned })
    }
}

fn named(definition: &VaultDefinition) -> NamedVault {
    NamedVault {
        id: definition.vault_id(),
        name: Some(definition.name().to_string()),
    }
}

/// The source of a Vault once its folder is at `place`. A clone from the state
/// folder is one with a path of its own from then on.
fn in_folder(source: &VaultSource, place: &Path) -> VaultSource {
    let place = place.to_path_buf();
    match source.clone() {
        VaultSource::Local { .. } => VaultSource::Local { path: place },
        VaultSource::ExistingGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
            ..
        } => VaultSource::ExistingGit {
            repository_path: place,
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        },
        VaultSource::ManagedGit {
            repository_url,
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        } => VaultSource::ExistingGit {
            repository_path: place,
            repository_url: Some(repository_url),
            branch,
            vault_subdirectory,
            mode,
            poll_interval_secs,
        },
    }
}

/// Whether a repository around `folder` has files of it, or `folder` is a
/// working copy whose repository is elsewhere: a submodule, or a worktree.
fn is_part_of_a_repository(folder: &Path) -> bool {
    if folder.join(".git").is_file() {
        return true;
    }
    let around = folder.ancestors().skip(1);
    let Some(root) = around.into_iter().find(|above| above.join(".git").exists()) else {
        return false;
    };
    // One that cannot be read may well have them.
    let index = git2::Repository::open(root).and_then(|repository| repository.index());
    let Ok(index) = index else {
        return true;
    };
    let Ok(part) = folder.strip_prefix(root) else {
        return true;
    };
    index.iter().any(|entry| {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(&entry.path)).starts_with(part)
    })
}

async fn off_the_async_threads<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(std::io::Error::other)?
}
