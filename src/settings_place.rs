//! Where the settings file is, and what an update from 2.x makes of the old one
//! (ADR-61 decision 4, ADR-59 decision 7).
//!
//! 2.x kept `settings.json` in the cache folder, which people delete. It lives
//! in the state folder since 3.0, unless the operator chose a place with
//! `HATCHDOOR_SETTINGS_FILE`, which both versions then share. The file in the
//! cache folder is read once and never written, for the way back.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::instance_state::InstanceStateStore;
use crate::people::saved_copies;
use crate::runtime_config::{Environment, RETIRED_SETTINGS, RuntimeConfig};
use crate::vault_migration::holds_an_unconverted_install;

const FILE_NAME: &str = "settings.json";
/// The section of the bookkeeping file that says the settings are where this
/// version keeps them. From then on the file in the cache folder counts for
/// nothing, also when an operator moves the new one aside to start afresh.
const SETTLED_SECTION: &str = "settings";
const NOTE_CHANGES: &str = "HATCHDOOR_MCP_WRITE_ENABLED";
/// What 2.x did when nobody had set [`NOTE_CHANGES`].
const NOTE_CHANGES_ON_2X: &str = "false";
/// The web token of 2.x, which came from the environment alone.
pub const WEB_TOKEN_OF_2X: &str = "HATCHDOOR_WEB_BEARER_TOKEN";
/// Its MCP token, from the environment or else saved in Settings.
const MCP_TOKEN_OF_2X: &str = "HATCHDOOR_MCP_BEARER_TOKEN";
/// They stay in the old file for the way back and open nothing from here.
const TOKENS_OF_2X: [&str; 2] = [WEB_TOKEN_OF_2X, MCP_TOKEN_OF_2X];

pub struct SettingsPlace {
    file: PathBuf,
    /// Where 2.x kept them. `None` when the operator chose the place.
    of_2x: Option<PathBuf>,
}

/// The settings an instance starts with. After an update they are not on disk
/// yet, because the people files go first.
pub struct StartingSettings {
    pub config: RuntimeConfig,
    differs_from_disk: bool,
    /// An earlier start did the rest already.
    was_settled: bool,
}

impl SettingsPlace {
    pub fn of(state_dir: &Path, cache_db_path: &Path, chosen: Option<&str>) -> Self {
        match chosen.filter(|path| !path.trim().is_empty()) {
            Some(chosen) => Self {
                file: PathBuf::from(chosen),
                of_2x: None,
            },
            None => {
                let file = state_dir.join(FILE_NAME);
                let of_2x = cache_db_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(FILE_NAME);
                Self {
                    // One folder for both, so one file, like a chosen one.
                    of_2x: (of_2x != file).then_some(of_2x),
                    file,
                }
            }
        }
    }

    /// The file this version reads and writes.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The file 2.x reads and writes.
    pub fn file_of_2x(&self) -> &Path {
        self.of_2x.as_deref().unwrap_or(&self.file)
    }

    /// The MCP token 2.x ran with. As there, one in the environment wins.
    pub fn mcp_token_of_2x(
        &self,
        environment: &BTreeMap<String, String>,
    ) -> Result<Option<String>, String> {
        let pinned = environment.get(MCP_TOKEN_OF_2X);
        match pinned.filter(|token| !token.trim().is_empty()) {
            Some(pinned) => Ok(Some(pinned.clone())),
            None => RuntimeConfig::stored_in(self.file_of_2x(), MCP_TOKEN_OF_2X),
        }
    }

    /// Read them, writing nothing. `left_by_2x` is
    /// [`saved_copies::left_by_2x`].
    pub fn load(
        &self,
        registry_path: &Path,
        instance_state: &InstanceStateStore,
        left_by_2x: bool,
        environment: Environment,
        defaults: BTreeMap<String, String>,
    ) -> Result<StartingSettings, String> {
        let was_settled = instance_state
            .section::<serde_json::Value>(SETTLED_SECTION)
            .is_some();
        let has_registry = registry_path.exists();
        let old = self
            .of_2x
            .as_deref()
            .filter(|old| !was_settled && !self.file.exists() && old.exists());
        if let Some(old) = old.filter(|_| !has_registry) {
            let old = RuntimeConfig::load(old, environment.clone(), defaults.clone())?;
            // Startup refuses this one, in words that name the way.
            if holds_an_unconverted_install(&old.snapshot()) {
                return Ok(StartingSettings {
                    config: old,
                    differs_from_disk: false,
                    was_settled,
                });
            }
        }
        let state_dir = registry_path.parent().unwrap_or_else(|| Path::new("."));
        let nobody_is_on_file = saved_copies::nobody_is_on_file(state_dir);
        let from_2x = if nobody_is_on_file {
            // A start cut short between the people files and the settings left a
            // copy that says where this instance came from.
            let was_cut_short =
                has_registry && !was_settled && saved_copies::came_from_2x(state_dir);
            left_by_2x || was_cut_short
        } else {
            // A return from 2.x finds its own file as it was. One that both
            // versions share came back from the copy.
            left_by_2x && self.of_2x.is_none()
        };
        let note_changes = from_2x.then(|| {
            environment
                .value(NOTE_CHANGES)
                .unwrap_or(NOTE_CHANGES_ON_2X)
                .to_string()
        });
        let carried = old.filter(|_| has_registry && nobody_is_on_file);
        let mut differs_from_disk = carried.is_some();
        let config = RuntimeConfig::load_from(
            carried.unwrap_or(&self.file),
            &self.file,
            environment,
            defaults,
            |stored| {
                if carried.is_some() {
                    for key in RETIRED_SETTINGS.iter().chain(&TOKENS_OF_2X) {
                        stored.remove(*key);
                    }
                }
                if let Some(value) = note_changes
                    && !stored.contains_key(NOTE_CHANGES)
                {
                    stored.insert(NOTE_CHANGES.to_string(), value);
                    differs_from_disk = true;
                }
            },
        )?;
        Ok(StartingSettings {
            config,
            differs_from_disk,
            was_settled,
        })
    }
}

impl StartingSettings {
    /// Write what an update carried over, once the people files are there.
    pub fn settle(&self, instance_state: &InstanceStateStore) -> Result<(), String> {
        if self.differs_from_disk {
            self.config.write_down()?;
        }
        if !self.was_settled
            && let Err(error) = instance_state.write_section(
                SETTLED_SECTION,
                &serde_json::json!({"settled_by": crate::config::version_string()}),
            )
        {
            tracing::warn!("Could not record where the settings are kept: {error}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_live_in_the_state_folder_unless_the_operator_chose_a_place() {
        let place = |chosen| {
            let place = SettingsPlace::of(
                Path::new("/data/state"),
                Path::new("/data/cache/hatchdoor-cache.sqlite3"),
                chosen,
            );
            (place.file().to_path_buf(), place.file_of_2x().to_path_buf())
        };
        let shipped = (
            PathBuf::from("/data/state/settings.json"),
            PathBuf::from("/data/cache/settings.json"),
        );
        assert_eq!(place(None), shipped);
        assert_eq!(place(Some("  ")), shipped);
        let chosen = PathBuf::from("/config/hatchdoor.json");
        assert_eq!(
            place(Some("/config/hatchdoor.json")),
            (chosen.clone(), chosen)
        );
    }
}
