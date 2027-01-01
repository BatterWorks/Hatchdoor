//! Vaults that are being added, and Vaults that an edit makes a clone. What
//! the list does not say of one, who owns it and that Hatchdoor cloned it, is
//! written down beside the list before the folder is made and the list is
//! saved, and goes once the people files have it. A start of the server ends
//! what it finds.

use super::unfinished::Unfinished;
use super::*;

pub(super) const ADDING_FILE: &str = "vaults-being-added.json";

/// What is still to be said of a Vault, and the folder made for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddUnderWay {
    /// `None` for a Vault that somebody has already, and that an edit makes a
    /// clone.
    pub added_by: Option<AddedBy>,
    /// `None` when its folder was there, or is in the state folder.
    pub made: Option<MadeFolder>,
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

impl VaultRegistryStore {
    /// An owner that an earlier note of this Vault has, and that is still to be
    /// saved, stays in it.
    pub(crate) fn note_add(
        &self,
        vault_id: VaultId,
        under_way: AddUnderWay,
    ) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_the_list()?;
        self.adding_file()
            .change(|vaults: &mut BTreeMap<_, AddUnderWay>| {
                let earlier = vaults.remove(&vault_id);
                let added_by = under_way
                    .added_by
                    .or(earlier.and_then(|earlier| earlier.added_by));
                let made = under_way.made;
                vaults.insert(vault_id, AddUnderWay { added_by, made });
            })
    }

    pub(crate) fn forget_add(&self, vault_id: VaultId) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_the_list()?;
        self.adding_file()
            .change(|vaults: &mut BTreeMap<_, AddUnderWay>| {
                vaults.remove(&vault_id);
            })
    }

    /// The same for an edit, which says nothing of who owns the Vault.
    pub(crate) fn forget_made(&self, vault_id: VaultId) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_the_list()?;
        self.adding_file()
            .change(|vaults: &mut BTreeMap<_, AddUnderWay>| {
                if let Some(under_way) = vaults.get_mut(&vault_id) {
                    under_way.made = None;
                }
                vaults.retain(|id, each| *id != vault_id || each.added_by.is_some());
            })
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
