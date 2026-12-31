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
    ///
    /// From here on the rules for signing in are the ones in `settings`. Where
    /// they differ from those of the last run, the start does what the web app
    /// would (ADR-58 decision 17). With nobody on file they only begin.
    pub fn record_changes_in_the_environment(
        &self,
        settings: &ConfigSnapshot,
        instance_state: &InstanceStateStore,
    ) {
        // Damaged people files let nobody in, so there is nobody to protect. The
        // next start does this.
        if self.inner.state_dir.is_none() || self.is_damaged() {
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
        let same = before.as_ref() == Some(&now);
        let before = before.unwrap_or_default();
        let changed: Vec<String> = now
            .iter()
            .filter(|(key, set)| before.get(*key).is_some_and(|earlier| earlier != *set))
            .map(|(key, _)| key.clone())
            .collect();
        // Back from 2.x, whose copy of the bookkeeping file holds none, there is
        // nothing to compare with. A guess would tell the admins at each return
        // that a rule was lifted. Only the operator, who made that trip, can have
        // changed one meanwhile.
        let knows_the_last_rules = instance_state
            .section::<SignInRules>(rules::SECTION)
            .is_some();
        if let Some(records) = &mut self.on_file().records
            && (records.people.is_empty() || !knows_the_last_rules)
            && let Ok(rules) = SignInRules::from_snapshot(settings)
        {
            records.rules = rules;
        }
        // Also when the environment sets nothing: then the saved values count,
        // and the rules begin as they were at the last run.
        let written = self.follow_settings(changed, &|| settings.clone(), |action, now| {
            Entry::new(
                action,
                EntryActor::SERVER,
                ON_THE_SERVER,
                &CameFrom::default(),
                now,
            )
        });
        // The next start finds the same change and tries again.
        if let Err(refused) = written {
            tracing::error!(
                ?refused,
                "Could not record a change of settings in the environment"
            );
            return;
        }
        if same {
            return;
        }
        if let Err(error) = instance_state.write_section(ENVIRONMENT_SECTION, &now) {
            tracing::warn!("Could not remember the settings in the environment: {error}");
        }
    }
}
