//! The carried-over key, "Shared token from 2.x" (ADR-59 decision 11): the MCP
//! token an instance had on 2.x goes on working for 30 days from the first
//! start of 3.0. Its fingerprint is a slow one, like that of the web token:
//! operators chose these tokens themselves.
//!
//! It is an agent key like any other, apart from this. It belongs to nobody
//! until somebody finished the setup, and to the first admin from then on. It
//! only ever gets less. It never says whose agent it was, because every agent
//! of 2.x had the same token.

use std::collections::HashSet;

use super::agent_keys::{KeyOnFile, OpenedBy};
use super::*;

/// What it is called in the web app, the commits and the activity record.
pub(super) const NAME: &str = "Shared token from 2.x";
const LASTS: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What 2.x lets into the first start after it.
#[derive(Default)]
pub struct LeftBy2x {
    pub web_token: Option<String>,
    /// The MCP token and what it could do, unless agents were switched off.
    pub agents: Option<(String, KeyLevel)>,
}

/// What this server learned of the token since it started. The slow
/// fingerprint cannot be asked at every call of an agent.
#[derive(Default)]
pub(super) struct SeenToken {
    /// The fast fingerprint of the right one, once somebody sent it.
    is: Option<String>,
    /// The addresses it came from. Whoever sent it from there before is no
    /// stranger, and waits for nobody's wrong guesses.
    from: HashSet<Option<IpAddr>>,
    /// The fast fingerprints of secrets that are not it. The same wrong one
    /// again is no new guess, so nothing else keeps it from the slow work.
    is_not: HashSet<String>,
}

/// How many of either are remembered. An agent can come from a new address
/// every day.
const REMEMBERED: usize = 1000;

/// The key as the first start of 3.0 makes it.
pub(super) fn key_for(
    agents: Option<&(String, KeyLevel)>,
    now: SystemTime,
) -> Result<Option<KeyOnFile>, String> {
    // 2.x cut the spaces around it.
    let agents = agents.map(|(token, level)| (token.trim(), *level));
    let Some((token, level)) = agents.filter(|(token, _)| !token.is_empty()) else {
        return Ok(None);
    };
    Ok(Some(KeyOnFile {
        id: new_id().map_err(|error| format!("{error:?}"))?,
        person_id: None,
        name: NAME.to_string(),
        opened_by: OpenedBy::TokenFrom2x {
            fingerprint: fingerprint::of_password(token)?,
        },
        level,
        vaults: KeyVaults::Every,
        made_at: written_time(now),
        made_by: None,
        ends_at: Some(written_time(now + LASTS)),
        last_used_at: None,
    }))
}

