//! Vaults that are being added, and Vaults that an edit makes a clone. What
//! the list does not say of one, who owns it and that Hatchdoor cloned it, is
//! written down beside the list before the folder is made and the list is
//! saved, and goes once the people files have it. A start of the server ends
//! what it finds.

use super::unfinished::Unfinished;
use super::*;

pub(super) const ADDING_FILE: &str = "vaults-being-added.json";

/// What is still to be said of a Vault, and the folders made for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddUnderWay {
    /// `None` for a Vault that somebody has already, and that an edit makes a
    /// clone.
    pub added_by: Option<AddedBy>,
    /// None when its folder was there, or is in the state folder. More than one
    /// when two edits at once each made one.
    pub made: Vec<MadeFolder>,
}

/// Whose a new Vault is, and who added it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddedBy {
    /// The ID of a person. `None` while there is nobody on file.
    pub owner: Option<String>,
    /// The ID of the key of the agent that added it.
    pub agent_key: Option<String>,
    /// Its entry in the activity record, as it is written there.
    pub entry: serde_json::Value,
}

/// A folder Hatchdoor makes for a Vault.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MadeFolder {
    pub path: PathBuf,
    pub holds: FirstContent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum FirstContent {
    Nothing,
    /// An empty repository that waits for a download from Git, with the Vault
    /// in this subfolder of it.
    Clone {
        vault_subdirectory: Option<PathBuf>,
    },
}

impl AddUnderWay {
    /// One of them only: two edits at once can want the same folder, and the
    /// one that does not get it forgets its own.
    fn forget(&mut self, folder: &MadeFolder) {
        if let Some(at) = self.made.iter().rposition(|made| made == folder) {
            self.made.remove(at);
        }
    }
}

impl VaultRegistryStore {
    /// What an earlier note of this Vault has, and that is still to be done,
    /// stays in it: an owner to save, or the folder of an edit made meanwhile.
    pub(crate) fn note_add(
        &self,
        vault_id: VaultId,
        added_by: Option<AddedBy>,
        made: Option<MadeFolder>,
    ) -> Result<(), VaultRegistryError> {
        self.change_adds(|adds| {
            let under_way = adds.entry(vault_id).or_default();
            under_way.added_by = added_by.or(under_way.added_by.take());
            under_way.made.extend(made);
        })
    }

    /// Whose the Vault is needs no saving any more, and the folder that was
    /// made for it is settled. The folder of an edit made meanwhile stays noted.
    pub(crate) fn forget_add(
        &self,
        vault_id: VaultId,
        made: Option<&MadeFolder>,
    ) -> Result<(), VaultRegistryError> {
        self.change_noted(vault_id, |under_way| {
            under_way.added_by = None;
            made.into_iter().for_each(|made| under_way.forget(made));
        })
    }

    /// The same for the folder of one edit, which says nothing of who owns the
    /// Vault.
    pub(crate) fn forget_made(
        &self,
        vault_id: VaultId,
        made: &MadeFolder,
    ) -> Result<(), VaultRegistryError> {
        self.change_noted(vault_id, |under_way| under_way.forget(made))
    }

    /// The start of the server did all of it.
    pub(crate) fn forget_settled(&self, vault_id: VaultId) -> Result<(), VaultRegistryError> {
        self.change_noted(vault_id, |under_way| *under_way = AddUnderWay::default())
    }

    fn change_noted(
        &self,
        vault_id: VaultId,
        change: impl FnOnce(&mut AddUnderWay),
    ) -> Result<(), VaultRegistryError> {
        self.change_adds(|adds| {
            if let Some(under_way) = adds.get_mut(&vault_id) {
                change(under_way);
                if *under_way == AddUnderWay::default() {
                    adds.remove(&vault_id);
                }
            }
        })
    }

    /// Put a note that says nothing to this release out of the way of the next
    /// one, and answer with where it is now. One that the disk does not give
    /// stays, and so does one it gives now.
    pub(crate) fn set_adds_aside(&self) -> Result<Option<PathBuf>, VaultRegistryError> {
        let note = self.adding_file();
        if note.says_something::<AddUnderWay>()? {
            return Ok(None);
        }
        let aside = (1..)
            .map(|nth| format!("vaults-being-added.unreadable-{nth}.json"))
            .map(|name| self.path.with_file_name(name))
            .find(|aside| !aside.exists())
            .expect("a free name");
        fs::rename(note.path(), &aside)
            .map_err(|error| VaultRegistryError::Storage(error.to_string()))?;
        Ok(Some(aside))
    }

    fn change_adds(
        &self,
        change: impl FnOnce(&mut BTreeMap<VaultId, AddUnderWay>),
    ) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_the_list()?;
        self.adding_file().change(change)
    }

    pub(crate) fn adds_under_way(
        &self,
    ) -> Result<BTreeMap<VaultId, AddUnderWay>, VaultRegistryError> {
        self.adding_file().read()
    }

    fn adding_file(&self) -> Unfinished<'_> {
        Unfinished {
            registry: self,
            name: ADDING_FILE,
            what: "being added",
        }
    }
}
