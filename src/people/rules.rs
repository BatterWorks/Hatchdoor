//! The two rules about signing in that an admin sets (ADR-58 decisions 4, 5
//! and 17): who needs a code from their phone, and how long a sign-in lasts.
//!
//! They are saved with the other settings. The people on file carry them too
//! ([`Records::rules`]), so that every check reads the same ones, and a change
//! of them goes through [`PeopleAccess::settings_changed`], which ends the
//! sign-ins it makes too old.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::activity::SignedOut;
use super::vault_access::VaultAccess;
use super::*;
use crate::runtime_config::{ConfigSnapshot, RuntimeConfig};

pub const SECOND_STEP: &str = "HATCHDOOR_SECOND_STEP";
pub const SIGN_IN_DAYS: &str = "HATCHDOOR_SIGN_IN_DAYS";

/// The values of [`SECOND_STEP`], its default first: a code from everyone, or
/// from admins alone while the others choose for themselves.
pub const SECOND_STEP_CHOICES: [&str; 2] = ["everyone", "admins"];

/// How many days a sign-in lasts at most, however much it is used. An admin
/// sets fewer and never more.
pub const LONGEST_SIGN_IN_DAYS: u32 = 30;

/// The section of the instance's bookkeeping file with the rules it last ran
/// with. A start under others is a change like one in the web app.
pub(super) const SECTION: &str = "sign_in_rules";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInRules {
    pub code_from_everyone: bool,
    pub days: u32,
}

impl Default for SignInRules {
    fn default() -> Self {
        Self {
            code_from_everyone: true,
            days: LONGEST_SIGN_IN_DAYS,
        }
    }
}

impl SignInRules {
    /// The error names the setting and never repeats its value.
    pub fn from_snapshot(settings: &ConfigSnapshot) -> Result<Self, String> {
        let [everyone, admins] = SECOND_STEP_CHOICES;
        let second_step = settings.required(SECOND_STEP)?.trim();
        let code_from_everyone = if second_step.eq_ignore_ascii_case(everyone) {
            true
        } else if second_step.eq_ignore_ascii_case(admins) {
            false
        } else {
            return Err(format!("{SECOND_STEP} has to be {everyone} or {admins}"));
        };
        let days = days(settings.required(SIGN_IN_DAYS)?).ok_or_else(|| {
            format!("{SIGN_IN_DAYS} has to be a whole number from 1 to {LONGEST_SIGN_IN_DAYS}")
        })?;
        Ok(Self {
            code_from_everyone,
            days,
        })
    }

    pub(super) fn longest_sign_in(self) -> Duration {
        Duration::from_secs(u64::from(self.days) * 24 * 60 * 60)
    }

    /// Nothing lifts it for an admin.
    pub(super) fn needs_code(self, person: &Person) -> bool {
        self.code_from_everyone || person.admin
    }
}

/// `text` as a number of days [`SIGN_IN_DAYS`] takes.
pub fn days(text: &str) -> Option<u32> {
    let text = text.trim();
    // `u32` would also read "+7".
    let is_a_number = text.bytes().all(|byte| byte.is_ascii_digit());
    let days = text.parse().ok().filter(|_| is_a_number)?;
    (1..=LONGEST_SIGN_IN_DAYS).contains(&days).then_some(days)
}

impl PeopleAccess {
    /// How long a sign-in made now lasts at most.
    pub fn longest_sign_in(&self) -> Duration {
        let on_file = self.on_file();
        let rules = on_file.records.as_ref().map(|records| records.rules);
        rules.unwrap_or_default().longest_sign_in()
    }

    /// These settings of the instance were saved with another value, and
    /// `saved` has it.
    pub async fn settings_changed(
        &self,
        access: &VaultAccess,
        settings: Vec<String>,
        saved: RuntimeConfig,
    ) -> Result<(), Refused> {
        let access = access.clone();
        self.off_the_async_threads(move |people| {
            // Read in the step that makes the change, so that the last of two
            // saves is the one that stays.
            people.follow_settings(
                settings,
                &|| saved.snapshot().as_ref().clone(),
                |action, now| access.entry(action, now),
            )
        })
        .await?
    }

