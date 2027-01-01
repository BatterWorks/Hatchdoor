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

    fn is_of(&self, vault: &VaultDefinition) -> bool {
        LocalFolders::as_written(vault.source()).is_some_and(|on| {
            canonical_or_normalized(&on.checked) == canonical_or_normalized(&self.path)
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
        let under_way = AddUnderWay {
            added_by,
            made: made.cloned(),
        };
        self.state
            .vault_registry
            .note_add(vault_id, under_way)
            .map_err(|error| registry_error(error, None))?;
        made.map_or(Ok(()), MadeFolder::make).map_err(|error| {
            if is_new {
                self.forget_add(vault_id);
            } else {
                self.forget_made(vault_id);
            }
            self.home_error(error)
        })
    }

    /// Its owner is on file, or it is not on the list.
    pub(super) fn forget_add(&self, vault_id: VaultId) {
        log_unforgotten(vault_id, self.state.vault_registry.forget_add(vault_id));
    }

    /// The same after an edit.
    pub(super) fn forget_made(&self, vault_id: VaultId) {
        log_unforgotten(vault_id, self.state.vault_registry.forget_made(vault_id));
    }

    /// The Vault does not come on the list after all.
    pub(super) fn give_up_add(&self, vault_id: VaultId, made: Option<&MadeFolder>) {
        if let Some(made) = made {
            made.take_back();
        }
        self.forget_add(vault_id);
    }

    /// The Vault stays where it was before the edit.
    pub(super) fn give_up_made(&self, vault_id: VaultId, made: &MadeFolder) {
        made.take_back();
        self.forget_made(vault_id);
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
            error!(%error, "Could not read which Vaults were being added");
            return;
        }
    };
    for (vault_id, under_way) in adds {
        let settled = settle(registry, people, vault_id, &under_way).and_then(|()| {
            let forgotten = registry.forget_add(vault_id);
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
        let clone = made
            .as_ref()
            .filter(|made| made.is_clone() && made.is_of(vault));
        let clone = clone.map(|made| canonical_or_normalized(&made.path));
        let ended = match (added_by, clone) {
            (Some(added_by), clone) => people.finish_add(vault_id, added_by, clone, made.is_none()),
            (None, Some(clone)) => people.note_clone_moved(vault_id, clone),
            (None, None) => Ok(()),
        };
        match ended {
            Ok(()) => {}
            Err(Refused::Failed(error)) => return Err(error),
            Err(refused @ Refused::Damaged) => return Err(format!("{refused:?}")),
            // An agent whose key ended since it asked. The same as while the
            // server goes on.
            Err(refused) => {
                warn!(%vault_id, ?refused, "Took a Vault off the list that nobody may add");
                let taken_off = registry.take_off(vault_id);
                taken_off.map_err(|error| error.to_string())?;
            }
        }
    }
    let Some(made) = made.as_ref().filter(|made| made.path.exists()) else {
        return Ok(());
    };
    if !known_vaults(registry)?
        .iter()
        .any(|vault| made.is_of(vault))
    {
        made.take_back();
    }
    Ok(())
}

/// Every Vault on the list, and every removed one.
fn known_vaults(registry: &VaultRegistryStore) -> Result<Vec<VaultDefinition>, String> {
    let VaultRegistryState::Ready(listed) = registry.load().map_err(|error| error.to_string())?
    else {
        return Err("the list of Vaults can't be read".to_string());
    };
    let removed = registry.removed().map_err(|error| error.to_string())?;
    let removed = removed.into_iter().map(|removed| removed.definition);
    Ok(listed.definitions().chain(removed).collect())
}
