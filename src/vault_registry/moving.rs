//! Vaults whose folder is on its way somewhere else: to somebody else's home
//! folder (ADR-60 decision 8), or out of the way of a clone of another Git
//! address. It is written down beside the list before the first change, so
//! that a server that stops halfway knows at its next start what it was doing.

use super::unfinished::Unfinished;
use super::*;
use crate::folder_move::Route;

pub(super) const MOVING_FILE: &str = "vaults-on-the-move.json";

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
        let _guard = self.lock_the_list()?;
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
        let _guard = self.lock_the_list()?;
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
        let _guard = self.lock_the_list()?;
        self.change_moves(|vaults| {
            if vaults
                .get(&vault_id)
                .is_some_and(|noted| noted.route.is_same_move(route))
            {
                vaults.remove(&vault_id);
            }
        })
    }

    pub(crate) fn moves_under_way(
        &self,
    ) -> Result<BTreeMap<VaultId, MoveUnderWay>, VaultRegistryError> {
        self.moving_file().read()
    }

    fn change_moves(
        &self,
        change: impl FnOnce(&mut BTreeMap<VaultId, MoveUnderWay>),
    ) -> Result<(), VaultRegistryError> {
        self.moving_file().change(change)
    }

    fn moving_file(&self) -> Unfinished<'_> {
        Unfinished {
            registry: self,
            name: MOVING_FILE,
            what: "on the move",
        }
    }
}
