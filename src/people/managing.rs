//! What an admin does to the people of an instance: add, rename, make an
//! admin, remove. And the list of who is here and in which groups, which
//! everyone signed in reads.
//!
//! Each change checks in the same step that makes it that whoever asks is an
//! admin by then, with [`Records::admin_behind`]. That the last admin stays one
//! is not checked here: [`PeopleAccess::change`] refuses any change that would
//! leave the instance without.

use std::time::SystemTime;

use serde::Serialize;

use super::groups::ListedGroup;
use super::vault_access::VaultAccess;
use super::*;

/// The people and the groups of an instance, each in the order they were
/// added.
#[derive(Debug, Serialize)]
pub struct PeopleList {
    pub people: Vec<ListedPerson>,
    pub groups: Vec<ListedGroup>,
}

#[derive(Debug, Serialize)]
pub struct ListedPerson {
    pub id: String,
    pub sign_in_name: String,
    pub admin: bool,
    /// Whether it is whoever asked.
    pub you: bool,
    /// The link they have not joined with yet. `None` for everyone who did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite: Option<ListedInvite>,
    /// The unused reset link they have, for admins only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_link: Option<ListedReset>,
    /// For admins only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signs_in_with: Option<Vec<&'static str>>,
    /// Their agent keys, for admins only and never with a secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_keys: Option<Vec<ListedKey>>,
}

#[derive(Debug, Serialize)]
pub struct ListedInvite {
    pub ends_at: String,
    pub ran_out: bool,
}

/// Someone just added, with the link that lets them join.
pub struct Added {
    pub id: String,
    pub sign_in_name: String,
    pub invite: OneTimeLink,
}

