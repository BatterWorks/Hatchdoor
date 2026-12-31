//! Vaults whose folder is on its way to somebody else's home folder (ADR-60
//! decision 8). It is written down beside the list before the first change,
//! so that a server that stops halfway knows at its next start what it was
//! doing.

use super::*;
use crate::folder_move::Route;

pub(super) const MOVING_FILE: &str = "vaults-on-the-move.json";
const MOVING_SCHEMA_VERSION: u32 = 1;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMoves {
    schema_version: u32,
    vaults: BTreeMap<VaultId, MoveUnderWay>,
}

/// Where a Vault was, how it was listed there, and where and to whom it goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MoveUnderWay {
    pub source: VaultSource,
    pub enabled: bool,
    pub route: Route,
    pub new_owner: String,
    /// The Vault has its new owner, and all that is left is the old folder.
    pub given: bool,
}

impl VaultRegistryStore {
    pub(crate) fn note_move(
        &self,
        vault_id: VaultId,
        under_way: MoveUnderWay,
    ) -> Result<(), VaultRegistryError> {
        self.change_moves(|vaults| {
            vaults.insert(vault_id, under_way);
        })
    }

    pub(crate) fn forget_move(&self, vault_id: VaultId) -> Result<(), VaultRegistryError> {
        self.change_moves(|vaults| {
            vaults.remove(&vault_id);
        })
    }

    pub(crate) fn moves_under_way(
        &self,
    ) -> Result<BTreeMap<VaultId, MoveUnderWay>, VaultRegistryError> {
        let path = self.moving_path();
        let unusable = |why: String| {
            VaultRegistryError::Storage(format!(
                "could not read the Vaults on the move in '{}': {why}",
                path.display()
            ))
        };
        let encoded = match fs::read(&path) {
            Ok(encoded) => encoded,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(BTreeMap::new());
            }
            Err(error) => return Err(unusable(error.to_string())),
        };
        let stored: StoredMoves = serde_json::from_slice(&encoded)
            .map_err(|_| unusable("it is not what Hatchdoor wrote".to_string()))?;
        if stored.schema_version != MOVING_SCHEMA_VERSION {
            return Err(unusable(
                "another release of Hatchdoor wrote it".to_string(),
            ));
        }
        Ok(stored.vaults)
    }

    /// There is a file only while something is on the move.
    fn change_moves(
        &self,
        change: impl FnOnce(&mut BTreeMap<VaultId, MoveUnderWay>),
    ) -> Result<(), VaultRegistryError> {
        let _guard = self
            .write_lock
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)?;
        let mut vaults = self.moves_under_way()?;
        change(&mut vaults);
        let path = self.moving_path();
        if !vaults.is_empty() {
            return write_private(
                &path,
                &StoredMoves {
                    schema_version: MOVING_SCHEMA_VERSION,
                    vaults,
                },
            );
        }
        match fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(VaultRegistryError::Storage(format!(
                    "could not remove '{}': {error}",
                    path.display()
                )))
            }
            _ => Ok(()),
        }
    }

    fn moving_path(&self) -> PathBuf {
        self.path.with_file_name(MOVING_FILE)
    }
}
