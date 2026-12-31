//! Who reads what of the activity record (ADR-62 decision 9): an admin all of
//! it, an owner what is about their own Vaults, a person what is about
//! themselves. Nobody learns from it that a Vault they do not reach exists.
//!
//! No screen and no agent tool asks yet.

use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::vault_registry::VaultId;

/// Which entries somebody asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Circle {
    /// All of them, for an admin.
    Everything,
    /// Those about a Vault they own now.
    OwnVaults,
    /// Those about themselves.
    Themselves,
}

/// What of a written entry decides who reads it.
#[derive(Deserialize)]
struct About {
    /// `None` for one that a later version added.
    #[serde(default, deserialize_with = "known_action")]
    action: Option<Action>,
    actor: Option<Someone>,
    person: Option<Someone>,
    vault: Option<AboutVault>,
}

#[derive(Deserialize)]
struct Someone {
    /// The server is an actor without one.
    person_id: Option<String>,
}

#[derive(Deserialize)]
struct AboutVault {
    vault_id: VaultId,
}

fn known_action<'de, D: serde::Deserializer<'de>>(action: D) -> Result<Option<Action>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(action)?).ok())
}

impl PeopleAccess {
    /// The entries of the activity record in this circle, oldest first, each as
    /// it was written. `actor` is always a person: no agent reads it.
    ///
    /// Outside [`Circle::Everything`] an entry somebody else made leaves out
    /// where they were, and a key's entry the Vaults the reader does not see.
    pub async fn activity(&self, actor: &Actor, circle: Circle) -> Result<Vec<Value>, Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let written = match &people.inner.state_dir {
                Some(state_dir) => activity::read(state_dir).map_err(Refused::Failed)?,
                None => Vec::new(),
            };
            // Asked after reading, so that somebody who lost a Vault meanwhile
            // is not told of it. A copy, because every request waits for what
            // is on file and the record is long.
            let records = people.on_file().records.clone().ok_or(Refused::Damaged)?;
            let (_, reader) = records.behind(&actor, people.inner.clock.now())?;
            if circle == Circle::Everything && !reader.admin {
                return Err(Refused::NotAnAdmin);
            }
            let entries = written.into_iter();
            Ok(entries
                .filter_map(|entry| records.shown_entry(entry, &reader.id, circle))
                .collect())
        })
        .await?
    }
}

impl Records {
    /// `entry` as this person reads it in `circle`, or `None` when it is not
    /// theirs to read.
    fn shown_entry(&self, mut entry: Value, reader: &str, circle: Circle) -> Option<Value> {
        // An admin reads one that cannot be placed too.
        let about = match About::deserialize(&entry) {
            Ok(about) => about,
            Err(_) => return (circle == Circle::Everything).then_some(entry),
        };
        let vault = about.vault.map(|vault| vault.vault_id);
        let is_reader = |someone: &Option<Someone>| {
            let id = someone.as_ref().and_then(|who| who.person_id.as_deref());
            id == Some(reader)
        };
        let did_it = is_reader(&about.actor);
        let theirs = match circle {
            Circle::Everything => return Some(entry),
            Circle::OwnVaults => self.owns(reader, vault?),
            Circle::Themselves => {
                let done_to_themselves = about.action.is_some_and(is_done_to_oneself);
                let about_them = is_reader(&about.person)
                    || (about.person.is_none() && did_it && done_to_themselves);
                about_them && vault.is_none_or(|id| self.reach(reader, id).sees())
            }
        };
        if !theirs {
            return None;
        }
        let someone_else = about.actor.is_some_and(|actor| actor.person_id.is_some()) && !did_it;
        if someone_else && let Some(entry) = entry.as_object_mut() {
            entry.remove("address");
            entry.remove("device");
        }
        if let Some(Value::Array(picked)) = entry.pointer_mut("/key/vaults/picked") {
            picked.retain(|id| {
                let id = VaultId::deserialize(id);
                id.is_ok_and(|id| self.reach(reader, id).sees())
            });
        }
        Some(entry)
    }
}

/// Whether somebody does this to themselves when the entry names nobody else:
/// their own sign-in, ways in, agent keys and access.
fn is_done_to_oneself(action: Action) -> bool {
    match action {
        Action::SetupFinished
        | Action::SignedIn
        | Action::AuthenticatorAdded
        | Action::AuthenticatorReplaced
        | Action::CodeGivenUp
        | Action::PasswordChanged
        | Action::PasswordAdded
        | Action::PasswordRemoved
        | Action::SignInsEnded
        | Action::InviteUsed
        | Action::ResetLinkUsed
        | Action::VaultLeft
        | Action::TieMade
        | Action::TieRemoved
        | Action::KeyMade
        | Action::KeyChanged
        | Action::KeyCancelled
        | Action::KeyCleared => true,
        Action::PersonAdded
        | Action::InviteMadeAgain
        | Action::PersonRenamed
        | Action::AdminMade
        | Action::AdminUnmade
        | Action::PersonRemoved
        | Action::GroupAdded
        | Action::GroupRenamed
        | Action::GroupRemoved
        | Action::PersonPutInGroup
        | Action::PersonTakenOutOfGroup
        | Action::ResetLinkMade
        | Action::ResetLinkCancelled
        | Action::AuthenticatorRemoved
        | Action::PersonSignedOut
        | Action::VaultAdded
        | Action::VaultRenamed
        | Action::VaultSettingsChanged
        | Action::VaultTurnedOn
        | Action::VaultTurnedOff
        | Action::RecoveryBranchAsked
        | Action::VaultRemoved
        | Action::VaultBroughtBack
        | Action::VaultFilesDeleted
        | Action::VaultForgotten
        | Action::VaultGivenAway
        | Action::VaultShared
        | Action::VaultAccessChanged
        | Action::VaultSharingStopped
        | Action::InstanceSettingsChanged
        | Action::SecondStepLifted
        | Action::ServiceConnected
        | Action::ServiceChanged
        | Action::ServiceDisconnected
        | Action::DemoPersonPicked
        | Action::DemoPersonUnpicked => false,
    }
}