impl PeopleAccess {
    /// Who is on this instance, as whoever `actor` is may see it.
    pub async fn list(&self, actor: &Actor) -> Result<PeopleList, Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| people.listed_for(&actor))
            .await?
    }

    fn listed_for(&self, actor: &Actor) -> Result<PeopleList, Refused> {
        // Before anything is held: this one reads a file.
        let reset_link_of = self.unused_reset_links();
        let now = self.inner.clock.now();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let (_, reader) = records.behind(actor, now)?;
        let listed = |person: &Person| ListedPerson {
            id: person.id.clone(),
            sign_in_name: person.sign_in_name.clone(),
            admin: person.admin,
            you: person.id == reader.id,
            invite: person.invite.as_ref().map(|invite| ListedInvite {
                ends_at: invite.ends_at.clone(),
                ran_out: !invite.is_live(now),
            }),
            reset_link: reader.admin.then(|| reset_link_of(person)).flatten(),
            signs_in_with: reader.admin.then(|| person.signs_in_with()),
            agent_keys: (reader.admin).then(|| records.listed_keys_of(&person.id, now)),
        };
        Ok(PeopleList {
            people: records
                .people
                .iter()
                .filter(|person| person.is_here())
                .map(listed)
                .collect(),
            groups: records.listed_groups(),
        })
    }

    /// Add someone under `sign_in_name`, who joins with the link this gives.
    /// They are in the groups with these IDs from the start.
    pub async fn add_person(
        &self,
        actor: &Actor,
        sign_in_name: String,
        groups: Vec<String>,
        caller: Caller,
    ) -> Result<Added, Refused> {
        self.as_admin(actor, &caller, move |records, act| {
            let sign_in_name = records.free_name(&sign_in_name, None)?;
            let (invite, link) = invite::fresh(act.actor, act.now)?;
            let person = Person {
                invite: Some(invite),
                ..Person::new(new_id()?, sign_in_name.clone(), act.now)
            };
            let id = person.id.clone();
            let mut entries = vec![act.entry(Action::PersonAdded, &person)];
            records.people.push(person);
            for group_id in groups {
                entries.extend(records.put_in_group(&group_id, &id, act)?);
            }
            Ok((
                Added {
                    id,
                    sign_in_name,
                    invite: link,
                },
                entries,
            ))
        })
        .await
    }

    /// Make a new invite link for someone who has not joined yet. The one
    /// before it stops working.
    pub async fn invite_again(
        &self,
        actor: &Actor,
        id: String,
        caller: Caller,
    ) -> Result<OneTimeLink, Refused> {
        self.as_admin(actor, &caller, move |records, act| {
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.has_joined() {
                return Err(Refused::AlreadyJoined);
            }
            let (invite, link) = invite::fresh(act.actor, act.now)?;
            person.invite = Some(invite);
            let entry = act.entry(Action::InviteMadeAgain, person);
            Ok((link, vec![entry]))
        })
        .await
    }

    /// Let someone sign in under another name from now on. Nobody else gets
    /// the one they had, also when they never signed in with it.
    pub async fn rename(
        &self,
        actor: &Actor,
        id: String,
        sign_in_name: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(actor, &caller, move |records, act| {
            records.person(&id).ok_or(Refused::NoSuchPerson)?;
            let new_name = records.free_name(&sign_in_name, Some(&id))?;
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.sign_in_name == new_name {
                return Ok(((), Vec::new()));
            }
            let mut entry = act.entry(Action::PersonRenamed, person);
            entry.new_name = Some(new_name.clone());
            let old_name = std::mem::replace(&mut person.sign_in_name, new_name);
            let current = sign_in_name::key(&person.sign_in_name);
            person.earlier_names.push(old_name);
            // Only the names that are not theirs now, each in one spelling.
            let mut seen = vec![current];
            person.earlier_names.retain(|earlier| {
                let key = sign_in_name::key(earlier);
                let is_new = !seen.contains(&key);
                seen.push(key);
                is_new
            });
            Ok(((), vec![entry]))
        })
        .await
    }

    /// Give someone the admin role or take it away, their own included.
    /// `proof` is as in [`Self::prove`].
    pub async fn set_admin(
        &self,
        actor: &Actor,
        id: String,
        admin: bool,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.require_admin(actor)?;
        self.prove(actor, proof).await?;
        self.as_admin(actor, &caller, move |records, act| {
            records.proved(act.actor, act.now)?;
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.admin == admin {
                return Ok(((), Vec::new()));
            }
            // Or the last admin who can sign in could step down.
            if !person.has_joined() {
                return Err(Refused::NotJoined);
            }
            person.admin = admin;
            let action = if admin {
                Action::AdminMade
            } else {
                Action::AdminUnmade
            };
            Ok(((), vec![act.entry(action, person)]))
        })
        .await
    }

    /// Remove someone: their sign-ins, their agent keys and their way in end
    /// here and now. Their names stay on file, so that nobody else gets them.
    /// They leave every group, and what was shared with them ends. Someone who
    /// never joined leaves nothing behind, and their name is free again.
    ///
    /// Removing an admin unmakes one, so it asks for `proof` as
    /// [`Self::set_admin`] does. `vaults` are the ones the instance lists, for
    /// the names of those they lose.
    pub async fn remove_person(
        &self,
        actor: &Actor,
        id: String,
        proof: Option<String>,
        vaults: Vec<NamedVault>,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.require_admin(actor)?;
        if self.is_admin(&id) {
            self.prove(actor, proof).await?;
        }
        self.as_admin(actor, &caller, move |records, act| {
            // Asked here again: they can have become one meanwhile.
            if records.person(&id).ok_or(Refused::NoSuchPerson)?.admin {
                records.proved(act.actor, act.now)?;
            }
            let ended = records.take_out_of_every_vault(&id);
            let keys = records.end_keys_of(&id);
            let keys: Vec<Entry> = (keys.iter())
                .map(|key| records.key_entry(act, Action::KeyCancelled, key))
                .collect();
            let person = person_ref(records.person(&id).ok_or(Refused::NoSuchPerson)?);
            let left = records.take_out_of_every_group(&person, act);
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            let mut entry = act.entry(Action::PersonRemoved, person);
            let ended = ended.into_iter().map(|(vault_id, level)| {
                let vault = named_in(&vaults, vault_id);
                Entry {
                    vault: Some((&vault).into()),
                    earlier_level: Some(level),
                    ..act.entry(Action::VaultSharingStopped, person)
                }
            });
            let ended: Vec<Entry> = ended.collect();
            if person.has_joined() {
                person.removed_at = Some(written_time(act.now));
                person.ways_in.clear();
                person.reset_link = None;
                person.use_authenticator(None);
                person.devices.clear();
                person.notices.clear();
            } else {
                records.people.retain(|person| person.id != id);
            }
            entry.signed_out = records.sign_out(&id, |_| true);
            Ok((
                (),
                std::iter::once(entry)
                    .chain(left)
                    .chain(ended)
                    .chain(keys)
                    .collect(),
            ))
        })
        .await
    }

    fn is_admin(&self, id: &str) -> bool {
        let on_file = self.on_file();
        let person = on_file.records.as_ref().and_then(|each| each.person(id));
        person.is_some_and(|person| person.admin)
    }

    /// For a change an admin makes only after proving that it is them.
    /// An agent never can (ADR-59 decision 7).
    pub async fn prove_admin(
        &self,
        access: &VaultAccess,
        proof: Option<String>,
    ) -> Result<(), Refused> {
        let actor = access.person().ok_or(Refused::NotAnAdmin)?;
        self.require_admin(actor)?;
        self.prove(actor, proof).await
    }

    /// Before anything is asked of someone who may not make the change at
    /// all. The change itself asks again.
    pub(super) fn require_admin(&self, actor: &Actor) -> Result<(), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(actor, self.inner.clock.now())
    }

    /// Make `change` as an admin, off the async threads.
    pub(super) async fn as_admin<T: Send + 'static>(
        &self,
        actor: &Actor,
        caller: &Caller,
        change: impl FnOnce(&mut Records, &Act<'_>) -> Result<(T, Vec<Entry>), Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        let actor = actor.clone();
        let from = caller.came_from();
        self.off_the_async_threads(move |people| {
            let mut made = None;
            people.change(Unsaved::Undone, |records| {
                let act = Act {
                    actor: &actor,
                    from: &from,
                    now: people.inner.clock.now(),
                };
                records.admin_behind(&actor, act.now)?;
                let (answer, entries) = change(records, &act)?;
                made = Some(answer);
                Ok(entries)
            })?;
            made.ok_or_else(|| Refused::Failed("a change gave no answer".to_string()))
        })
        .await?
    }
}

