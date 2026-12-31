//! A setting changed in the environment (ADR-62 decision 7). Nobody is signed
//! in when that happens, so the start that meets it writes the entry, with the
//! server in place of a person.

use std::collections::BTreeMap;

use super::*;
use crate::runtime_config::{ConfigSnapshot, RETIRED_SETTINGS};

/// The section of the instance's bookkeeping file with what the last start
/// found: each setting it knew, with a fingerprint of the value the environment
/// gave it, or with nothing when it gave none.
const ENVIRONMENT_SECTION: &str = "environment_settings";

type InTheEnvironment = BTreeMap<String, Option<String>>;

impl PeopleAccess {
    /// Write an entry when the environment sets other settings than at the
    /// start before, or sets one to another value. The first start that looks
    /// has nothing to compare with and only remembers them, and so does the
    /// first start of a version that knows a setting the one before did not. A
    /// demo keeps no record.
    pub fn record_changes_in_the_environment(
        &self,
        settings: &ConfigSnapshot,
        instance_state: &InstanceStateStore,
    ) {
        if self.inner.state_dir.is_none() {
            return;
        }
        let now: InTheEnvironment = settings
            .settings()
            .iter()
            .filter(|(key, _)| !RETIRED_SETTINGS.contains(&key.as_str()))
            .map(|(key, setting)| {
                let set = setting.pinned.then_some(&setting.value);
                (key.clone(), set.map(|value| fingerprint::of_setting(value)))
            })
            .collect();
        let before = instance_state.section::<InTheEnvironment>(ENVIRONMENT_SECTION);
        if before.as_ref() == Some(&now) {
            return;
        }
        let before = before.unwrap_or_default();
        let changed: Vec<String> = now
            .iter()
            .filter(|(key, set)| before.get(*key).is_some_and(|earlier| earlier != *set))
            .map(|(key, _)| key.clone())
            .collect();
        if !changed.is_empty() {
            let written = self.change(Unsaved::Undone, |_| {
                Ok(vec![Entry {
                    settings: changed,
                    ..Entry::new(
                        Action::InstanceSettingsChanged,
                        EntryActor::SERVER,
                        ON_THE_SERVER,
                        &CameFrom::default(),
                        self.inner.clock.now(),
                    )
                }])
            });
            // The next start finds the same change and tries again.
            if let Err(refused) = written {
                tracing::error!(
                    ?refused,
                    "Could not record a change of settings in the environment"
                );
                return;
            }
        }
        if let Err(error) = instance_state.write_section(ENVIRONMENT_SECTION, &now) {
            tracing::warn!("Could not remember the settings in the environment: {error}");
        }
    }
}
