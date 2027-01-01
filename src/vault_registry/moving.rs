//! Vaults whose folder is on its way somewhere else: to somebody else's home
//! folder (ADR-60 decision 8), or out of the way of a clone of another Git
//! address. It is written down beside the list before the first change, so
//! that a server that stops halfway knows at its next start what it was doing.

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

/// Where a Vault was, how it was listed there, and where and why it goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MoveUnderWay {
    pub source: VaultSource,
    pub enabled: bool,
    pub route: Route,
    pub purpose: Purpose,
}

/// Why a folder moves, which says how a move that stopped ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum Purpose {
    Gift {
        new_owner: String,
        /// The Vault has its new owner, and all that is left is the old
        /// folder.
        given: bool,
    },
    /// The clone makes room for one of another address, branch or subfolder.
    SetAside {
        /// What the list says of the Vault once the change is saved.
        next: VaultSource,
        /// There was a clone to move. One that still waited for its first
        /// download is not kept.
        downloaded: bool,
        /// The change is known to be saved, and all that is left is the
        /// original of a copy.
        saved: bool,
    },
}

impl VaultRegistryStore {
    pub(crate) fn note_move(
        &self,
        vault_id: VaultId,
        under_way: MoveUnderWay,
    ) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_moves()?;
        self.note_move_unlocked(vault_id, under_way)
    }

    /// For whoever has the write lock.
    pub(super) fn note_move_unlocked(
        &self,
        vault_id: VaultId,
        under_way: MoveUnderWay,
    ) -> Result<(), VaultRegistryError> {
        self.change_moves(|vaults| {
            vaults.insert(vault_id, under_way);
        })
    }

    pub(crate) fn forget_move(&self, vault_id: VaultId) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_moves()?;
        self.change_moves(|vaults| {
            vaults.remove(&vault_id);
        })
    }

    /// Only when it is still the one along `route`: somebody who does not hold
    /// the Vault can find another one noted by now.
    pub(crate) fn forget_move_along(
        &self,
        vault_id: VaultId,
        route: &Route,
    ) -> Result<(), VaultRegistryError> {
        let _guard = self.lock_moves()?;
        self.change_moves(|vaults| {
            if vaults
                .get(&vault_id)
                .is_some_and(|noted| noted.route.is_same_move(route))
            {
                vaults.remove(&vault_id);
            }
        })
    }

    fn lock_moves(&self) -> Result<std::sync::MutexGuard<'_, ()>, VaultRegistryError> {
        self.write_lock
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)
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
