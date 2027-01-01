//! A Vault on its way to the list. What the list does not say of it is on file
//! before its folder is made, so that a server that stops in between ends it at
//! its next start.

use super::*;
use crate::home_folders::{self, HomeFolderError};
use crate::people::PeopleAccess;
use crate::vault_registry::{
    AddUnderWay, AddedBy, FirstContent, MadeFolder, canonical_or_normalized,
};

impl MadeFolder {
    pub(super) fn is_clone(&self) -> bool {
        matches!(self.holds, FirstContent::Clone { .. })
    }

    pub(super) fn make(&self) -> Result<(), HomeFolderError> {
        home_folders::make_folder(&self.path)?;
        let FirstContent::Clone { vault_subdirectory } = &self.holds else {
            return Ok(());
        };
        let prepared = crate::git::home_clone::prepare(&self.path, vault_subdirectory.as_deref());
        prepared.map_err(|error| {
            self.take_back();
            HomeFolderError::Failed(error.to_string())
        })
    }

    /// The Vault was not added after all. Whatever somebody put in the folder
    /// meanwhile stays, and the folder with it.
    pub(super) fn take_back(&self) {
        let emptied = match &self.holds {
            FirstContent::Clone { vault_subdirectory } => {
                crate::git::home_clone::discard(&self.path, vault_subdirectory.as_deref())
            }
            FirstContent::Nothing => Ok(()),
        };
        if let Err(error) = emptied.and_then(|()| std::fs::remove_dir(&self.path)) {
            error!(
                folder = %self.path.display(),
                %error,
                "could not remove the folder made for a Vault that was not added"
            );
        }
    }

    /// Nobody put anything in it, Hatchdoor included.
    fn is_untouched(&self) -> bool {
        match &self.holds {
            FirstContent::Clone { vault_subdirectory } => {
                let subdirectory = vault_subdirectory.as_deref();
                crate::git::home_clone::is_untouched(&self.path, subdirectory)
            }
            FirstContent::Nothing => {
                std::fs::read_dir(&self.path).is_ok_and(|mut inside| inside.next().is_none())
            }
        }
    }

    fn is_of(&self, vault: &VaultDefinition) -> bool {
        LocalFolders::as_written(vault.source()).is_some_and(|on| {
            canonical_or_normalized(&on.checked) == canonical_or_normalized(&self.path)
        })
    }

    /// The Vault is in it, as a whole or in a subfolder.
    fn holds_notes_of(&self, vault: &VaultDefinition) -> bool {
        LocalFolders::as_written(vault.source()).is_some_and(|on| {
            canonical_or_normalized(&on.checked).starts_with(canonical_or_normalized(&self.path))
        })
    }
}

impl VaultCollectionManagement {
    /// Write down what is to be said of a Vault once the list has it, and make
    /// its folder. After this [`Self::forget_add`] follows, or
    /// [`Self::forget_made`] for an edit, or the next start of the server ends it.
    pub(super) fn begin_add(
        &self,
        vault_id: VaultId,
        added_by: Option<AddedBy>,
        made: Option<&MadeFolder>,
    ) -> Result<(), VaultOperationError> {
        let is_new = added_by.is_some();
        self.state
            .vault_registry
            .note_add(vault_id, added_by, made.cloned())
            .map_err(|error| registry_error(error, None))?;
        let Some(made) = made else { return Ok(()) };
        made.make().map_err(|error| {
            if is_new {
                self.forget_add(vault_id, Some(made));
            } else {
                self.forget_made(vault_id, made);
            }
            self.home_error(error)
        })
    }

    /// Its owner is on file, or it is not on the list.
    pub(super) fn forget_add(&self, vault_id: VaultId, made: Option<&MadeFolder>) {
        let registry = &self.state.vault_registry;
        log_unforgotten(vault_id, registry.forget_add(vault_id, made));
    }

