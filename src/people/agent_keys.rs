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
/// How far ahead an admin key ends at most: a year (ADR-59 decision 5), and a
/// day over for a year with a 29 February and for a browser whose clock is
/// ahead of the server's.
const ADMIN_KEY_LASTS: Duration = Duration::from_secs(366 * 24 * 60 * 60);
/// The moment of a key's last use is saved this often at most.
pub(super) const SAVE_KEY_USE_EVERY: Duration = Duration::from_secs(60);

/// Reads a field of a [`KeyChange`] that was sent as `null` apart from one that
/// was left out, for the doors that take one.
pub fn sent<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// The most a key lets its agent do, each including the one before it (ADR-59
/// decision 2).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum KeyLevel {
    Read,
    ReadWrite,
    /// An owner's work on the Vaults its person owns, and adding one.
    Manage,
    /// An admin's work, except on admins and on what protects the instance.
    Admin,
}

impl KeyLevel {
    /// As the web app says it.
    pub fn in_words(self) -> &'static str {
        match self {
            Self::Read => Level::Read.in_words(),
            Self::ReadWrite => Level::ReadWrite.in_words(),
            Self::Manage => "manage",
            Self::Admin => "admin",
        }
    }

    /// What it lets an agent do with the notes of a Vault.
    pub(super) fn on_notes(self) -> Level {
        match self {
            Self::Read => Level::Read,
            _ => Level::ReadWrite,
        }
    }
}

impl From<Level> for KeyLevel {
    fn from(level: Level) -> Self {
        match level {
            Level::Read => Self::Read,
            Level::ReadWrite => Self::ReadWrite,
        }
    }
}

/// An agent key as it is on file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyOnFile {
    pub id: String,
    /// Whom its agent acts for. `None` for the token of 2.x until somebody
    /// finished the setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    pub name: String,
    #[serde(flatten)]
    pub opened_by: OpenedBy,
    /// The most its agent does on any Vault.
    pub level: KeyLevel,
    pub vaults: KeyVaults,
    pub made_at: String,
    /// The ID of who made it, when that was somebody else. An agent of its
    /// person's own is not.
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
    Secret {
        fingerprint: String,
    },
    /// The MCP token this instance had on 2.x, by a slow fingerprint
    /// ([`super::token_from_2x`]).
    #[serde(rename = "token_from_2x")]
    TokenFrom2x {
        fingerprint: String,
    },
}

impl OpenedBy {
    pub(super) fn fingerprint(&self) -> &str {
        match self {
            Self::Secret { fingerprint } | Self::TokenFrom2x { fingerprint } => fingerprint,
        }
    }
}

/// Which Vaults a key reaches, of those its person does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// `None` when nobody can say whose agent it is.
    person: Option<PersonRef>,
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

    /// Whom it acts for. `None` for the token of 2.x, which every agent of
    /// that install had, also once the first admin has it among their keys.
    pub fn person(&self) -> Option<&PersonRef> {
        self.person.as_ref()
    }
}

/// What someone asks for in a new key.
pub struct NewKey {
    pub name: String,
    pub level: KeyLevel,
    pub vaults: KeyVaults,
    pub ends_at: Option<String>,
}

/// What changes about a key. What is `None` stays.
#[derive(Clone, Default)]
pub struct KeyChange {
    pub name: Option<String>,
    pub level: Option<KeyLevel>,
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

/// A key just made. The secret exists nowhere else.
pub struct MadeKey {
    pub id: String,
    pub secret: String,
}

/// A key as its person and the admins see it.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct ListedKey {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub level: KeyLevel,
    /// A picked Vault the person does not reach now is left out.
    pub vaults: KeyVaults,
    pub made_at: String,
    /// Who made it, by the name they have now, when that was neither its person
    /// nor an agent of theirs.
    pub made_by: Option<String>,
    pub ends_at: Option<String>,
    pub ended: bool,
    pub last_used_at: Option<String>,
    /// It is the token this instance had on 2.x, which can only be cancelled,
    /// end sooner, do less or reach less.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_2x: bool,
}

