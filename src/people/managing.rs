//! What an admin does to the people of an instance: add, rename, make an
//! admin, remove. And the list of who is here and in which groups, which
//! everyone signed in reads.
//!
//! Each change checks in the same step that makes it that whoever asks is an
//! admin by then, or an agent with an admin key, with
//! [`Records::admin_behind`]. That the last admin stays one
//! is not checked here: [`PeopleAccess::change`] refuses any change that would
//! leave the instance without.

use std::time::SystemTime;

use serde::Serialize;

use super::demo_person::PickedAt;
use super::groups::ListedGroup;
use super::tie::ListedTie;
use super::vault_access::VaultAccess;
use super::*;

/// The people and the groups of an instance, each in the order they were
/// added.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct PeopleList {
    pub people: Vec<ListedPerson>,
    pub groups: Vec<ListedGroup>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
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
    /// Their account at an outside sign-in service, for admins only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tie: Option<ListedTie>,
    /// An admin excused them from a code. For admins only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub code_optional: bool,
    /// Their agent keys, for admins only and never with a secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_keys: Option<Vec<ListedKey>>,
    /// Visitors look around as them while this Hatchdoor is a public demo. No
    /// agent key removes them. For admins only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo_person: Option<PickedAt>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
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
    /// Who is on this instance, as whoever asks may see it.
    pub async fn list(&self, by: impl Into<Doer>) -> Result<PeopleList, Refused> {
        let by = by.into();
        self.off_the_async_threads(move |people| people.listed_for(&by))
            .await?
    }

    fn listed_for(&self, by: &Doer) -> Result<PeopleList, Refused> {
        // Before anything is held: this one reads a file.
        let reset_link_of = self.unused_reset_links();
        let now = self.inner.clock.now();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        // An agent lists them to share a Vault, which takes a key at manage.
        records.key_has(by, KeyLevel::Manage, now)?;
        if let Doer::Person(actor) = by {
            records.person_behind(actor, now)?;
        }
        let reader = by.person().map(|person| &person.id);
        let is_admin = records.admin_behind(by, now).is_ok();
        let listed = |person: &Person| ListedPerson {
            id: person.id.clone(),
            sign_in_name: person.sign_in_name.clone(),
            admin: person.admin,
            you: Some(&person.id) == reader,
            invite: person.invite.as_ref().map(|invite| ListedInvite {
                ends_at: invite.ends_at.clone(),
                ran_out: !invite.is_live(now),
            }),
            reset_link: is_admin.then(|| reset_link_of(person)).flatten(),
            signs_in_with: is_admin.then(|| person.signs_in_with()),
            tie: is_admin.then(|| records.listed_tie_of(person)).flatten(),
            code_optional: is_admin && !records.rules.needs_code(person),
            agent_keys: is_admin.then(|| records.listed_keys_of(&person.id, now)),
            demo_person: is_admin.then(|| records.picked_at(&person.id)).flatten(),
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
        by: impl Into<Doer>,
        sign_in_name: String,
        groups: Vec<String>,
        caller: Caller,
    ) -> Result<Added, Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let sign_in_name = records.free_name(&sign_in_name, None)?;
            let (invite, link) = invite::fresh(act.by.named_person()?, act.now)?;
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
        by: impl Into<Doer>,
        id: String,
        caller: Caller,
    ) -> Result<OneTimeLink, Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.has_joined() {
                return Err(Refused::AlreadyJoined);
            }
            let (invite, link) = invite::fresh(act.by.named_person()?, act.now)?;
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
        by: impl Into<Doer>,
        id: String,
        sign_in_name: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            records.person(&id).ok_or(Refused::NoSuchPerson)?;
            records.spares_admins(act.by, &id)?;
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
    /// Their admin keys end with it, and an unused reset link when they get it,
    /// and so do the sign-ins they made without a code.
    /// `proof` is as in [`Self::prove`]. No agent
    /// does this, so it takes a signed-in [`Actor`].
    pub async fn set_admin(
        &self,
        actor: &Actor,
        id: String,
        admin: bool,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        self.require_admin(&by)?;
        self.prove_by(&by, proof, caller.address).await?;
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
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
            let mut entry = act.entry(action, person);
            if admin {
                // Nobody hears of what happened before they were one.
                person.saw_security_at = Some(written_time(act.now));
            }
            let mut entries = Vec::new();
            // An agent may hold a link it made for them, and none may help an
            // admin back in.
            if admin && person.end_admins_link(act.now) {
                entries.push(act.entry(Action::ResetLinkCancelled, person));
            }
            if admin {
                // An admin always gives the second step. Whoever got in without
                // one adds an app at their next sign-in.
                entry.signed_out = records.sign_out(&id, |each| !each.second_step);
            }
            entries.insert(0, entry);
            if !admin {
                for key in records.end_admin_keys_of(&id) {
                    records.tell_of_key(act, NoticeOf::KeyCancelled, &key)?;
                    entries.push(records.key_entry(act, Action::KeyCancelled, &key));
                }
            }
            Ok(((), entries))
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
    /// the names of those they lose. A public demo is left with nobody picked
    /// when it was them.
    pub async fn remove_person(
        &self,
        by: impl Into<Doer>,
        id: String,
        proof: Option<String>,
        vaults: Vec<NamedVault>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = by.into();
        self.require_admin_for(&by, &id)?;
        if self.is_admin(&id) {
            self.prove_by(&by, proof, caller.address).await?;
        }
        self.as_admin(by, &caller, move |records, act| {
            // Asked here again: they can have become one meanwhile.
            if records.person(&id).ok_or(Refused::NoSuchPerson)?.admin {
                records.spares_admins(act.by, &id)?;
                records.proved_by(act.by, act.now)?;
            }
            records.spares_demo_person(act.by, &id)?;
            let unpicked = records.unpick_removed(&id, act);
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
                    earlier_level: Some(level.into()),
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
                    .chain(unpicked)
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
        let actor = self.admin_in_person(access)?;
        self.prove(actor, proof, access.came_from_address()).await
    }

    /// The admin behind `access`, when it is them and no agent of theirs.
    pub fn admin_in_person<'a>(&self, access: &'a VaultAccess) -> Result<&'a Actor, Refused> {
        match access.doer()? {
            Doer::Person(actor) => self.require_admin(&actor.into()).map(|()| actor),
            Doer::Agent { .. } => Err(Refused::NotForAKey),
        }
    }

    /// Make `change` as an admin, off the async threads.
    pub(super) async fn as_admin<T: Send + 'static>(
        &self,
        by: Doer,
        caller: &Caller,
        change: impl FnOnce(&mut Records, &Act<'_>) -> Result<(T, Vec<Entry>), Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        let from = caller.came_from();
        self.off_the_async_threads(move |people| {
            let mut made = None;
            people.change(Unsaved::Undone, |records| {
                let act = Act {
                    by: &by,
                    from: &from,
                    now: people.inner.clock.now(),
                };
                records.admin_behind(&by, act.now)?;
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
    pub(super) by: &'a Doer,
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
        self.by.entry(action, self.from, self.now)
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
        let ways = self.ways_in.iter().filter_map(|way| match way {
            WayIn::Password { .. } => Some(PASSWORD),
            // It has a field of its own.
            WayIn::Tie(_) => None,
        });
        ways.chain(self.authenticator.as_ref().map(|_| "authenticator"))
            .collect()
    }
}

impl Records {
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