    /// The same after an edit.
    pub(super) fn forget_made(&self, vault_id: VaultId, made: &MadeFolder) {
        let registry = &self.state.vault_registry;
        log_unforgotten(vault_id, registry.forget_made(vault_id, made));
    }

    /// The Vault does not come on the list after all. A save can also fail once
    /// the list has it, and then the next start of the server ends the add.
    pub(super) fn give_up_add(&self, vault_id: VaultId, made: Option<&MadeFolder>) {
        let is_gone = |listed: VaultRegistrySnapshot| listed.definition(vault_id).is_none();
        if !self.listed().is_ok_and(is_gone) {
            return;
        }
        if let Some(made) = made {
            made.take_back();
        }
        self.forget_add(vault_id, made);
    }

    /// The Vault stays where it was before the edit, unless the save failed as
    /// above.
    pub(super) fn give_up_made(&self, vault_id: VaultId, made: &MadeFolder) {
        let is_elsewhere = |listed: VaultRegistrySnapshot| {
            let vault = listed.definition(vault_id);
            !vault.is_some_and(|vault| made.is_of(&vault))
        };
        if self.listed().is_ok_and(is_elsewhere) {
            made.take_back();
            self.forget_made(vault_id, made);
        }
    }

    /// Take a Vault off the list that was just added. Another change can have
    /// started it meanwhile.
    pub(super) async fn take_off(&self, vault_id: VaultId) -> Result<(), VaultOperationError> {
        let _leaving = self.state.vaults.begin_leaving(vault_id);
        let snapshot = self
            .state
            .vault_registry
            .take_off(vault_id)
            .map_err(|error| registry_error(error, None))?;
        self.reconcile_after_commit(&snapshot)
            .await
            .map_err(|error| internal_error(error, None))
    }
}

fn log_unforgotten(vault_id: VaultId, forgotten: Result<(), VaultRegistryError>) {
    if let Err(error) = forgotten {
        error!(%vault_id, %error, "Could not note that a Vault is no longer being added");
    }
}

/// End what a server left half done that stopped while a Vault was added, or
/// while an edit made one a clone. Before the first Vault runs.
pub(crate) fn settle_stopped_adds(registry: &VaultRegistryStore, people: &PeopleAccess) {
    let adds = match registry.adds_under_way() {
        Ok(adds) => adds,
        Err(error) => {
            // Kept, it would be in the way of every Vault that is added.
            match registry.set_adds_aside() {
                Ok(Some(kept)) => {
                    error!(%error, kept = %kept.display(), "Could not read which Vaults were being added. An admin finds one that has no owner in the Vault list")
                }
                Ok(None) | Err(_) => {
                    error!(%error, "Could not read which Vaults were being added. The next start tries again")
                }
            }
            return;
        }
    };
    for (vault_id, under_way) in adds {
        let settled = settle(registry, people, vault_id, &under_way).and_then(|()| {
            let forgotten = registry.forget_settled(vault_id);
            forgotten.map_err(|error| error.to_string())
        });
        match settled {
            Ok(()) => {
                warn!(%vault_id, "Settled a Vault that was being added when the server stopped")
            }
            Err(error) => error!(
                %vault_id,
                %error,
                "A Vault was being added when the server stopped, and could not be settled. The next start tries again"
            ),
        }
    }
}

