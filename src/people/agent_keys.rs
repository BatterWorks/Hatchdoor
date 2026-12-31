//! Agent keys (ADR-59): how an agent acts for one person.
//!
//! A person makes a key for each agent. Its secret is shown once and kept as
//! a fingerprint. A door hands a presented secret to
//! [`PeopleAccess::agent_behind`] and gets an [`Agent`], which only this module
//! makes. What the agent reaches is asked again for each Vault, from the key
//! and the person as they are at that moment, so a cancelled key, an ended
//! grant or a removed person counts at the next call.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::activity::EntryKey;
use super::*;
use crate::vault_registry::VaultId;

/// What every secret begins with, so that people and secret scanners can tell
/// what one is.
const SECRET_STARTS: &str = "hdk-";
/// ADR-49 cuts a client's name there too, and both go in a commit.
const NAME_MAX_CHARS: usize = 100;
/// The moment of a key's last use is saved this often at most.
pub(super) const SAVE_KEY_USE_EVERY: Duration = Duration::from_secs(60);

/// An agent key as it is on file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyOnFile {
    pub id: String,
    /// Whom its agent acts for.
    pub person_id: String,
    pub name: String,
    #[serde(flatten)]
    pub opened_by: OpenedBy,
    /// The most its agent does on any Vault.
    pub level: Level,
    pub vaults: KeyVaults,
    pub made_at: String,
    /// The ID of who made it, when that was somebody else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
}

/// How an agent shows that it holds the key. Access given through a sign-in
/// button can join as a second kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenedBy {
    Secret { fingerprint: String },
}

/// Which Vaults a key reaches, of those its person does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyVaults {
    /// Every one, those shared with the person later included.
    Every,
    Picked(Vec<VaultId>),
}

impl KeyVaults {
    fn includes(&self, vault_id: VaultId) -> bool {
        match self {
            Self::Every => true,
            Self::Picked(picked) => picked.contains(&vault_id),
        }
    }

    fn is_wider_than(&self, before: &Self) -> bool {
        match (self, before) {
            (_, Self::Every) => false,
            (Self::Every, Self::Picked(_)) => true,
            (Self::Picked(now), Self::Picked(before)) => {
                now.iter().any(|vault_id| !before.contains(vault_id))
            }
        }
    }
}

/// An agent whose key was checked, and the person it acts for, by the names of
/// that moment.
#[derive(Clone, Debug)]
pub struct Agent {
    key_id: Arc<str>,
    key_name: String,
    person: PersonRef,
}

impl Agent {
    /// What tells this key from every other, for a budget or a link. It opens
    /// nothing.
    pub fn key_id(&self) -> &Arc<str> {
        &self.key_id
    }

    pub fn key_name(&self) -> &str {
        &self.key_name
    }

    pub fn person(&self) -> &PersonRef {
        &self.person
    }
}

/// What someone asks for in a new key.
pub struct NewKey {
    pub name: String,
    pub level: Level,
    pub vaults: KeyVaults,
    pub ends_at: Option<String>,
}

/// What changes about a key. What is `None` stays.
#[derive(Default)]
pub struct KeyChange {
    pub name: Option<String>,
    pub level: Option<Level>,
    pub vaults: Option<KeyVaults>,
    /// `Some(None)` takes the end date away.
    pub ends_at: Option<Option<String>>,
}

impl KeyOnFile {
    /// Whether it could do more than it could as `before`.
    pub(super) fn gives_more_than(&self, before: &Self) -> bool {
        self.level > before.level || self.vaults.is_wider_than(&before.vaults)
    }
}

impl KeyChange {
    /// Whether the key could do more afterwards, which asks for proof.
    fn gives_more_than(&self, key: &KeyOnFile) -> bool {
        self.level.is_some_and(|level| level > key.level)
            || (self.vaults.as_ref()).is_some_and(|vaults| vaults.is_wider_than(&key.vaults))
    }
}

/// A key just made. The secret exists nowhere else.
pub struct MadeKey {
    pub id: String,
    pub secret: String,
}

/// A key as its person and the admins see it.
#[derive(Clone, Debug, Serialize)]
pub struct ListedKey {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub level: Level,
    /// A picked Vault the person does not reach now is left out.
    pub vaults: KeyVaults,
    pub made_at: String,
    /// Who made it, by the name they have now, when that was not its person.
    pub made_by: Option<String>,
    pub ends_at: Option<String>,
    pub ended: bool,
    pub last_used_at: Option<String>,
}

/// What a notice says about the key it is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticedKey {
    pub id: String,
    pub name: String,
    pub level: Level,
    pub vaults: KeyVaults,
}

