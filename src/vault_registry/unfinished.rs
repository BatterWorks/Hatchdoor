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
        match self.encoded()? {
            Some(encoded) => understood(&encoded).map_err(|why| self.unusable(why)),
            None => Ok(BTreeMap::new()),
        }
    }

    /// Whether this release understands what is in it. An error is the disk's.
    pub fn says_something<T: DeserializeOwned>(&self) -> Result<bool, VaultRegistryError> {
        let encoded = self.encoded()?;
        Ok(encoded.is_none_or(|encoded| understood::<T>(&encoded).is_ok()))
    }

    fn encoded(&self) -> Result<Option<Vec<u8>>, VaultRegistryError> {
        match fs::read(self.path()) {
            Ok(encoded) => Ok(Some(encoded)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(self.unusable(&error.to_string())),
        }
    }

    fn unusable(&self, why: &str) -> VaultRegistryError {
        VaultRegistryError::Storage(format!(
            "could not read the Vaults {} in '{}': {why}",
            self.what,
            self.path().display()
        ))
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

    pub fn path(&self) -> PathBuf {
        self.registry.path.with_file_name(self.name)
    }
}

fn understood<T: DeserializeOwned>(encoded: &[u8]) -> Result<BTreeMap<VaultId, T>, &'static str> {
    let stored: Stored<T> =
        serde_json::from_slice(encoded).map_err(|_| "it is not what Hatchdoor wrote")?;
    if stored.schema_version != SCHEMA_VERSION {
        return Err("another release of Hatchdoor wrote it");
    }
    Ok(stored.vaults)
}
