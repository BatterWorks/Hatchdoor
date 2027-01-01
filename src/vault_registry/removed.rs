//! Vaults that were removed and can still come back (ADR-61 decision 1).
//!
//! What it takes to bring one back is what the list said of it, its sign-in
//! for Git included, in a private file beside the list. The list itself stays
//! as every release of Hatchdoor reads it.
//!
//! A removal writes here first and a return takes away here last, so a stop in
//! between leaves a Vault in both files. The list wins then: a Vault on it is
//! not a removed one.

use super::*;

pub(super) const REMOVED_FILE: &str = "removed-vaults.json";
const REMOVED_SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRemovedVaults {
    schema_version: u32,
    vaults: BTreeMap<VaultId, RemovedRecord>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovedRecord {
    removed_at: String,
    vault: VaultRecord,
}

/// A Vault that is off the list, and whose files are still there.
#[derive(Clone, Debug)]
pub struct RemovedVault {
    pub removed_at: String,
    pub definition: VaultDefinition,
}

/// The Vaults somebody holds, each with the folders that are part of it.
pub(super) type Held = Arc<Mutex<BTreeMap<VaultId, Vec<PathBuf>>>>;

/// Holds one Vault still while its folder moves or goes: until this is
/// dropped, nothing else changes, removes or brings back that Vault.
#[must_use]
pub(crate) struct HeldVault {
    vault_id: VaultId,
    held: Held,
}

impl HeldVault {
    /// Nor does another Vault get this folder, one inside it or one around it.
    pub(crate) fn with_folder(&self, folder: &Path) {
        if let Ok(mut held) = self.held.lock() {
            let folders = held.entry(self.vault_id).or_default();
            folders.push(canonical_or_normalized(folder));
        }
    }
}

impl Drop for HeldVault {
    fn drop(&mut self) {
        if let Ok(mut held) = self.held.lock() {
            held.remove(&self.vault_id);
        }
    }
}

impl VaultRegistryStore {
    /// Take a Vault off the list and keep what it takes to bring it back.
    /// [`Self::disconnect`] keeps nothing.
    pub fn remove(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
        removed_at: String,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let mut vaults = self.ready_at(expected_revision)?.vaults;
        let Some(vault) = vaults.remove(&vault_id) else {
            return Err(vault_not_found());
        };
        self.commit_prepared(expected_revision, vaults, None, || {
            let mut removed = self.load_removed()?;
            removed.insert(vault_id, RemovedRecord { removed_at, vault });
            self.persist_removed(removed)
        })
        .map_err(either)
    }

    /// The removed Vaults, the last one first.
    pub fn removed(&self) -> Result<Vec<RemovedVault>, VaultRegistryError> {
        let VaultRegistryState::Ready(listed) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired);
        };
        let mut removed: Vec<_> = self
            .load_removed()?
            .into_iter()
            .filter(|(vault_id, _)| !listed.vaults.contains_key(vault_id))
            .map(|(vault_id, record)| RemovedVault {
                removed_at: record.removed_at,
                definition: record.vault.redacted(vault_id),
            })
            .collect();
        removed.sort_by(|one, other| other.removed_at.cmp(&one.removed_at));
        Ok(removed)
    }

    /// Put a removed Vault back on the list as it was, with its ID, unless its
    /// name or its folder is another Vault's by now.
    pub fn bring_back(
        &self,
        expected_revision: u64,
        vault_id: VaultId,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let mut vaults = self.ready_at(expected_revision)?.vaults;
        let removed = self.load_removed()?;
        let Some(RemovedRecord { vault, .. }) = removed
            .get(&vault_id)
            .filter(|_| !vaults.contains_key(&vault_id))
            .cloned()
        else {
            return Err(vault_not_found());
        };
        ensure_free_name(&vaults, Some(vault_id), &vault.name)?;
        self.ensure_free_folder(&vaults, vault_id, &vault.source)?;
        vaults.insert(vault_id, vault);
        let snapshot = self.commit(expected_revision, vaults)?;
        // It is on the list, which is what counts from here on.
        if let Err(error) = self.forget_removed(&[vault_id]) {
            tracing::warn!(%vault_id, %error, "could not take a Vault off the removed ones");
        }
        Ok(snapshot)
    }

    /// The files of these removed Vaults are gone, so there is nothing left to
    /// bring back.
    pub fn forget_removed(&self, vault_ids: &[VaultId]) -> Result<(), VaultRegistryError> {
        let _guard = self
            .write_lock
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)?;
        let mut removed = self.load_removed()?;
        removed.retain(|vault_id, _| !vault_ids.contains(vault_id));
        self.persist_removed(removed)
    }

    /// `None` when somebody holds it already.
    pub(crate) fn hold(&self, vault_id: VaultId) -> Option<HeldVault> {
        let mut held = self.held.lock().ok()?;
        if held.contains_key(&vault_id) {
            return None;
        }
        held.insert(vault_id, Vec::new());
        Some(HeldVault {
            vault_id,
            held: self.held.clone(),
        })
    }

    /// Take a Vault off the list that was just added and could not be given an
    /// owner, wherever the list is by now. Nothing keeps it.
    pub(crate) fn take_off(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.at_any_revision(|current| {
            let mut vaults = current.vaults;
            vaults.remove(&vault_id).ok_or_else(vault_not_found)?;
            self.commit(current.revision, vaults)
        })
    }

    /// Make a change that holds at whatever revision the list is: changes to
    /// other Vaults go on meanwhile, and each moves the list on.
    fn at_any_revision(
        &self,
        change: impl Fn(VaultRegistrySnapshot) -> Result<VaultRegistrySnapshot, VaultRegistryError>,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        for _ in 0..20 {
            let VaultRegistryState::Ready(current) = self.load()? else {
                return Err(VaultRegistryError::RecoveryRequired);
            };
            match change(current) {
                Err(VaultRegistryError::RevisionConflict { .. }) => {}
                done => return done,
            }
        }
        Err(VaultRegistryError::Storage(
            "the Vault list kept changing".to_string(),
        ))
    }

    /// The held Vault is somewhere else now, or on again. Everything else about
    /// it stays, its sign-in for Git included.
    pub(crate) fn settle(
        &self,
        held: &HeldVault,
        source: VaultSource,
        enabled: bool,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        self.at_any_revision(|current| {
            let revision = current.revision;
            let mut vaults = current.vaults;
            self.ensure_free_folder(&vaults, held.vault_id, &source)?;
            let Some(record) = vaults.get_mut(&held.vault_id) else {
                return Err(vault_not_found());
            };
            record.source = source.clone();
            record.enabled = enabled;
            self.commit_of(Some(held.vault_id), revision, vaults, None, || {
                Ok::<(), VaultRegistryError>(())
            })
            .map_err(either)
        })
    }

    /// Whether going from `before` to `after` changes a Vault somebody holds,
    /// or puts another one in its folder.
    pub(super) fn changes_a_held_vault(
        &self,
        by: Option<VaultId>,
        before: &BTreeMap<VaultId, VaultRecord>,
        after: &BTreeMap<VaultId, VaultRecord>,
    ) -> Result<bool, VaultRegistryError> {
        let held = self
            .held
            .lock()
            .map_err(|_| VaultRegistryError::LockPoisoned)?;
        let mut others = held.iter().filter(|(vault_id, _)| Some(**vault_id) != by);
        Ok(others.any(|(held_id, folders)| {
            before.get(held_id) != after.get(held_id)
                || after
                    .iter()
                    .filter(|(vault_id, record)| {
                        *vault_id != held_id && before.get(vault_id) != Some(record)
                    })
                    .any(|(vault_id, record)| {
                        let path = self.source_vault_path(*vault_id, &record.source);
                        let path = canonical_or_normalized(&path);
                        folders.iter().any(|folder| paths_overlap(&path, folder))
                    })
        }))
    }

    fn ready_at(
        &self,
        expected_revision: u64,
    ) -> Result<VaultRegistrySnapshot, VaultRegistryError> {
        let VaultRegistryState::Ready(current) = self.load()? else {
            return Err(VaultRegistryError::RecoveryRequired);
        };
        ensure_revision(&current, expected_revision)?;
        Ok(current)
    }

    fn ensure_free_folder(
        &self,
        vaults: &BTreeMap<VaultId, VaultRecord>,
        vault_id: VaultId,
        source: &VaultSource,
    ) -> Result<(), VaultRegistryError> {
        self.ensure_outside_instance_state(source)?;
        let folder = canonical_or_normalized(&self.source_vault_path(vault_id, source));
        self.ensure_no_path_overlap(vaults, vault_id, &folder)
    }

    fn removed_path(&self) -> PathBuf {
        self.path.with_file_name(REMOVED_FILE)
    }

    fn load_removed(&self) -> Result<BTreeMap<VaultId, RemovedRecord>, VaultRegistryError> {
        let path = self.removed_path();
        let unusable = |why: String| {
            VaultRegistryError::Storage(format!(
                "could not read the removed Vaults in '{}': {why}. Restore a backup of it, or move it aside",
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
        // The parser's own words can quote a sign-in.
        let stored: StoredRemovedVaults = serde_json::from_slice(&encoded)
            .map_err(|_| unusable("it is not what Hatchdoor wrote".to_string()))?;
        if stored.schema_version != REMOVED_SCHEMA_VERSION {
            return Err(unusable(
                "another release of Hatchdoor wrote it".to_string(),
            ));
        }
        Ok(stored.vaults)
    }

    fn persist_removed(
        &self,
        vaults: BTreeMap<VaultId, RemovedRecord>,
    ) -> Result<(), VaultRegistryError> {
        write_private(
            &self.removed_path(),
            &StoredRemovedVaults {
                schema_version: REMOVED_SCHEMA_VERSION,
                vaults,
            },
        )
    }
}

fn vault_not_found() -> VaultRegistryError {
    VaultRegistryError::InvalidDefinition(VaultDefinitionError::VaultNotFound)
}

fn either(error: PreparedEditError<VaultRegistryError>) -> VaultRegistryError {
    match error {
        PreparedEditError::Registry(error) | PreparedEditError::Prepare(error) => error,
    }
}