impl PeopleAccess {
    /// The agent that presented `secret`, while its key works. That counts as a
    /// use of the key.
    pub fn agent_behind(&self, secret: &str) -> Option<Agent> {
        let fingerprint = fingerprint::of_code(secret);
        let now = self.inner.clock.now();
        let mut on_file = self.on_file();
        let records = on_file.records.as_mut()?;
        let place = records.keys.iter().position(|key| {
            let OpenedBy::Secret { fingerprint: known } = &key.opened_by;
            *known == fingerprint
        })?;
        let agent = records.agent_of(&records.keys[place], now)?;
        records.keys[place].last_used_at = Some(written_time(now));
        let saved = on_file.key_uses_saved.get(agent.key_id());
        let due = saved
            .and_then(|saved| now.duration_since(*saved).ok())
            .is_none_or(|since| since >= SAVE_KEY_USE_EVERY);
        if due {
            on_file
                .key_uses_saved
                .insert(Arc::clone(agent.key_id()), now);
            drop(on_file);
            let people = self.clone();
            // Nobody waits for it, and a failure is in the log.
            tokio::task::spawn_blocking(move || people.save_key_uses());
        }
        Some(agent)
    }

    /// The agent of the key with this ID, while the key works: for what it
    /// asked for earlier, such as a transfer link. Not a use of the key.
    pub fn agent_with(&self, key_id: &str) -> Option<Agent> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref()?;
        let key = records.keys.iter().find(|key| key.id == key_id)?;
        records.agent_of(key, self.inner.clock.now())
    }

    fn save_key_uses(&self) {
        let Some(state_dir) = &self.inner.state_dir else {
            return;
        };
        let _changing = self.changing();
        let keys = (self.on_file().records.as_ref()).map(|records| records.keys.clone());
        if let Some(keys) = keys
            && let Err(error) = files::write_keys(state_dir, &keys)
        {
            tracing::warn!("Could not save when an agent key was last used: {error}");
        }
    }

    /// Make a key for an agent of the person with this ID. An admin makes one
    /// for somebody else. `proof` is as in [`Self::prove`].
    pub async fn make_key(
        &self,
        actor: &Actor,
        person_id: String,
        asked: NewKey,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<MadeKey, Refused> {
        let own = person_id == actor.person().id;
        if !own {
            self.require_admin(actor)?;
        }
        self.prove(actor, proof).await?;
        let code = fingerprint::new_code().map_err(Refused::Failed)?;
        let made = MadeKey {
            id: new_id()?,
            secret: format!("{SECRET_STARTS}{code}"),
        };
        let key = KeyOnFile {
            id: made.id.clone(),
            name: accept_key_name(&asked.name)?,
            opened_by: OpenedBy::Secret {
                fingerprint: fingerprint::of_code(&made.secret),
            },
            level: asked.level,
            vaults: asked.vaults,
            made_at: self.written_now(),
            made_by: (!own).then(|| actor.person().id.clone()),
            ends_at: self.accept_end(asked.ends_at)?,
            last_used_at: None,
            person_id,
        };
        self.change_keys(actor, caller, move |records, act| {
            records.proved(act.actor, act.now)?;
            if !own {
                records.admin_behind(act.actor, act.now)?;
            }
            let person = records
                .person(&key.person_id)
                .ok_or(Refused::NoSuchPerson)?;
            if !person.has_joined() {
                return Err(Refused::NotJoined);
            }
            let mut key = key;
            key.vaults = records.accept_picks(key.vaults, &key.person_id)?;
            records.keys.push(key.clone());
            records.tell_of_key(act, NoticeOf::KeyMade, &key)?;
            Ok(vec![records.key_entry(act, Action::KeyMade, &key)])
        })
        .await?;
        Ok(made)
    }

    /// Change a key of one's own, one that has not ended. `proof` is needed
    /// when it could do more afterwards.
    pub async fn change_key(
        &self,
        actor: &Actor,
        key_id: String,
        mut change: KeyChange,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        if let Some(name) = &mut change.name {
            *name = accept_key_name(name)?;
        }
        if let Some(ends_at) = &mut change.ends_at {
            *ends_at = self.accept_end(ends_at.take())?;
        }
        let gives_more = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            change.gives_more_than(records.key_of(&actor.person().id, &key_id)?)
        };
        if gives_more {
            self.prove(actor, proof).await?;
        }
        self.change_keys(actor, caller, move |records, act| {
            let person_id = &act.actor.person().id;
            let before = records.key_of(person_id, &key_id)?.clone();
            if before.has_ended(act.now) {
                return Err(Refused::KeyEnded);
            }
            // Asked here again: it can have been narrowed meanwhile.
            if change.gives_more_than(&before) {
                records.proved(act.actor, act.now)?;
            }
            let mut key = before.clone();
            if let Some(name) = change.name {
                key.name = name;
            }
            if let Some(level) = change.level {
                key.level = level;
            }
            if let Some(vaults) = change.vaults {
                key.vaults = records.accept_picks(vaults, person_id)?;
            }
            if let Some(ends_at) = change.ends_at {
                key.ends_at = ends_at;
            }
            if key == before {
                return Ok(Vec::new());
            }
            let on_file = records.keys.iter_mut().find(|each| each.id == key.id);
            *on_file.ok_or(Refused::NoSuchKey)? = key.clone();
            records.tell_of_key(act, NoticeOf::KeyChanged, &key)?;
            let mut entry = records.key_entry(act, Action::KeyChanged, &key);
            entry.earlier_level = (before.level != key.level).then_some(before.level);
            if before.name != key.name {
                entry.new_name = Some(key.name);
                if let Some(named) = &mut entry.key {
                    named.name = before.name;
                }
            }
            Ok(vec![entry])
        })
        .await
    }

    /// Cancel a key of the person with this ID, or take one that has ended off
    /// the list. Its own person and any admin do, and nobody is asked for
    /// proof.
    pub async fn cancel_key(
        &self,
        actor: &Actor,
        person_id: String,
        key_id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.change_keys(actor, caller, move |records, act| {
            if act.actor.person().id != person_id {
                records.admin_behind(act.actor, act.now)?;
            }
            let key = records.key_of(&person_id, &key_id)?.clone();
            records.keys.retain(|each| each.id != key.id);
            let action = if key.has_ended(act.now) {
                Action::KeyCleared
            } else {
                records.tell_of_key(act, NoticeOf::KeyCancelled, &key)?;
                Action::KeyCancelled
            };
            Ok(vec![records.key_entry(act, action, &key)])
        })
        .await
    }

    async fn change_keys(
        &self,
        actor: &Actor,
        caller: Caller,
        change: impl FnOnce(&mut Records, &Act<'_>) -> Result<Vec<Entry>, Refused> + Send + 'static,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let from = caller.came_from();
            let act = Act {
                actor: &actor,
                from: &from,
                now: people.inner.clock.now(),
            };
            people.change(Unsaved::Undone, |records| {
                records.behind(&actor, act.now)?;
                change(records, &act)
            })
        })
        .await?
    }

    fn accept_end(&self, ends_at: Option<String>) -> Result<Option<String>, Refused> {
        let Some(ends_at) = ends_at else {
            return Ok(None);
        };
        read_time(&ends_at)
            .filter(|end| *end > self.inner.clock.now())
            .map(|end| Some(written_time(end)))
            .ok_or(Refused::Unusable {
                field: "ends_at",
                message: "Choose an end date that is still to come.",
            })
    }
}

