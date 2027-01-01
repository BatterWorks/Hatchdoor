//! A private file beside the list that says what Hatchdoor is in the middle of
//! with a Vault, so that a server that stops halfway knows at its next start.
//! It is there only while something is under way.

use super::*;
use serde::de::DeserializeOwned;

const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored<T> {
    schema_version: u32,
    vaults: BTreeMap<VaultId, T>,
}

/// The file called `name`, about Vaults that are `what`.
pub(super) struct Unfinished<'a> {
    pub registry: &'a VaultRegistryStore,
    pub name: &'static str,
    pub what: &'static str,
}

impl Unfinished<'_> {
    pub fn read<T: DeserializeOwned>(&self) -> Result<BTreeMap<VaultId, T>, VaultRegistryError> {
        let path = self.path();
        let unusable = |why: String| {
            VaultRegistryError::Storage(format!(
                "could not read the Vaults {} in '{}': {why}",
                self.what,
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
        let stored: Stored<T> = serde_json::from_slice(&encoded)
            .map_err(|_| unusable("it is not what Hatchdoor wrote".to_string()))?;
        if stored.schema_version != SCHEMA_VERSION {
            return Err(unusable(
                "another release of Hatchdoor wrote it".to_string(),
            ));
        }
        Ok(stored.vaults)
    }

    /// For whoever has the write lock.
    pub fn change<T: Serialize + DeserializeOwned>(
        &self,
        change: impl FnOnce(&mut BTreeMap<VaultId, T>),
    ) -> Result<(), VaultRegistryError> {
        let mut vaults = self.read()?;
        change(&mut vaults);
        let path = self.path();
        if !vaults.is_empty() {
            let schema_version = SCHEMA_VERSION;
            let stored = Stored {
                schema_version,
                vaults,
            };
            return write_private(&path, &stored);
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

    fn path(&self) -> PathBuf {
        self.registry.path.with_file_name(self.name)
    }
}