fn settle(
    registry: &VaultRegistryStore,
    people: &PeopleAccess,
    vault_id: VaultId,
    under_way: &AddUnderWay,
) -> Result<(), String> {
    let AddUnderWay { added_by, made } = under_way;
    let known = known_vaults(registry)?;
    if let Some(vault) = known.iter().find(|vault| vault.vault_id() == vault_id) {
        // Whoever edited it since can have put it somewhere else.
        let mut clones = made.iter().filter(|made| made.is_clone());
        let clone = clones.find(|made| made.is_of(vault));
        let clone = clone.map(|made| canonical_or_normalized(&made.path));
        let ended = match (added_by, clone) {
            (Some(added_by), clone) => {
                people.finish_add(vault_id, added_by, clone, made.is_empty())
            }
            (None, Some(clone)) => people.note_clone_moved(vault_id, clone),
            (None, None) => Ok(()),
        };
        match ended {
            Ok(()) => {}
            Err(Refused::Failed(error)) => return Err(error),
            Err(refused @ Refused::Damaged) => return Err(format!("{refused:?}")),
            // An agent whose key ended since it asked. The same as while the
            // server goes on, except that somebody can have used the Vault by
            // now. With something in the folder that was made it stays, and of a
            // folder that was there nobody can tell, so an admin can bring that
            // one back.
            Err(refused) => {
                let list = listed(registry)?;
                let its_own = made.iter().find(|made| made.is_of(vault));
                let gone = if list.definition(vault_id).is_none() {
                    Ok(())
                } else if its_own.is_some_and(MadeFolder::is_untouched) {
                    registry.take_off(vault_id).map(drop)
                } else if made.is_empty() {
                    let removed_at = people.written_now();
                    let removed = registry.remove(list.revision(), vault_id, removed_at);
                    removed.map(drop)
                } else {
                    Ok(())
                };
                gone.map_err(|error| error.to_string())?;
                let is_listed = listed(registry)?.definition(vault_id).is_some();
                warn!(%vault_id, ?refused, is_listed, "Whoever added a Vault may not, so it has no owner");
            }
        }
    }
    let known = known_vaults(registry)?;
    for made in made.iter().filter(|made| made.path.exists()) {
        if !known.iter().any(|vault| made.holds_notes_of(vault)) {
            made.take_back();
        } else if made.is_clone() && !known.iter().any(|vault| made.is_of(vault)) {
            // A Vault in a folder of it reads the notes there, and nothing
            // downloads them.
            crate::git::home_clone::give_up_download(&made.path)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// Every Vault on the list, and every removed one.
fn known_vaults(registry: &VaultRegistryStore) -> Result<Vec<VaultDefinition>, String> {
    let removed = registry.removed().map_err(|error| error.to_string())?;
    let removed = removed.into_iter().map(|removed| removed.definition);
    Ok(listed(registry)?.definitions().chain(removed).collect())
}

fn listed(registry: &VaultRegistryStore) -> Result<VaultRegistrySnapshot, String> {
    match registry.load().map_err(|error| error.to_string())? {
        VaultRegistryState::Ready(listed) => Ok(listed),
        _ => Err("the list of Vaults can't be read".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list can have the Vault although its save answered with an error.
    #[tokio::test]
    async fn a_vault_that_is_on_the_list_after_all_keeps_its_folder_and_its_note() {
        let (state, _worker, folder) = super::super::test_support::test_state();
        let made = MadeFolder {
            path: folder.path().join("Garden"),
            holds: FirstContent::Nothing,
        };
        let registry = &state.vault_registry;
        let core = VaultCollectionManagement::new(&state, VaultAccess::to_everything());
        let id = VaultRegistryStore::new_vault_id().expect("an ID");
        core.begin_add(id, None, Some(&made)).expect("begun");
        let definition = NewVaultDefinition {
            name: "Garden".to_string(),
            enabled: false,
            source: VaultSource::Local {
                path: made.path.clone(),
            },
            exclude_patterns: Vec::new(),
            https_credentials: None,
            archive_folder: None,
            commit_identity: None,
        };
        let revision = core.listed().expect("the list").revision();
        registry.add_as(id, revision, definition).expect("added");
        core.give_up_add(id, Some(&made));
        core.give_up_made(id, &made);
        assert!(made.path.is_dir());
        assert_eq!(registry.adds_under_way().expect("read").len(), 1);

        registry.take_off(id).expect("off the list");
        core.give_up_add(id, Some(&made));
        assert!(!made.path.exists());
        assert!(registry.adds_under_way().expect("read").is_empty());
    }
}