/// What a notice says about the key it is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticedKey {
    pub id: String,
    pub name: String,
    pub level: KeyLevel,
    pub vaults: KeyVaults,
    /// When it ends now. Only for the token of 2.x, whose notice is about that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
}

impl PeopleAccess {
    /// The agent that presented `secret`, while its key works. That counts as a
    /// use of the key. Any other secret is a wrong guess from `address`.
    pub async fn agent_behind(
        &self,
        secret: &str,
        address: Option<IpAddr>,
    ) -> Result<Agent, Refused> {
        if self.is_a_demo() {
            return Err(Refused::Demo);
        }
        let fingerprint = fingerprint::of_code(secret);
        let opens = |key: &KeyOnFile| match &key.opened_by {
            OpenedBy::Secret { fingerprint: known } => *known == fingerprint,
            OpenedBy::TokenFrom2x { .. } => false,
        };
        if let Some(agent) = self.agent_using(opens) {
            return Ok(agent);
        }
        if self.is_the_token_of_2x(secret, address).await? {
            return self
                .agent_using(KeyOnFile::is_the_token_of_2x)
                .ok_or_else(|| self.why_the_token_stopped());
        }
        let guesses = &self.inner.wrong_guesses;
        guesses.wrong_secret(Wrong::AgentKey, address, secret)?;
        Err(Refused::NoSuchKey)
    }

