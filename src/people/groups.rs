//! The groups of an instance: named lists of people that admins keep and a
//! Vault can be shared with (ADR-58, ADR-61).
//!
//! What a group opens is a grant on the Vault (`vault_access`), which names the
//! group by its ID. So a rename changes no grant, and somebody taken out of a
//! group loses what only it gave them at their next request.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::activity::EntryGroup;
use super::*;

/// The longest name of a group, in characters. It stands at the top of a row
/// in the table of who can open what.
const NAME_MAX_CHARS: usize = 60;

/// A group as it is on file. It can be empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupOnFile {
    pub id: String,
    pub name: String,
    pub made_at: String,
    /// The IDs of the people in it, in the order of the list of people.
    pub people: Vec<String>,
}

/// A group as everyone here sees it.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListedGroup {
    pub id: String,
    pub name: String,
    /// The IDs of the people in it.
    pub people: Vec<String>,
}

/// A group just added.
pub struct AddedGroup {
    pub id: String,
    pub name: String,
}

impl PeopleAccess {
    /// Add a group with these people in it, or with nobody yet.
    pub async fn add_group(
        &self,
        by: impl Into<Doer>,
        name: String,
        people: Vec<String>,
        caller: Caller,
    ) -> Result<AddedGroup, Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let name = records.free_group_name(&name, None)?;
            let id = new_id()?;
            records.groups.push(GroupOnFile {
                id: id.clone(),
                name: name.clone(),
                made_at: written_time(act.now),
                people: Vec::new(),
            });
            let mut entries = vec![act.group_entry(Action::GroupAdded, records.group(&id)?, None)];
            for person_id in people {
                entries.extend(records.put_in_group(&id, &person_id, act)?);
            }
            Ok((AddedGroup { id, name }, entries))
        })
        .await
    }

    /// Call a group something else. Its people and its Vaults stay.
    pub async fn rename_group(
        &self,
        by: impl Into<Doer>,
        id: String,
        name: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            records.group(&id)?;
            let new_name = records.free_group_name(&name, Some(&id))?;
            let group = records.group_mut(&id)?;
            if group.name == new_name {
                return Ok(((), Vec::new()));
            }
            let mut entry = act.group_entry(Action::GroupRenamed, group, None);
            entry.new_name = Some(new_name.clone());
            group.name = new_name;
            Ok(((), vec![entry]))
        })
        .await
    }

    /// Remove a group, and with it every grant it holds. Nobody gets one of
    /// their own in its place. `vaults` are the ones the instance lists, for
    /// the names of those it opened.
    pub async fn remove_group(
        &self,
        by: impl Into<Doer>,
        id: String,
        vaults: Vec<NamedVault>,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let group = records.group(&id)?.clone();
            let ended = records.end_grants_of(&Holder::Group(id));
            records.groups.retain(|other| other.id != group.id);
            let removed = act.group_entry(Action::GroupRemoved, &group, None);
            let ended = ended.into_iter().map(|(vault_id, level)| Entry {
                vault: Some((&named_in(&vaults, vault_id)).into()),
                earlier_level: Some(level.into()),
                ..act.group_entry(Action::VaultSharingStopped, &group, None)
            });
            Ok(((), std::iter::once(removed).chain(ended).collect()))
        })
        .await
    }

    /// Put someone in a group. They reach what it opens from now on. Someone
    /// who is in it already stays.
    pub async fn put_in_group(
        &self,
        by: impl Into<Doer>,
        id: String,
        person_id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let entry = records.put_in_group(&id, &person_id, act)?;
            Ok(((), entry.into_iter().collect()))
        })
        .await
    }

    /// Take someone out of a group. What only it gave them ends here and now.
    pub async fn take_out_of_group(
        &self,
        by: impl Into<Doer>,
        id: String,
        person_id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        self.as_admin(by.into(), &caller, move |records, act| {
            let person = records.person(&person_id).ok_or(Refused::NoSuchPerson)?;
            let person = person_ref(person);
            let group = records.group_mut(&id)?;
            Ok(((), group.take_out(&person, act).into_iter().collect()))
        })
        .await
    }
}