    /// Follow the rules in `settings` from now on, and record that `changed`
    /// got another value. `entry` begins an entry of whoever changed them. What
    /// this does holds until a restart also when the disk does not take it: the
    /// settings are saved by now, and the next start does the rest.
    pub(super) fn follow_settings(
        &self,
        mut changed: Vec<String>,
        settings: &dyn Fn() -> ConfigSnapshot,
        entry: impl Fn(Action, SystemTime) -> Entry,
    ) -> Result<(), Refused> {
        // Most starts find everything as it was, and need no write.
        let rules = SignInRules::from_snapshot(&settings()).map_err(Refused::Failed)?;
        let is_same = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.rules == rules
        };
        if is_same && changed.is_empty() {
            self.remember_rules(rules);
            return Ok(());
        }
        let mut followed = rules;
        self.change(Unsaved::Kept, |records| {
            let now = self.inner.clock.now();
            let rules = SignInRules::from_snapshot(&settings()).map_err(Refused::Failed)?;
            let before = std::mem::replace(&mut records.rules, rules);
            followed = rules;
            let mut entries = Vec::new();
            if before.code_from_everyone && !rules.code_from_everyone {
                changed.retain(|key| key != SECOND_STEP);
                entries.push(Entry {
                    settings: vec![SECOND_STEP.to_string()],
                    ..entry(Action::SecondStepLifted, now)
                });
            }
            if !changed.is_empty() {
                entries.push(Entry {
                    settings: changed,
                    ..entry(Action::InstanceSettingsChanged, now)
                });
            }
            for (person, signed_out) in records.end_the_too_old(now) {
                entries.push(Entry {
                    person: Some(person),
                    signed_out,
                    ..entry(Action::PersonSignedOut, now)
                });
            }
            Ok(entries)
        })?;
        self.remember_rules(followed);
        Ok(())
    }

    /// Start with the rules the instance last ran with, before
    /// [`Self::follow_settings`] compares them with today's.
    pub(super) fn begin_with_the_last_rules(&self) {
        let store = self.inner.instance_state.as_ref();
        let last = store.and_then(|store| store.section::<SignInRules>(SECTION));
        if let Some(last) = last
            && let Some(records) = &mut self.on_file().records
        {
            records.rules = last;
        }
    }

    fn remember_rules(&self, rules: SignInRules) {
        let Some(store) = &self.inner.instance_state else {
            return;
        };
        if store.section::<SignInRules>(SECTION) == Some(rules) {
            return;
        }
        if let Err(error) = store.write_section(SECTION, &rules) {
            tracing::warn!("Could not remember the rules for signing in: {error}");
        }
    }
}

impl Records {
    pub(super) fn has_ended(&self, sign_in: &SignIn, now: SystemTime) -> bool {
        has_ended(sign_in, now, self.rules.longest_sign_in())
    }

    /// End the sign-ins that lasted longer than the rules allow, and say whose
    /// they were.
    fn end_the_too_old(&mut self, now: SystemTime) -> Vec<(EntryPerson, Vec<SignedOut>)> {
        let longest = self.rules.longest_sign_in();
        let everyone: Vec<PersonRef> = self.people.iter().map(person_ref).collect();
        let ended = everyone.into_iter().map(|person| {
            let devices = self.sign_out(&person.id, |each| has_ended(each, now, longest));
            ((&person).into(), devices)
        });
        ended.filter(|(_, devices)| !devices.is_empty()).collect()
    }

    /// Whether the person can sign in with a password alone: an admin excused
    /// them, and they have no app on file. One they have is asked for until
    /// they stop using it themselves.
    pub(super) fn may_do_without_code(&self, person: &Person) -> bool {
        !self.rules.needs_code(person) && person.authenticator.is_none()
    }
}