fn accept_key_name(raw: &str) -> Result<String, Refused> {
    crate::instance_state::clean_line(raw, NAME_MAX_CHARS).ok_or(Refused::Unusable {
        field: "name",
        message: "Give the key a name, so you know later which agent uses it.",
    })
}

impl KeyOnFile {
    /// One whose end cannot be read has ended.
    pub(super) fn has_ended(&self, now: SystemTime) -> bool {
        self.ends_at
            .as_deref()
            .is_some_and(|end| read_time(end).is_none_or(|end| now >= end))
    }

    fn for_an_entry(&self) -> EntryKey {
        EntryKey {
            key_id: self.id.clone(),
            name: self.name.clone(),
            vaults: Some(self.vaults.clone()),
            ends_at: self.ends_at.clone(),
        }
    }
}

impl From<&Agent> for EntryKey {
    fn from(agent: &Agent) -> Self {
        Self {
            key_id: agent.key_id.to_string(),
            name: agent.key_name.clone(),
            vaults: None,
            ends_at: None,
        }
    }
}

impl Records {
    /// Who presents `key`, while it works and its person is here.
    fn agent_of(&self, key: &KeyOnFile, now: SystemTime) -> Option<Agent> {
        let person = self.person(&key.person_id)?;
        (!key.has_ended(now)).then(|| Agent {
            key_id: Arc::from(key.id.as_str()),
            key_name: key.name.clone(),
            person: person_ref(person),
        })
    }

    /// The level of a key that works at `now`, cut to `most`.
    pub(super) fn key_level(&self, key_id: &str, most: Level, now: SystemTime) -> Option<Level> {
        let key = self.keys.iter().find(|key| key.id == key_id)?;
        (!key.has_ended(now)).then(|| key.level.min(most))
    }

    /// What a key lets its agent do with this Vault at `now`: the lower of its
    /// level and what its person holds there, on a Vault it includes. A key
    /// manages nothing.
    pub(super) fn reach_of_key(
        &self,
        key_id: &str,
        vault_id: VaultId,
        most: Level,
        now: SystemTime,
    ) -> Reach {
        let level = self.key_level(key_id, most, now).and_then(|level| {
            let key = self.keys.iter().find(|key| key.id == key_id)?;
            let person_has = self.reach(&key.person_id, vault_id).level?;
            (key.vaults.includes(vault_id)).then(|| person_has.min(level))
        });
        Reach {
            level,
            manages: false,
        }
    }