impl PeopleAccess {
    /// Until when the agents of 2.x keep working without a key of their own.
    pub fn token_from_2x_ends(&self) -> Option<String> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref()?;
        records.token_from_2x_ends(self.inner.clock.now())
    }

    /// What an agent hears when it connects with that token.
    pub fn note_for(&self, agent: &Agent) -> Option<String> {
        let on_file = self.on_file();
        let key = on_file.records.as_ref()?.token_from_2x()?;
        let ends_at = read_time(key.ends_at.as_deref()?)?;
        (key.id == **agent.key_id()).then(|| {
            format!(
                "This Hatchdoor now uses agent keys, one for each agent. The shared token you connected with stops working on {}. Ask the person you work for to make a key of your own for you, on their own page in the Hatchdoor web app.",
                refusals::spelled_day(ends_at)
            )
        })
    }

    /// Whether `secret` is that token, also after it ended, so that its agent
    /// can be told why it is refused. The error is an address that guessed too
    /// often: unlike a key Hatchdoor made, this one can be guessed.
    pub(super) async fn is_the_token_of_2x(
        &self,
        secret: &str,
        address: Option<IpAddr>,
    ) -> Result<bool, Refused> {
        let sent = fingerprint::of_code(secret);
        if let Some(answer) = self.seen_before(&sent, address) {
            return Ok(answer);
        }
        let secret = secret.to_string();
        self.with_a_password_turn(move |people| {
            // Several can have sent it at once, and one was looked at by now.
            if let Some(answer) = people.seen_before(&sent, address) {
                return Ok(answer);
            }
            let known = {
                let on_file = people.on_file();
                let key = on_file.records.as_ref().and_then(Records::token_from_2x);
                key.map(|key| key.opened_by.fingerprint().to_string())
            };
            let Some(known) = known else {
                return Ok(false);
            };
            let attempt = people.inner.wrong_guesses.begin(address, None, None)?;
            let is_it = people.seen_token().is.as_ref() == Some(&sent)
                || fingerprint::password_matches(secret.trim(), Some(&known));
            if !is_it {
                // Here, because whoever hangs up is not waited for.
                attempt.was_no_key(&secret);
            }
            drop(attempt);
            let mut seen = people.seen_token();
            if is_it {
                seen.is = Some(sent);
                if seen.from.len() >= REMEMBERED {
                    seen.from.clear();
                }
                seen.from.insert(address);
            } else {
                if seen.is_not.len() >= REMEMBERED {
                    seen.is_not.clear();
                }
                seen.is_not.insert(sent);
            }
            Ok(is_it)
        })
        .await
    }

    /// The answer when it takes no slow work and no wait.
    pub(super) fn seen_before(&self, sent: &str, address: Option<IpAddr>) -> Option<bool> {
        let is_on_file = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref();
            records.is_some_and(|records| records.token_from_2x().is_some())
        };
        if !is_on_file {
            return Some(false);
        }
        let seen = self.seen_token();
        match seen.is.as_deref() {
            Some(is) if is != sent => Some(false),
            Some(_) => seen.from.contains(&address).then_some(true),
            None => seen.is_not.contains(sent).then_some(false),
        }
    }

    fn seen_token(&self) -> MutexGuard<'_, SeenToken> {
        self.inner
            .token_from_2x
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl KeyOnFile {
    pub(super) fn is_the_token_of_2x(&self) -> bool {
        matches!(self.opened_by, OpenedBy::TokenFrom2x { .. })
    }

    /// Whether this key may be changed into `after`. The token of 2.x can end
    /// sooner, do less and reach less. Any other key passes: what holds for it
    /// is asked elsewhere.
    pub(super) fn may_become(&self, after: &Self) -> Result<(), Refused> {
        let unusable = |field, message| Err(Refused::Unusable { field, message });
        if !self.is_the_token_of_2x() {
            return Ok(());
        }
        if after.ends_later_than(self) {
            return unusable(
                "ends_at",
                "The shared token from 2.x can only end sooner. Make a key of its own for each agent instead.",
            );
        }
        if after.level > self.level {
            return unusable(
                "level",
                "The shared token from 2.x can only do less than now. Make a key of its own for the agent that needs more.",
            );
        }
        if after.gives_more_than(self) {
            return unusable(
                "vaults",
                "The shared token from 2.x can only reach fewer Vaults than now. Make a key of its own for the agent that needs more.",
            );
        }
        if after.name != self.name {
            return unusable("name", "The shared token from 2.x keeps its name.");
        }
        Ok(())
    }

    fn ends_later_than(&self, before: &Self) -> bool {
        let end = |key: &Self| key.ends_at.as_deref().and_then(read_time);
        match (end(self), end(before)) {
            (Some(end), Some(before)) => end > before,
            (end, _) => end.is_none(),
        }
    }
}

impl Records {
    pub(super) fn token_from_2x(&self) -> Option<&KeyOnFile> {
        self.keys.iter().find(|key| key.is_the_token_of_2x())
    }

    /// When it ends, unless it did.
    pub(super) fn token_from_2x_ends(&self, now: SystemTime) -> Option<String> {
        let key = self.token_from_2x().filter(|key| !key.has_ended(now))?;
        key.ends_at.clone()
    }

    /// The first admin has it from now on, when it still is nobody's.
    pub(super) fn give_the_token_of_2x_away(&mut self) -> Option<KeyOnFile> {
        let first_admin = self.first_admin()?;
        let mut keys = self.keys.iter_mut();
        let key = keys.find(|key| key.is_the_token_of_2x() && key.person_id.is_none())?;
        key.person_id = Some(first_admin);
        Some(key.clone())
    }

    /// The same at the setup, where the first admin hears of it, unless it
    /// ended before anybody came.
    pub(super) fn tell_of_the_token_of_2x(&mut self, now: SystemTime) -> Result<(), Refused> {
        let Some(key) = self.give_the_token_of_2x_away() else {
            return Ok(());
        };
        let id = key.person_id.as_deref().unwrap_or_default();
        if key.has_ended(now) {
            return Ok(());
        }
        let person = self.person_mut(id).ok_or(Refused::NoSuchPerson)?;
        // On no device, so every one of theirs shows it.
        person.tell(NoticeOf::KeyFrom2x, None, "", &CameFrom::default(), now)?;
        if let Some(notice) = person.notices.last_mut() {
            notice.key = Some(key.for_a_notice());
        }
        Ok(())
    }
}