/// Who makes a change, from where and when.
pub(super) struct Act<'a> {
    pub(super) actor: &'a Actor,
    pub(super) from: &'a CameFrom,
    pub(super) now: SystemTime,
}

impl Act<'_> {
    /// The entry for doing `action` to `person`, by the name they have now.
    pub(super) fn entry(&self, action: Action, person: &Person) -> Entry {
        Entry {
            person: Some((&person_ref(person)).into()),
            ..self.own_entry(action)
        }
    }

    /// The entry for something they did to themselves.
    pub(super) fn own_entry(&self, action: Action) -> Entry {
        entry(action, self.actor, self.from, self.now)
    }

    /// That entry for a sign-in with nothing else to tell.
    pub(super) fn only(&self, action: Action) -> Along {
        Along {
            entries: vec![self.own_entry(action)],
            news: Vec::new(),
        }
    }
}

impl Person {
    /// The ways in, and the second step.
    fn signs_in_with(&self) -> Vec<&'static str> {
        let ways = self.ways_in.iter().map(|WayIn::Password { .. }| PASSWORD);
        ways.chain(self.authenticator.as_ref().map(|_| "authenticator"))
            .collect()
    }
}

impl Records {
    /// Whether the person of `actor` is an admin at this moment. The request
    /// can have come in before the role was taken from them.
    pub(super) fn admin_behind(&self, actor: &Actor, now: SystemTime) -> Result<(), Refused> {
        let (_, person) = self.behind(actor, now)?;
        person.admin.then_some(()).ok_or(Refused::NotAnAdmin)
    }

    /// `raw` as a sign-in name, for the person with this `id` or for someone
    /// new. A name that was ever used belongs to one person for good (ADR-60
    /// decision 4).
    fn free_name(&self, raw: &str, id: Option<&str>) -> Result<String, Refused> {
        let name = accept_name(raw)?;
        let key = sign_in_name::key(&name);
        let is_it = |other: &str| sign_in_name::key(other) == key;
        let others = || {
            self.people
                .iter()
                .filter(|person| Some(person.id.as_str()) != id)
        };
        if others().any(|other| other.is_here() && is_it(&other.sign_in_name)) {
            return Err(Refused::NameTaken(name));
        }
        if others().any(|other| {
            is_it(&other.sign_in_name) || other.earlier_names.iter().any(|earlier| is_it(earlier))
        }) {
            return Err(Refused::NameUsedBefore(name));
        }
        Ok(name)
    }
}