    fn key_of(&self, person_id: &str, key_id: &str) -> Result<&KeyOnFile, Refused> {
        self.keys
            .iter()
            .find(|key| key.id == key_id && key.person_id == person_id)
            .ok_or(Refused::NoSuchKey)
    }

    /// The Vaults someone picked for a key, each once and each one its person
    /// reads. Any other gets the answer of one that does not exist.
    fn accept_picks(&self, vaults: KeyVaults, person_id: &str) -> Result<KeyVaults, Refused> {
        let KeyVaults::Picked(picked) = vaults else {
            return Ok(vaults);
        };
        if picked.is_empty() {
            return Err(Refused::Unusable {
                field: "vaults",
                message: "Pick at least one Vault.",
            });
        }
        let mut once = Vec::new();
        for vault_id in picked {
            if self.reach(person_id, vault_id).level.is_none() {
                return Err(Refused::NoVaultAccess(Denied::Unreachable));
            }
            if !once.contains(&vault_id) {
                once.push(vault_id);
            }
        }
        Ok(KeyVaults::Picked(once))
    }

    pub(super) fn listed_keys_of(&self, person_id: &str, now: SystemTime) -> Vec<ListedKey> {
        self.keys
            .iter()
            .filter(|key| key.person_id == person_id)
            .map(|key| ListedKey {
                id: key.id.clone(),
                person_id: key.person_id.clone(),
                name: key.name.clone(),
                level: key.level,
                vaults: self.shown_picks(&key.vaults, person_id),
                made_at: key.made_at.clone(),
                // Someone removed is still on file by name.
                made_by: key.made_by.as_deref().and_then(|id| {
                    let maker = self.people.iter().find(|person| person.id == id)?;
                    Some(maker.sign_in_name.clone())
                }),
                ends_at: key.ends_at.clone(),
                ended: key.has_ended(now),
                last_used_at: key.last_used_at.clone(),
            })
            .collect()
    }

    /// `vaults` without the ones the person does not read now, whose names they
    /// may not learn.
    pub(super) fn shown_picks(&self, vaults: &KeyVaults, person_id: &str) -> KeyVaults {
        match vaults {
            KeyVaults::Every => KeyVaults::Every,
            KeyVaults::Picked(picked) => KeyVaults::Picked(
                (picked.iter().copied())
                    .filter(|vault_id| self.reach(person_id, *vault_id).level.is_some())
                    .collect(),
            ),
        }
    }

    /// End every key of someone who is removed, and give those back.
    pub(super) fn end_keys_of(&mut self, person_id: &str) -> Vec<KeyOnFile> {
        let (ended, kept) = std::mem::take(&mut self.keys)
            .into_iter()
            .partition(|key| key.person_id == person_id);
        self.keys = kept;
        ended
    }

    /// Tell its person on their other devices, or on all of them when an admin
    /// did it. A second change to one key on one device takes the place of the
    /// first, so that many of them push nothing else out of the list.
    fn tell_of_key(
        &mut self,
        act: &Act<'_>,
        what: NoticeOf,
        key: &KeyOnFile,
    ) -> Result<(), Refused> {
        let own = act.actor.person().id == key.person_id;
        let on = if own {
            let (sign_in, _) = self.behind(act.actor, act.now)?;
            sign_in.known_as().to_string()
        } else {
            String::new()
        };
        let by = (!own).then(|| act.actor.person().sign_in_name.clone());
        // Where an admin was is not the person's to know.
        let from = if own {
            act.from.clone()
        } else {
            CameFrom::default()
        };
        let person = self
            .person_mut(&key.person_id)
            .ok_or(Refused::NoSuchPerson)?;
        person.notices.retain(|notice| {
            let same_key = notice.key.as_ref().is_some_and(|told| told.id == key.id);
            !(what == NoticeOf::KeyChanged && notice.what == what && same_key && notice.on == on)
        });
        person.tell(what, by, &on, &from, act.now)?;
        if let Some(notice) = person.notices.last_mut() {
            notice.key = Some(NoticedKey {
                id: key.id.clone(),
                name: key.name.clone(),
                level: key.level,
                vaults: key.vaults.clone(),
            });
        }
        Ok(())
    }

    pub(super) fn key_entry(&self, act: &Act<'_>, action: Action, key: &KeyOnFile) -> Entry {
        let own = act.actor.person().id == key.person_id;
        let person = self.people.iter().find(|each| each.id == key.person_id);
        Entry {
            person: person
                .filter(|_| !own)
                .map(|person| (&person_ref(person)).into()),
            key: Some(key.for_an_entry()),
            level: Some(key.level),
            ..act.own_entry(action)
        }
    }
}