    /// Who presents the key that `opens`, while it works.
    fn agent_using(&self, opens: impl Fn(&KeyOnFile) -> bool) -> Option<Agent> {
        let now = self.inner.clock.now();
        let mut on_file = self.on_file();
        let records = on_file.records.as_mut()?;
        let place = records.keys.iter().position(opens)?;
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

    /// Its 30 days are over, or somebody cancelled it this very moment.
    fn why_the_token_stopped(&self) -> Refused {
        let on_file = self.on_file();
        let key = on_file.records.as_ref().and_then(Records::token_from_2x);
        let end = key.and_then(|key| read_time(key.ends_at.as_deref()?));
        end.map_or(Refused::NoSuchKey, Refused::TokenFrom2xEnded)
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
    /// for somebody else, and an admin key makes an ordinary one for its own
    /// admin or for a person who is no admin. `proof` is as in [`Self::prove`].
    pub async fn make_key(
        &self,
        by: impl Into<Doer>,
        person_id: String,
        asked: NewKey,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<MadeKey, Refused> {
        let by = by.into();
        self.require_keys_of(&by, &person_id)?;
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
            made_by: Some(by.named_person()?.id.clone()).filter(|id| *id != person_id),
            ends_at: self.accept_end(asked.ends_at)?,
            last_used_at: None,
            person_id: Some(person_id.clone()),
        };
        {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.accept_admin_key(&by, &key, self.inner.clock.now())?;
        }
        self.prove_by(&by, proof, caller.address).await?;
        self.change_keys(by, caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            records.may_change_keys_of(act.by, &person_id, act.now)?;
            records.accept_admin_key(act.by, &key, act.now)?;
            let person = records.person(&person_id).ok_or(Refused::NoSuchPerson)?;
            if !person.has_joined() {
                return Err(Refused::NotJoined);
            }
            let mut key = key;
            key.vaults = records.accept_picks(key.vaults, &person_id)?;
            records.keys.push(key.clone());
            records.tell_of_key(act, NoticeOf::KeyMade, &key)?;
            Ok(vec![records.key_entry(act, Action::KeyMade, &key)])
        })
        .await?;
        Ok(made)
    }

    /// Change a key of the person with this ID, one that has not ended. Who
    /// may is as for [`Self::make_key`]. `proof` is needed when it could do
    /// more afterwards.
    pub async fn change_key(
        &self,
        by: impl Into<Doer>,
        person_id: String,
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
        let by = by.into();
        self.require_keys_of(&by, &person_id)?;
        let gives_more = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let before = records.key_of(&person_id, &key_id)?;
            let key = before.changed_by(change.clone());
            if !before.has_ended(self.inner.clock.now()) {
                key.spares_admin_keys(&by)?;
                before.may_become(&key)?;
                records.accept_admin_key(&by, &key, self.inner.clock.now())?;
            }
            key.gives_more_than(before)
        };
        if gives_more {
            self.prove_by(&by, proof, caller.address).await?;
        }
        self.change_keys(by, caller, move |records, act| {
            records.may_change_keys_of(act.by, &person_id, act.now)?;
            let before = records.key_of(&person_id, &key_id)?.clone();
            before.spares_admin_keys(act.by)?;
            if before.has_ended(act.now) {
                return Err(Refused::KeyEnded);
            }
            let picks = change.vaults.is_some();
            let mut key = before.changed_by(change);
            before.may_become(&key)?;
            // Asked here again: it can have been narrowed meanwhile.
            if key.gives_more_than(&before) {
                records.proved_by(act.by, act.now)?;
            }
            if picks {
                key.vaults = records.accept_picks(key.vaults, &person_id)?;
            }
            records.accept_admin_key(act.by, &key, act.now)?;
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
    /// the list. Its own person and any admin do, and an admin key does as for
    /// [`Self::make_key`]. Nobody is asked for proof.
    pub async fn cancel_key(
        &self,
        by: impl Into<Doer>,
        person_id: String,
        key_id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.change_keys(by.into(), caller, move |records, act| {
            records.may_change_keys_of(act.by, &person_id, act.now)?;
            let key = records.key_of(&person_id, &key_id)?.clone();
            key.spares_admin_keys(act.by)?;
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

    /// [`Records::may_change_keys_of`], before anything is asked of them.
    fn require_keys_of(&self, by: &Doer, person_id: &str) -> Result<(), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.may_change_keys_of(by, person_id, self.inner.clock.now())
    }

    async fn change_keys(
        &self,
        by: Doer,
        caller: Caller,
        change: impl FnOnce(&mut Records, &Act<'_>) -> Result<Vec<Entry>, Refused> + Send + 'static,
    ) -> Result<(), Refused> {
        self.off_the_async_threads(move |people| {
            let from = caller.came_from();
            let act = Act {
                by: &by,
                from: &from,
                now: people.inner.clock.now(),
            };
            people.change(Unsaved::Undone, |records| {
                if let Doer::Person(actor) = &by {
                    records.behind(actor, act.now)?;
                }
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
    /// The key as `change` makes it. One raised to admin reaches every Vault.
    fn changed_by(&self, change: KeyChange) -> Self {
        let raised = change.level == Some(KeyLevel::Admin) && self.level != KeyLevel::Admin;
        let every = raised.then_some(KeyVaults::Every);
        Self {
            name: change.name.unwrap_or_else(|| self.name.clone()),
            level: change.level.unwrap_or(self.level),
            vaults: (change.vaults.or(every)).unwrap_or_else(|| self.vaults.clone()),
            ends_at: change.ends_at.unwrap_or_else(|| self.ends_at.clone()),
            ..self.clone()
        }
    }

    /// No agent makes, changes or cancels an admin key, also when that would
    /// only take away from it. Asked of a key as it is and as it would become.
    fn spares_admin_keys(&self, by: &Doer) -> Result<(), Refused> {
        match by {
            Doer::Agent { .. } if self.level == KeyLevel::Admin => Err(Refused::NotForAKey),
            _ => Ok(()),
        }
    }

    /// One whose end cannot be read has ended.
    pub(super) fn has_ended(&self, now: SystemTime) -> bool {
        self.ends_at
            .as_deref()
            .is_some_and(|end| read_time(end).is_none_or(|end| now >= end))
    }

    pub(super) fn is_of(&self, person_id: &str) -> bool {
        self.person_id.as_deref() == Some(person_id)
    }

    pub(super) fn for_a_notice(&self) -> NoticedKey {
        NoticedKey {
            id: self.id.clone(),
            name: self.name.clone(),
            level: self.level,
            vaults: self.vaults.clone(),
            ends_at: None,
        }
    }

    pub(super) fn for_an_entry(&self) -> EntryKey {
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
    pub(super) fn agent_of(&self, key: &KeyOnFile, now: SystemTime) -> Option<Agent> {
        let person = key.person_id.as_deref().and_then(|id| self.person(id));
        self.key_works(key, now).then(|| Agent {
            key_id: Arc::from(key.id.as_str()),
            key_name: key.name.clone(),
            person: person.filter(|_| !key.is_the_token_of_2x()).map(person_ref),
        })
    }

    /// Whether a key works at `now`: it did not end and its person is here. An
    /// admin key needs one who is an admin still, whatever a crash left on
    /// file.
    fn key_works(&self, key: &KeyOnFile, now: SystemTime) -> bool {
        let person_is_here = match &key.person_id {
            Some(id) => self
                .person(id)
                .is_some_and(|person| person.admin || key.level != KeyLevel::Admin),
            None => key.is_the_token_of_2x(),
        };
        person_is_here && !key.has_ended(now)
    }

    /// The level of a key that works at `now`, cut to `most`.
    pub(super) fn key_level(
        &self,
        key_id: &str,
        most: KeyLevel,
        now: SystemTime,
    ) -> Option<KeyLevel> {
        let key = self.keys.iter().find(|key| key.id == key_id)?;
        self.key_works(key, now).then(|| key.level.min(most))
    }

    /// What a key lets its agent do with this Vault at `now`: the lower of its
    /// level and what its person holds there, on a Vault it includes. At manage
    /// it manages the ones its person owns, also when that person is an admin,
    /// and at admin every one. While it is nobody's, the token of 2.x reaches
    /// every Vault as it did there.
    pub(super) fn reach_of_key(
        &self,
        key_id: &str,
        vault_id: VaultId,
        most: KeyLevel,
        now: SystemTime,
    ) -> Reach {
        let key = self.keys.iter().find(|key| key.id == key_id);
        let key = key.filter(|key| key.vaults.includes(vault_id));
        let Some((key, level)) = key.zip(self.key_level(key_id, most, now)) else {
            return Reach::default();
        };
        let Some(person_id) = &key.person_id else {
            return Reach {
                level: Some(level.on_notes()),
                manages: level >= KeyLevel::Manage,
            };
        };
        let person_has = self.reach(person_id, vault_id);
        Reach {
            level: person_has.level.map(|has| has.min(level.on_notes())),
            manages: match level {
                KeyLevel::Admin => person_has.manages,
                KeyLevel::Manage => self.owns(person_id, vault_id),
                KeyLevel::Read | KeyLevel::ReadWrite => false,
            },
        }
    }

    /// A Vault an agent added joins the ones its key reaches.
    pub(super) fn reach_added(&mut self, agent: &Agent, vault_id: VaultId) {
        let mut keys = self.keys.iter_mut();
        let key = keys.find(|key| key.id == **agent.key_id());
        if let Some(KeyVaults::Picked(picked)) = key.map(|key| &mut key.vaults)
            && !picked.contains(&vault_id)
        {
            picked.push(vault_id);
        }
    }

    /// Whether they may make, change or cancel a key of the person with this
    /// ID: that person, an admin, or an admin key when that is its own admin or
    /// no admin. A key of another admin would act as them.
    fn may_change_keys_of(
        &self,
        by: &Doer,
        person_id: &str,
        now: SystemTime,
    ) -> Result<(), Refused> {
        if by.in_person(person_id).is_some() {
            return Ok(());
        }
        self.admin_behind(by, now)?;
        if by.own_agent_of(person_id).is_some() {
            return Ok(());
        }
        self.spares_admins(by, person_id)
    }

    /// What an admin key has to be: made by a signed-in admin for themselves,
    /// for every Vault, and with an end. Any other key passes.
    fn accept_admin_key(&self, by: &Doer, key: &KeyOnFile, now: SystemTime) -> Result<(), Refused> {
        let unusable = |field, message| Err(Refused::Unusable { field, message });
        if key.level != KeyLevel::Admin {
            return Ok(());
        }
        key.spares_admin_keys(by)?;
        self.admin_behind(by, now)?;
        if by.owner_of(key).is_none() {
            return unusable(
                "level",
                "You can make an admin key only for an agent of your own.",
            );
        }
        if key.vaults != KeyVaults::Every {
            return unusable(
                "vaults",
                "An admin key always reaches every Vault you can reach.",
            );
        }
        let Some(end) = key.ends_at.as_deref().and_then(read_time) else {
            return unusable("ends_at", "An admin key needs an end date.");
        };
        if end > now + ADMIN_KEY_LASTS {
            return unusable("ends_at", "An admin key lasts a year at most.");
        }
        Ok(())
    }

    fn key_of(&self, person_id: &str, key_id: &str) -> Result<&KeyOnFile, Refused> {
        self.keys
            .iter()
            .find(|key| key.id == key_id && key.is_of(person_id))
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
            .filter(|key| key.is_of(person_id))
            .map(|key| ListedKey {
                id: key.id.clone(),
                person_id: person_id.to_string(),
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
                from_2x: key.is_the_token_of_2x(),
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
        self.end_keys(|key| key.is_of(person_id))
    }

    /// The same for the admin keys of someone who is no admin any more.
    pub(super) fn end_admin_keys_of(&mut self, person_id: &str) -> Vec<KeyOnFile> {
        self.end_keys(|key| key.is_of(person_id) && key.level == KeyLevel::Admin)
    }

    fn end_keys(&mut self, ends: impl Fn(&KeyOnFile) -> bool) -> Vec<KeyOnFile> {
        let (ended, kept) = std::mem::take(&mut self.keys).into_iter().partition(ends);
        self.keys = kept;
        ended
    }

    /// Tell its person on their other devices, or on all of them when an admin
    /// or an agent did it. A second change to one key on one device, or by one
    /// agent of theirs, takes the place of the first, so that many of them push
    /// nothing else out of the list.
    pub(super) fn tell_of_key(
        &mut self,
        act: &Act<'_>,
        what: NoticeOf,
        key: &KeyOnFile,
    ) -> Result<(), Refused> {
        let own = act.by.owner_of(key);
        let on = match own {
            Some(actor) => {
                let (sign_in, _) = self.behind(actor, act.now)?;
                sign_in.known_as().to_string()
            }
            None => String::new(),
        };
        let own = own.is_some();
        let by = if own {
            None
        } else {
            Some(act.by.named_person()?.sign_in_name.clone())
        };
        // Where an admin was is not the person's to know.
        let from = if own {
            act.from.clone()
        } else {
            CameFrom::default()
        };
        let person_id = key.person_id.as_deref().unwrap_or_default();
        // Only an agent of the person's own is named. Another admin's shows as
        // that admin.
        let by_agent = act.by.own_agent_of(person_id);
        let by_agent = by_agent.map(|agent| agent.key_name().to_string());
        let works = self.keys.iter().filter(|each| !each.has_ended(act.now));
        let works: Vec<String> = works.map(|each| each.id.clone()).collect();
        let person = self.person_mut(person_id).ok_or(Refused::NoSuchPerson)?;
        person.notices.retain(|notice| {
            let same_key = notice.key.as_ref().is_some_and(|told| told.id == key.id);
            let same_doer = notice.on == on && notice.by_agent == by_agent;
            !(what == NoticeOf::KeyChanged && notice.what == what && same_key && same_doer)
        });
        person.tell(what, by, &on, &from, act.now)?;
        if let Some(notice) = person.notices.last_mut() {
            notice.key = Some(key.for_a_notice());
            notice.by_agent = by_agent;
        }
        // However many keys somebody else makes and cancels, word about one
        // that still works stays.
        let can_go = |notice: &Notice| {
            let about = notice.key.as_ref().map(|key| &key.id);
            notice.counts_as() == NoticeKind::KeysByOthers
                && about.is_none_or(|id| !works.contains(id))
        };
        // Several can go at once: cancelling a key frees what was said of it
        // before, and so does an end date.
        let can_all_go = person.notices.iter().filter(|each| can_go(each)).count();
        let mut too_many = can_all_go.saturating_sub(NOTICES_KEPT);
        person.notices.retain(|notice| {
            let goes = too_many > 0 && can_go(notice);
            too_many -= usize::from(goes);
            !goes
        });
        Ok(())
    }

    pub(super) fn key_entry(&self, act: &Act<'_>, action: Action, key: &KeyOnFile) -> Entry {
        let own = act.by.owner_of(key).is_some();
        let person = self.people.iter().find(|each| key.is_of(&each.id));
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