impl Act<'_> {
    /// The entry for doing `action` to a group, by the name it has now.
    pub(super) fn group_entry(
        &self,
        action: Action,
        group: &GroupOnFile,
        person: Option<&PersonRef>,
    ) -> Entry {
        Entry {
            group: Some(group.into()),
            person: person.map(Into::into),
            ..self.own_entry(action)
        }
    }
}

impl GroupOnFile {
    /// The entry for it, or none for someone who is not in the group.
    fn take_out(&mut self, person: &PersonRef, act: &Act<'_>) -> Option<Entry> {
        let place = self.people.iter().position(|each| *each == person.id)?;
        self.people.remove(place);
        Some(act.group_entry(Action::PersonTakenOutOfGroup, self, Some(person)))
    }
}

impl From<&GroupOnFile> for EntryGroup {
    fn from(group: &GroupOnFile) -> Self {
        Self {
            group_id: group.id.clone(),
            name: group.name.clone(),
        }
    }
}

impl Records {
    pub(super) fn group(&self, id: &str) -> Result<&GroupOnFile, Refused> {
        let mut groups = self.groups.iter();
        groups
            .find(|group| group.id == id)
            .ok_or(Refused::NoSuchGroup)
    }

    fn group_mut(&mut self, id: &str) -> Result<&mut GroupOnFile, Refused> {
        let mut groups = self.groups.iter_mut();
        groups
            .find(|group| group.id == id)
            .ok_or(Refused::NoSuchGroup)
    }

    /// The entry for it, or none for someone who is in the group already.
    pub(super) fn put_in_group(
        &mut self,
        id: &str,
        person_id: &str,
        act: &Act<'_>,
    ) -> Result<Option<Entry>, Refused> {
        let person = person_ref(self.person(person_id).ok_or(Refused::NoSuchPerson)?);
        let already = &self.group(id)?.people;
        if already.contains(&person.id) {
            return Ok(None);
        }
        // In the order of the list, so taking someone out and putting them
        // back changes nothing.
        let everyone = self.people.iter().map(|each| &each.id);
        let people = everyone
            .filter(|each| **each == person.id || already.contains(each))
            .cloned()
            .collect();
        let group = self.group_mut(id)?;
        group.people = people;
        Ok(Some(act.group_entry(
            Action::PersonPutInGroup,
            group,
            Some(&person),
        )))
    }

    /// The entries for it, one per group they were in.
    pub(super) fn take_out_of_every_group(
        &mut self,
        person: &PersonRef,
        act: &Act<'_>,
    ) -> Vec<Entry> {
        let groups = self.groups.iter_mut();
        groups
            .filter_map(|group| group.take_out(person, act))
            .collect()
    }

    /// Everyone sees every group and who is in it.
    pub(super) fn listed_groups(&self) -> Vec<ListedGroup> {
        let groups = self.groups.iter();
        groups
            .map(|group| ListedGroup {
                id: group.id.clone(),
                name: group.name.clone(),
                people: group.people.clone(),
            })
            .collect()
    }

    /// `raw` as a name for the group with this `id`, or for a new one. No two
    /// groups have the same.
    fn free_group_name(&self, raw: &str, id: Option<&str>) -> Result<String, Refused> {
        let name = accept_group_name(raw).map_err(|message| Refused::Unusable {
            field: "name",
            message,
        })?;
        let key = sign_in_name::key(&name);
        let taken = self
            .groups
            .iter()
            .any(|group| Some(group.id.as_str()) != id && sign_in_name::key(&group.name) == key);
        if taken {
            return Err(Refused::GroupNameTaken(name));
        }
        Ok(name)
    }
}

/// `raw` as it is kept: on one line, one space between two words, its accents
/// in one encoding.
fn accept_group_name(raw: &str) -> Result<String, &'static str> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    let name: String = words.join(" ").nfc().collect();
    if name.is_empty() {
        return Err("Type a name.");
    }
    if name.chars().count() > NAME_MAX_CHARS {
        return Err("A group's name has at most 60 characters.");
    }
    if name.chars().any(|character| {
        character.is_control() || crate::instance_state::is_invisible_format(character)
    }) {
        return Err("A group's name cannot hold an invisible character.");
    }
    Ok(name)
}
