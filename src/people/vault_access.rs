//! Who reaches which Vault: its owner and the grants on it (ADR-59).
//!
//! The four Vault cores each hold a [`VaultAccess`] and ask it before they
//! touch a Vault. It answers from what is on file at that moment, so a grant
//! that ended counts at the next request, with no new sign-in.

use serde::{Deserialize, Serialize};

use super::activity::{EntryGroup, EntryVault};
use super::agent_keys::KeyOnFile;
use super::*;
use crate::vault_registry::{AddedBy, VaultId};

/// What a grant lets someone do with a Vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Read,
    ReadWrite,
}

impl Level {
    /// As the web app says it.
    pub fn in_words(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadWrite => "read and write",
        }
    }
}

/// The owner of a Vault and the grants on it, as they are on file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct VaultOnFile {
    pub vault_id: VaultId,
    /// The ID of a person. `None` once they were removed: the admins look after
    /// the Vault from then on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default)]
    pub grants: Vec<GrantOnFile>,
    /// The folder Hatchdoor cloned a repository into for this Vault (ADR-60
    /// decision 7). Only while the Vault is still on that folder does it say
    /// anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloned_into: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct GrantOnFile {
    #[serde(flatten)]
    pub to: Holder,
    pub level: Level,
    pub granted_at: String,
}

/// Whom a Vault is shared with, by an ID that outlives a rename.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Holder {
    #[serde(rename = "person_id")]
    Person(String),
    /// Everyone who is in the group at the time.
    #[serde(rename = "group_id")]
    Group(String),
}

/// What an operation on a Vault asks of whoever wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Any read of its content.
    Read,
    /// Change notes, attachments and tags, sync now, rebuild the index, retry.
    Change,
    /// Share, rename, Git settings, publish a recovery branch, turn off,
    /// remove.
    Manage,
}

/// Why an operation on a Vault does not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// They do not reach the Vault, so for them it does not exist.
    Unreachable,
    /// They reach it, at this level, and the operation needs more.
    NotAtThisLevel { has: Level, needs: Need },
    /// The same for an agent, which has the lower of its key's level and what
    /// its person has there.
    KeyNotAtThisLevel {
        key: KeyLevel,
        has: Level,
        needs: Need,
    },
    /// They visit a demo, which changes for nobody.
    Demo,
}

impl std::fmt::Display for Denied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable => formatter.write_str("Vault definition was not found"),
            Self::Demo => formatter.write_str(DEMO_CHANGES_NOTHING),
            Self::NotAtThisLevel {
                has,
                needs: Need::Manage,
            } => write!(
                formatter,
                "You have {} on this Vault. Only its owner or an admin can do that.",
                has.in_words()
            ),
            Self::NotAtThisLevel { has, .. } => write!(
                formatter,
                "You have {} on this Vault, and that needs read and write.",
                has.in_words()
            ),
            Self::KeyNotAtThisLevel {
                key,
                needs: Need::Manage,
                ..
            } if *key < KeyLevel::Manage => {
                formatter.write_str(&key_stops_short(*key, KeyLevel::Manage))
            }
            Self::KeyNotAtThisLevel {
                key,
                has,
                needs: Need::Manage,
            } => write!(
                formatter,
                "This agent key has {}, and its person has only {} on this Vault. That needs manage, which this key has only on Vaults its person owns.",
                key.in_words(),
                has.in_words()
            ),
            Self::KeyNotAtThisLevel { key, has, .. } if *has < key.on_notes() => write!(
                formatter,
                "This agent key has {}, and its person has only {} on this Vault. That needs read and write.",
                key.in_words(),
                has.in_words()
            ),
            Self::KeyNotAtThisLevel { key, .. } => write!(
                formatter,
                "This agent key has {}, and that needs read and write.",
                key.in_words()
            ),
        }
    }
}

/// Why an agent cannot do what takes a higher key.
pub(super) fn key_stops_short(has: KeyLevel, needs: KeyLevel) -> String {
    format!(
        "This agent key has {}, and that needs {}.",
        has.in_words(),
        needs.in_words()
    )
}

/// Who asks something of a Vault, checked at the door. Only this module makes
/// one, and no Vault core can be built without it (ADR-58 decision 2).
#[derive(Clone)]
pub struct VaultAccess {
    people: PeopleAccess,
    who: Who,
    from: CameFrom,
}

#[derive(Clone)]
pub(super) enum Who {
    /// A person here, or an agent of theirs.
    Known(Doer),
    /// Anyone on a demo with nobody picked, which publishes the reads of every
    /// Vault it serves (ADR-63 decision 3). With a demo person a visitor is
    /// [`Doer::Person`], by an [`Actor`] that changes nothing.
    Visitor,
    /// Whoever a test of another module needs.
    #[cfg(test)]
    Everything,
}

/// What someone can do with one Vault.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// What they can do with its content. `None` when they cannot read it.
    pub level: Option<Level>,
    /// Its owner, or an admin, who manages a Vault without reading it.
    pub manages: bool,
}

impl Reach {
    /// Whether they may know that the Vault is there.
    pub fn sees(self) -> bool {
        self.level.is_some() || self.manages
    }

    fn allows(self, need: Need) -> Result<(), Denied> {
        let enough = match need {
            Need::Read => self.level.is_some(),
            Need::Change => self.level == Some(Level::ReadWrite),
            Need::Manage => self.manages,
        };
        if enough {
            return Ok(());
        }
        Err(self
            .level
            .map_or(Denied::Unreachable, |has| Denied::NotAtThisLevel {
                has,
                needs: need,
            }))
    }
}

/// Who makes a change to a note: the person, or an agent of theirs, by the
/// names of that moment, or the key alone when nobody can say whose agent it is
/// (ADR-62 decision 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeBy<'a> {
    /// By their sign-in name.
    Person(&'a str),
    Agent {
        person: &'a str,
        key: &'a str,
    },
    Key(&'a str),
}

/// Who has access to one Vault, as somebody who sees the Vault may know it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhoHasAccess {
    /// What the reader can do: `owner`, `read_write`, `read`, or absent for an
    /// admin who manages the Vault and cannot read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<ReaderLevel>,
    /// Whether the reader may share, rename, change, pause and disconnect it.
    pub manages: bool,
    /// Absent when the person who owned it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<SomeoneWithAccess>,
    /// Everyone it is shared with, in the order they were added.
    pub shared_with: Vec<SharedWith>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderLevel {
    Owner,
    ReadWrite,
    Read,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SomeoneWithAccess {
    pub person_id: String,
    pub sign_in_name: String,
    /// Whether it is the reader.
    pub you: bool,
}

/// A person or a group a Vault is shared with, and the level that gives. A
/// person can hold more through another route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SharedWith {
    Person {
        #[serde(flatten)]
        person: MaybeJoined,
        level: Level,
    },
    Group {
        group_id: String,
        name: String,
        level: Level,
        people: Vec<MaybeJoined>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaybeJoined {
    #[serde(flatten)]
    pub person: SomeoneWithAccess,
    /// Whether they ever signed in.
    pub joined: bool,
}

/// A Vault by its ID, and the name the activity record keeps for it.
#[derive(Clone, Debug)]
pub struct NamedVault {
    pub id: VaultId,
    pub name: Option<String>,
}

/// The Vault with this ID as it is among `vaults`. One that is on file and not
/// on the list any more has no name.
pub(super) fn named_in(vaults: &[NamedVault], id: VaultId) -> NamedVault {
    let known = vaults.iter().find(|vault| vault.id == id).cloned();
    known.unwrap_or(NamedVault { id, name: None })
}

impl PeopleAccess {
    /// What `actor`, signed in, reaches.
    pub fn vaults_of(&self, actor: &Actor, caller: &Caller) -> VaultAccess {
        self.asked_by(Who::Known(actor.into()), caller.came_from())
    }

    /// What `agent` reaches. `may_change` is whether agents may change notes
    /// on this instance at all.
    pub fn vaults_of_agent(&self, agent: &Agent, may_change: bool) -> VaultAccess {
        let by = Doer::Agent {
            agent: agent.clone(),
            most: if may_change {
                KeyLevel::Admin
            } else {
                KeyLevel::Read
            },
        };
        self.asked_by(Who::Known(by), CameFrom::default())
    }

    /// What anyone reaches on a demo.
    pub fn vaults_of_a_visitor(&self) -> VaultAccess {
        let who = self
            .visitor()
            .map_or(Who::Visitor, |visitor| Who::Known(Doer::Person(visitor)));
        self.asked_by(who, CameFrom::default())
    }

    pub(super) fn asked_by(&self, who: Who, from: CameFrom) -> VaultAccess {
        VaultAccess {
            people: self.clone(),
            who,
            from,
        }
    }

    /// Let someone or a group into a Vault, or change what they can do with it.
    pub async fn share_vault(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
        to: Holder,
        level: Level,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            act.may_manage(records, vault.id)?;
            let named = records.named(&to)?;
            let on_file = records.vault_mut(vault.id);
            on_file.refuse_owner(&to)?;
            let has = on_file.grants.iter_mut().find(|grant| grant.to == to);
            let (action, was) = match has {
                Some(grant) if grant.level == level => return Ok(Vec::new()),
                Some(grant) => (
                    Action::VaultAccessChanged,
                    Some(std::mem::replace(&mut grant.level, level)),
                ),
                None => {
                    on_file.grants.push(GrantOnFile {
                        to,
                        level,
                        granted_at: written_time(act.now),
                    });
                    (Action::VaultShared, None)
                }
            };
            let mut entry = act.entry(action, &vault, named);
            entry.level = Some(level.into());
            entry.earlier_level = was.map(Into::into);
            Ok(vec![entry])
        })
        .await
    }

    /// Take someone or a group out of a Vault. A person who holds a grant of
    /// their own can end it too, which is how they leave. Nobody leaves a grant
    /// their group holds.
    pub async fn stop_sharing_vault(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
        from: Holder,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            let own = matches!((act.who, &from), (Who::Known(by), Holder::Person(id)) if by.in_person(id).is_some());
            if !own {
                act.may_manage(records, vault.id)?;
            }
            let on_file = records.vault_mut(vault.id);
            on_file.refuse_owner(&from)?;
            let level = on_file.end_grant_of(&from).ok_or(Refused::NoSuchGrant)?;
            let mut entry = if own {
                act.entry(Action::VaultLeft, &vault, Named::Nobody)
            } else {
                let named = records.named(&from).unwrap_or(Named::Nobody);
                act.entry(Action::VaultSharingStopped, &vault, named)
            };
            entry.earlier_level = Some(level.into());
            Ok(vec![entry])
        })
        .await
    }

    /// Whoever added a Vault owns it, and what an agent adds is its person's
    /// and joins the Vaults its key reaches.
    /// `cloned_into` is as on [`VaultOnFile`]. `chose_the_folder` says that
    /// they named one that was there, or that the Vault went to the state
    /// folder.
    pub async fn own_added_vault(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
        cloned_into: Option<PathBuf>,
        chose_the_folder: bool,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            if let Who::Known(by) = act.who {
                records.take_in_added(by, vault.id, chose_the_folder, act.now)?;
            }
            let owner = act.who.adds_for(records);
            if owner.is_some() || cloned_into.is_some() {
                let on_file = records.vault_mut(vault.id);
                on_file.owner = owner;
                on_file.cloned_into = cloned_into;
            }
            Ok(vec![act.entry(Action::VaultAdded, &vault, Named::Nobody)])
        })
        .await
    }

    /// [`Self::own_added_vault`] at the start of the server, for a Vault that
    /// was saved by one that stopped before it got there. It is as if that had
    /// done it: an agent adds nothing with a key that had ended by then.
    pub(crate) fn finish_add(
        &self,
        vault_id: VaultId,
        added_by: &AddedBy,
        cloned_into: Option<PathBuf>,
        chose_the_folder: bool,
    ) -> Result<(), Refused> {
        let entry: Entry = serde_json::from_value(added_by.entry.clone())
            .map_err(|error| Refused::Failed(error.to_string()))?;
        let then = files::read_time(&entry.at)
            .ok_or_else(|| Refused::Failed("no time it was added at".to_string()))?;
        // The entry is written last, yet it can be there although the disk then
        // failed and the owner was taken back.
        let is_recorded = self.says_it_was_added(vault_id)?;
        self.change(Unsaved::Undone, |records| {
            let on_file = records.vault(vault_id);
            let has_an_owner = on_file.is_some_and(|vault| vault.owner.is_some());
            if let Some(key_id) = &added_by.agent_key
                && !(is_recorded && has_an_owner)
            {
                let key = records.keys.iter().find(|key| key.id == *key_id);
                let agent = key.and_then(|key| records.agent_of(key, then));
                let taken_in = agent.ok_or(Refused::KeyEnded).and_then(|agent| {
                    let most = KeyLevel::Admin;
                    let by = Doer::Agent { agent, most };
                    records.take_in_added(&by, vault_id, chose_the_folder, then)
                });
                // What is on the record was allowed.
                if !is_recorded {
                    taken_in?;
                }
            }
            let is_here = |id: &&String| records.person(id).is_some_and(Person::is_here);
            let owner = added_by.owner.as_ref().filter(is_here).cloned();
            if owner.is_some() || cloned_into.is_some() {
                let on_file = records.vault_mut(vault_id);
                on_file.owner = on_file.owner.take().or(owner);
                on_file.cloned_into = cloned_into.or(on_file.cloned_into.take());
            }
            Ok(if is_recorded { Vec::new() } else { vec![entry] })
        })
    }

    fn says_it_was_added(&self, vault_id: VaultId) -> Result<bool, Refused> {
        let Some(state_dir) = &self.inner.state_dir else {
            return Ok(false);
        };
        let entries = activity::read(state_dir).map_err(Refused::Failed)?;
        let vault_id = vault_id.to_string();
        Ok(entries.iter().any(|entry| {
            entry["action"] == "vault_added" && entry["vault"]["vault_id"] == *vault_id
        }))
    }

    /// Hatchdoor cloned a repository into this folder for a Vault that was
    /// somewhere else before.
    pub async fn note_clone(
        &self,
        access: &VaultAccess,
        vault_id: VaultId,
        cloned_into: PathBuf,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, _| {
            records.vault_mut(vault_id).cloned_into = Some(cloned_into);
            Ok(Vec::new())
        })
        .await
    }

    /// [`Self::note_clone`] at the start of the server, for a clone that a
    /// stopped move left in another folder. Nobody asks for it.
    pub(crate) fn note_clone_moved(
        &self,
        vault_id: VaultId,
        cloned_into: PathBuf,
    ) -> Result<(), Refused> {
        self.change(Unsaved::Undone, |records| {
            records.vault_mut(vault_id).cloned_into = Some(cloned_into);
            Ok(Vec::new())
        })
    }

    /// The folder Hatchdoor cloned a repository into for this Vault.
    pub fn cloned_into(&self, vault_id: VaultId) -> Option<PathBuf> {
        let on_file = self.on_file();
        let vault = on_file.records.as_ref()?.vault(vault_id)?;
        vault.cloned_into.clone()
    }

    /// A Vault was removed for everyone, which ends every grant on it. Who
    /// owned it stays on file, for when an admin brings it back.
    pub async fn vault_removed(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            let removed = act.entry(Action::VaultRemoved, &vault, Named::Nobody);
            let ended = act.end_all_sharing(records, &vault);
            Ok(std::iter::once(removed).chain(ended).collect())
        })
        .await
    }

    /// An admin brought it back. Its sharing ended with the removal, unless the
    /// server stopped in between.
    pub async fn vault_came_back(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            let back = act.entry(Action::VaultBroughtBack, &vault, Named::Nobody);
            let ended = act.end_all_sharing(records, &vault);
            Ok(std::iter::once(back).chain(ended).collect())
        })
        .await
    }

    /// The folder of a removed Vault is gone, and an admin took it off the
    /// list.
    pub async fn vault_forgotten(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            records
                .vaults
                .retain(|on_file| on_file.vault_id != vault.id);
            Ok(vec![act.entry(
                Action::VaultForgotten,
                &vault,
                Named::Nobody,
            )])
        })
        .await
    }

    /// The files of these removed Vaults are gone, and nothing is left to say
    /// about them.
    pub async fn vault_files_deleted(
        &self,
        access: &VaultAccess,
        vaults: Vec<NamedVault>,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            records
                .vaults
                .retain(|on_file| vaults.iter().all(|gone| gone.id != on_file.vault_id));
            let entries = vaults.iter();
            Ok(entries
                .map(|vault| act.entry(Action::VaultFilesDeleted, vault, Named::Nobody))
                .collect())
        })
        .await
    }

    /// What was done to a Vault besides who has access to it.
    pub async fn vault_changed(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
        changes: Vec<VaultChange>,
    ) -> Result<(), Refused> {
        self.change_access(access, move |_, act| {
            let entries = changes.into_iter().map(|change| {
                let entry = |action| act.entry(action, &vault, Named::Nobody);
                match change {
                    VaultChange::Renamed(name) => Entry {
                        new_name: Some(name),
                        ..entry(Action::VaultRenamed)
                    },
                    VaultChange::Settings(settings) => Entry {
                        settings,
                        ..entry(Action::VaultSettingsChanged)
                    },
                    VaultChange::TurnedOn => entry(Action::VaultTurnedOn),
                    VaultChange::TurnedOff => entry(Action::VaultTurnedOff),
                    VaultChange::RecoveryBranch => entry(Action::RecoveryBranchAsked),
                }
            });
            Ok(entries.collect())
        })
        .await
    }

    /// Whether nothing can be said of who owns what.
    pub fn is_damaged(&self) -> bool {
        self.on_file().records.is_none()
    }

    /// Who owns a Vault, one that was removed included.
    pub fn owner_of(&self, vault_id: VaultId) -> Option<PersonRef> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref()?;
        let owner = records.vault(vault_id)?.owner.as_deref()?;
        records.person(owner).map(person_ref)
    }

    /// Whether the Vault can go to this person, before its folder moves, and
    /// the name of their home folder.
    pub fn ready_to_own(&self, vault_id: VaultId, id: &str) -> Result<Option<String>, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let person = records.next_owner(vault_id, id)?;
        Ok(person.home_folder.clone())
    }

    /// Another person owns the Vault from now on. Whoever it is shared with
    /// keeps it, and whoever owned it gets nothing for that.
    pub async fn give_vault(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
        to: String,
        cloned_into: Option<PathBuf>,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            act.runs_the_instance(records)?;
            let person = EntryPerson::from(&person_ref(records.next_owner(vault.id, &to)?));
            let on_file = records.vault_mut(vault.id);
            let had = on_file.end_grant_of(&Holder::Person(to.clone()));
            on_file.owner = Some(to);
            on_file.cloned_into = cloned_into;
            let ended = had.map(|level| {
                let whom = Named::Person(person.clone());
                let mut entry = act.entry(Action::VaultSharingStopped, &vault, whom);
                entry.earlier_level = Some(level.into());
                entry
            });
            let given = act.entry(Action::VaultGivenAway, &vault, Named::Person(person));
            Ok(std::iter::once(given).chain(ended).collect())
        })
        .await
    }

    async fn change_access(
        &self,
        access: &VaultAccess,
        change: impl FnOnce(&mut Records, &AccessAct<'_>) -> Result<Vec<Entry>, Refused>
        + Send
        + 'static,
    ) -> Result<(), Refused> {
        let access = access.clone();
        self.off_the_async_threads(move |people| {
            people.change(Unsaved::Undone, |records| {
                let act = AccessAct {
                    who: &access.who,
                    from: &access.from,
                    now: people.inner.clock.now(),
                };
                match act.who {
                    Who::Known(Doer::Person(actor)) => {
                        records.behind(actor, act.now)?;
                    }
                    Who::Visitor => return Err(Refused::NotAnAdmin),
                    // Asked again by whatever takes a Vault or a role.
                    _ => {}
                }
                change(records, &act)
            })
        })
        .await?
    }
}

/// What was done to a Vault besides who has access to it.
pub enum VaultChange {
    /// To this name.
    Renamed(String),
    /// Which ones, without what they are set to.
    Settings(Vec<String>),
    TurnedOn,
    TurnedOff,
    RecoveryBranch,
}

impl PeopleAccess {
    /// End what is shared of every Vault that is not among `known`: 2.x took it
    /// off the list while this instance was back on that version. Its owner
    /// stays on file.
    pub fn end_sharing_of_gone_vaults(&self, known: &[VaultId]) {
        let is_gone =
            |vault: &VaultOnFile| !vault.grants.is_empty() && !known.contains(&vault.vault_id);
        let gone: Vec<VaultId> = {
            let on_file = self.on_file();
            let vaults = on_file.records.iter().flat_map(|records| &records.vaults);
            vaults
                .filter(|vault| is_gone(vault))
                .map(|vault| vault.vault_id)
                .collect()
        };
        if gone.is_empty() {
            return;
        }
        let names = self.last_names_of(&gone);
        let act = AccessAct {
            // Nobody asked for it, so the entries name the server.
            who: &Who::Visitor,
            from: &CameFrom::default(),
            now: self.inner.clock.now(),
        };
        let ended = self.change(Unsaved::Undone, |records| {
            let end = |vault| act.end_all_sharing(records, vault);
            Ok(names.iter().flat_map(end).collect())
        });
        if let Err(error) = ended {
            tracing::error!(
                "Could not end the sharing of {} Vaults that are gone: {}",
                gone.len(),
                error.told().message
            );
        }
    }

    /// What the activity record last called them: they are on no list.
    fn last_names_of(&self, vaults: &[VaultId]) -> Vec<NamedVault> {
        let state_dir = self.inner.state_dir.as_deref();
        let record = state_dir.map_or_else(|| Ok(Vec::new()), activity::read);
        let record = record.unwrap_or_else(|error| {
            tracing::warn!("{error}");
            Vec::new()
        });
        let name_of = |id: VaultId| {
            let id = id.to_string();
            let about = record
                .iter()
                .rev()
                .find(|entry| entry["vault"]["vault_id"] == *id)?;
            let name = about["new_name"]
                .as_str()
                .or(about["vault"]["name"].as_str());
            name.map(str::to_string)
        };
        let named = |id: &VaultId| NamedVault {
            id: *id,
            name: name_of(*id),
        };
        vaults.iter().map(named).collect()
    }
}

/// Who changes access to a Vault, from where and when.
struct AccessAct<'a> {
    who: &'a Who,
    from: &'a CameFrom,
    now: SystemTime,
}

impl AccessAct<'_> {
    /// Asked again where the change is made: the request can have come in
    /// before they lost the Vault or the admin role.
    fn may_manage(&self, records: &Records, vault_id: VaultId) -> Result<(), Refused> {
        self.who
            .allows(Some(records), vault_id, Need::Manage, self.now)
            .map_err(Refused::NoVaultAccess)
    }

    /// The same for what only an admin does.
    fn runs_the_instance(&self, records: &Records) -> Result<(), Refused> {
        match self.who {
            Who::Known(by) => records.admin_behind(by, self.now),
            Who::Visitor => Err(Refused::NotAnAdmin),
            #[cfg(test)]
            Who::Everything => Ok(()),
        }
    }

    /// End every grant on a Vault, with an entry for each.
    fn end_all_sharing(&self, records: &mut Records, vault: &NamedVault) -> Vec<Entry> {
        let on_file = records
            .vaults
            .iter_mut()
            .find(|each| each.vault_id == vault.id);
        let ended = on_file.map_or_else(Vec::new, |gone| std::mem::take(&mut gone.grants));
        ended
            .into_iter()
            .filter_map(|grant| {
                let named = records.named(&grant.to).ok()?;
                let mut entry = self.entry(Action::VaultSharingStopped, vault, named);
                entry.earlier_level = Some(grant.level.into());
                Some(entry)
            })
            .collect()
    }

    fn entry(&self, action: Action, vault: &NamedVault, about: Named) -> Entry {
        let (person, group) = match about {
            Named::Person(person) => (Some(person), None),
            Named::Group(group) => (None, Some(group)),
            Named::Nobody => (None, None),
        };
        Entry {
            person,
            vault: Some(vault.into()),
            group,
            ..self.bare_entry(action)
        }
    }

    /// The same about no Vault.
    fn bare_entry(&self, action: Action) -> Entry {
        match self.who {
            Who::Known(by) => by.entry(action, self.from, self.now),
            // A visitor changes nothing, so this is a start of the server.
            _ => Entry::new(
                action,
                EntryActor::SERVER,
                ON_THE_SERVER,
                self.from,
                self.now,
            ),
        }
    }
}

/// Whom an entry is about, by the name of that day.
enum Named {
    Person(EntryPerson),
    Group(EntryGroup),
    Nobody,
}

impl From<&NamedVault> for EntryVault {
    fn from(vault: &NamedVault) -> Self {
        Self {
            vault_id: vault.id.to_string(),
            name: vault.name.clone(),
        }
    }
}

impl Who {
    /// The person a Vault they add belongs to. An agent's key says who that is
    /// now: the token of 2.x gets its person while requests go on.
    fn adds_for(&self, records: &Records) -> Option<String> {
        match self {
            Self::Known(Doer::Person(actor)) => Some(actor.person().id.clone()),
            Self::Known(Doer::Agent { agent, .. }) => {
                let mut keys = records.keys.iter();
                let key = keys.find(|key| key.id == **agent.key_id())?;
                key.person_id.clone()
            }
            Self::Visitor => None,
            #[cfg(test)]
            Self::Everything => Some("test-admin".to_string()),
        }
    }

    /// `records` is `None` while a damaged file leaves nobody to tell who is
    /// who.
    fn reach(&self, records: Option<&Records>, vault_id: VaultId, now: SystemTime) -> Reach {
        match self {
            Self::Known(Doer::Person(actor)) => records
                .map(|records| records.reach(&actor.person().id, vault_id))
                .unwrap_or_default(),
            Self::Known(Doer::Agent { agent, most }) => records
                .map(|records| records.reach_of_key(agent.key_id(), vault_id, *most, now))
                .unwrap_or_default(),
            Self::Visitor => Reach {
                level: Some(Level::Read),
                manages: false,
            },
            #[cfg(test)]
            Self::Everything => Reach {
                level: Some(Level::ReadWrite),
                manages: true,
            },
        }
    }

    fn allows(
        &self,
        records: Option<&Records>,
        vault_id: VaultId,
        need: Need,
        now: SystemTime,
    ) -> Result<(), Denied> {
        let reach = self.reach(records, vault_id, now);
        if self.is_a_visitor() && need != Need::Read && reach.sees() {
            return Err(Denied::Demo);
        }
        let (has, needs) = match reach.allows(need) {
            Err(Denied::NotAtThisLevel { has, needs }) => (has, needs),
            answer => return answer,
        };
        Err(match self.key_level(records, now) {
            Some(key) => Denied::KeyNotAtThisLevel { key, has, needs },
            None => Denied::NotAtThisLevel { has, needs },
        })
    }

    fn is_a_visitor(&self) -> bool {
        match self {
            Self::Known(Doer::Person(actor)) => actor.is_a_visitor(),
            Self::Known(Doer::Agent { .. }) => false,
            Self::Visitor => true,
            #[cfg(test)]
            Self::Everything => false,
        }
    }

    /// The level of an agent's key on this instance now. `None` for anyone
    /// else, and for a key that ended.
    fn key_level(&self, records: Option<&Records>, now: SystemTime) -> Option<KeyLevel> {
        match self {
            Self::Known(Doer::Agent { agent, most }) => {
                records?.key_level(agent.key_id(), *most, now)
            }
            _ => None,
        }
    }
}

impl VaultAccess {
    /// Where the request it belongs to came from.
    pub(super) fn came_from_address(&self) -> Option<IpAddr> {
        self.from.address.as_deref()?.parse().ok()
    }

    pub(super) fn adds_for(&self, records: &Records) -> Option<String> {
        self.who.adds_for(records)
    }

    fn now(&self) -> SystemTime {
        self.people.inner.clock.now()
    }

    /// What [`PeopleAccess::own_added_vault`] is about to say of this Vault,
    /// for [`PeopleAccess::finish_add`].
    pub(crate) fn adding(&self, vault: &NamedVault) -> Result<AddedBy, Refused> {
        let now = self.now();
        let act = AccessAct {
            who: &self.who,
            from: &self.from,
            now,
        };
        let entry = act.entry(Action::VaultAdded, vault, Named::Nobody);
        let on_file = self.people.on_file();
        Ok(AddedBy {
            owner: (on_file.records.as_ref()).and_then(|records| self.who.adds_for(records)),
            agent_key: self.agent().map(|agent| agent.key_id().to_string()),
            entry: serde_json::to_value(entry)
                .map_err(|error| Refused::Failed(error.to_string()))?,
        })
    }

    /// The entry for something about no Vault that whoever asks did.
    pub(super) fn entry(&self, action: Action, now: SystemTime) -> Entry {
        let act = AccessAct {
            who: &self.who,
            from: &self.from,
            now,
        };
        act.bare_entry(action)
    }

    /// The agent asking, when it is one.
    pub fn agent(&self) -> Option<&Agent> {
        match &self.who {
            Who::Known(Doer::Agent { agent, .. }) => Some(agent),
            _ => None,
        }
    }

    /// Whether nobody is behind this. On a demo that is a visitor while nobody
    /// is picked, who gets notes and nothing about the instance.
    pub fn is_for_notes_alone(&self) -> bool {
        !matches!(self.who, Who::Known(_))
    }

    /// The names a change to a note is kept under. `None` for a visitor to a
    /// demo.
    pub fn names(&self) -> Option<MadeBy<'_>> {
        match &self.who {
            Who::Known(Doer::Person(actor)) => Some(MadeBy::Person(&actor.person().sign_in_name)),
            Who::Known(Doer::Agent { agent, .. }) => Some(match agent.person() {
                Some(person) => MadeBy::Agent {
                    person: &person.sign_in_name,
                    key: agent.key_name(),
                },
                None => MadeBy::Key(agent.key_name()),
            }),
            Who::Visitor => None,
            #[cfg(test)]
            Who::Everything => Some(MadeBy::Person("test-admin")),
        }
    }

    /// Who makes the changes this access allows. A visitor to a demo makes
    /// none and is refused.
    pub fn doer(&self) -> Result<&Doer, Refused> {
        match &self.who {
            Who::Known(by) => Ok(by),
            _ => Err(Refused::NotAnAdmin),
        }
    }

    /// Whether an agent's key is at `needs` or higher now, whatever Vault it is
    /// about. Anyone else needs no key.
    pub fn key_has(&self, needs: KeyLevel) -> Result<(), Refused> {
        let on_file = self.people.on_file();
        match (&self.who, on_file.records.as_ref()) {
            (Who::Known(by), Some(records)) => records.key_has(by, needs, self.now()),
            (Who::Known(_), None) => Err(Refused::Damaged),
            _ => Ok(()),
        }
    }

    /// What they can do with this Vault now.
    pub fn reach(&self, vault_id: VaultId) -> Reach {
        let on_file = self.people.on_file();
        self.who
            .reach(on_file.records.as_ref(), vault_id, self.now())
    }

    pub fn allows(&self, vault_id: VaultId, need: Need) -> Result<(), Denied> {
        let on_file = self.people.on_file();
        self.who
            .allows(on_file.records.as_ref(), vault_id, need, self.now())
    }

    /// Whether they read the Vault, for a list that leaves the others out.
    pub fn reads(&self, vault_id: VaultId) -> bool {
        self.reach(vault_id).level.is_some()
    }

    /// Whether they may do what belongs to no Vault: connect a folder of the
    /// server, point a Vault at another one, look through its folders, change
    /// the settings of the instance (ADR-58 decision 3).
    pub fn runs_the_instance(&self) -> Result<(), Refused> {
        match &self.who {
            Who::Known(by) => self.people.require_admin(by),
            Who::Visitor => Err(Refused::NotAnAdmin),
            #[cfg(test)]
            Who::Everything => Ok(()),
        }
    }

    /// Whether they may name a folder of the server for a Vault. An admin does,
    /// and the token of 2.x as it did there. Which folders is asked of the door
    /// (ADR-60 decision 6).
    pub fn chooses_folders(&self) -> Result<(), Refused> {
        let on_file = self.people.on_file();
        match (&self.who, on_file.records.as_ref()) {
            (Who::Known(by), Some(records)) => records.chooses_folders(by, self.now()),
            (Who::Known(_), None) => Err(Refused::Damaged),
            (Who::Visitor, _) => Err(Refused::NotAnAdmin),
            #[cfg(test)]
            (Who::Everything, _) => Ok(()),
        }
    }

    /// Whether they may add a Vault at all. Anyone here does, an agent with a
    /// key at manage.
    pub fn adds_vaults(&self) -> Result<(), Refused> {
        let on_file = self.people.on_file();
        match (&self.who, on_file.records.as_ref()) {
            (Who::Known(by), Some(records)) => records.adds_vaults(by, self.now()),
            (Who::Known(_), None) => Err(Refused::Damaged),
            _ => Ok(()),
        }
    }

    /// Who has access to a Vault. `None` for a visitor to a demo, and for an
    /// agent whose key does not manage the Vault.
    pub fn who_has_access(&self, vault_id: VaultId) -> Option<WhoHasAccess> {
        let Who::Known(by) = &self.who else {
            return None;
        };
        let reader = by.person().map(|person| &person.id);
        let on_file = self.people.on_file();
        let records = on_file.records.as_ref()?;
        let reach = self.who.reach(Some(records), vault_id, self.now());
        if self.agent().is_some() && !reach.manages {
            return None;
        }
        let someone = |person: &Person| SomeoneWithAccess {
            person_id: person.id.clone(),
            sign_in_name: person.sign_in_name.clone(),
            you: Some(&person.id) == reader,
        };
        let maybe_joined = |id: &String| {
            let person = records.person(id)?;
            Some(MaybeJoined {
                person: someone(person),
                joined: person.has_joined(),
            })
        };
        let vault = records.vault(vault_id);
        let owner = vault
            .and_then(|vault| vault.owner.as_deref())
            .and_then(|id| records.person(id));
        let shared_with = vault
            .iter()
            .flat_map(|vault| &vault.grants)
            .filter_map(|grant| match &grant.to {
                Holder::Person(id) => Some(SharedWith::Person {
                    person: maybe_joined(id)?,
                    level: grant.level,
                }),
                Holder::Group(id) => {
                    let group = records.group(id).ok()?;
                    Some(SharedWith::Group {
                        group_id: group.id.clone(),
                        name: group.name.clone(),
                        level: grant.level,
                        people: group.people.iter().filter_map(maybe_joined).collect(),
                    })
                }
            })
            .collect();
        Some(WhoHasAccess {
            level: reach.level.map(|level| match level {
                _ if owner.is_some_and(|owner| Some(&owner.id) == reader) => ReaderLevel::Owner,
                Level::ReadWrite => ReaderLevel::ReadWrite,
                Level::Read => ReaderLevel::Read,
            }),
            manages: reach.manages,
            owner: owner.map(someone),
            shared_with,
        })
    }
}

impl VaultOnFile {
    /// Its owner has the Vault whole, so no grant is given to them or taken.
    fn refuse_owner(&self, holder: &Holder) -> Result<(), Refused> {
        match holder {
            Holder::Person(id) if self.owner.as_ref() == Some(id) => Err(Refused::OwnsTheVault),
            _ => Ok(()),
        }
    }

    /// The level it gave, when there was one.
    fn end_grant_of(&mut self, holder: &Holder) -> Option<Level> {
        let place = self.grants.iter().position(|grant| grant.to == *holder)?;
        Some(self.grants.remove(place).level)
    }
}

impl Records {
    /// See [`VaultAccess::chooses_folders`]. The token of 2.x does while its
    /// level is manage, nobody limited it, and the person who has it, if anybody
    /// does, is an admin (ADR-59 decision 11).
    fn chooses_folders(&self, by: &Doer, now: SystemTime) -> Result<(), Refused> {
        let refused = match self.admin_behind(by, now) {
            Ok(()) => return Ok(()),
            Err(refused) => refused,
        };
        let Some(key) = self.token_behind(by) else {
            return Err(refused);
        };
        self.adds_vaults(by, now)?;
        let mut has_it = key.person_id.iter();
        if has_it.all(|id| self.person(id).is_some_and(|person| person.admin)) {
            Ok(())
        } else {
            Err(refused)
        }
    }

    /// See [`VaultAccess::adds_vaults`]. One the token of 2.x adds or points at
    /// another folder could hold notes that somebody limited it to keep it from.
    fn adds_vaults(&self, by: &Doer, now: SystemTime) -> Result<(), Refused> {
        self.key_has(by, KeyLevel::Manage, now)?;
        match self.token_behind(by) {
            Some(key) if key.vaults != KeyVaults::Every => Err(Refused::TokenFrom2xIsLimited),
            _ => Ok(()),
        }
    }

    /// What an agent adds joins the Vaults of its key, while that key may add
    /// it. Anyone else was asked before.
    fn take_in_added(
        &mut self,
        by: &Doer,
        vault_id: VaultId,
        chose_the_folder: bool,
        now: SystemTime,
    ) -> Result<(), Refused> {
        let Doer::Agent { agent, .. } = by else {
            return Ok(());
        };
        self.adds_vaults(by, now)?;
        if chose_the_folder {
            self.chooses_folders(by, now)?;
        }
        self.reach_added(agent, vault_id);
        Ok(())
    }

    /// The key of whoever does it, when that is the token of 2.x.
    fn token_behind(&self, by: &Doer) -> Option<&KeyOnFile> {
        let Doer::Agent { agent, .. } = by else {
            return None;
        };
        (self.token_from_2x()).filter(|key| key.id == **agent.key_id())
    }

    /// The person a Vault can go to: someone else here who has signed in.
    fn next_owner(&self, vault_id: VaultId, id: &str) -> Result<&Person, Refused> {
        let person = self.person(id).filter(|person| person.is_here());
        let person = person.ok_or(Refused::NoSuchPerson)?;
        let owner = self
            .vault(vault_id)
            .and_then(|vault| vault.owner.as_deref());
        if owner == Some(id) {
            return Err(Refused::OwnsTheVault);
        }
        if !person.has_joined() {
            return Err(Refused::NotJoined);
        }
        Ok(person)
    }

    /// The name an entry keeps for whoever holds a grant.
    fn named(&self, holder: &Holder) -> Result<Named, Refused> {
        match holder {
            Holder::Person(id) => {
                let person = self.person(id).ok_or(Refused::NoSuchPerson)?;
                Ok(Named::Person((&person_ref(person)).into()))
            }
            Holder::Group(id) => Ok(Named::Group(self.group(id)?.into())),
        }
    }

    /// Whether a grant to `holder` lets this person in.
    fn lets_in(&self, holder: &Holder, person_id: &str) -> bool {
        match holder {
            Holder::Person(id) => id == person_id,
            Holder::Group(id) => self
                .group(id)
                .is_ok_and(|group| group.people.iter().any(|each| each == person_id)),
        }
    }

    fn vault(&self, vault_id: VaultId) -> Option<&VaultOnFile> {
        self.vaults.iter().find(|vault| vault.vault_id == vault_id)
    }

    /// What is on file about a Vault, begun now when there is nothing.
    fn vault_mut(&mut self, vault_id: VaultId) -> &mut VaultOnFile {
        let place = self
            .vaults
            .iter()
            .position(|vault| vault.vault_id == vault_id)
            .unwrap_or_else(|| {
                self.vaults.push(VaultOnFile {
                    vault_id,
                    owner: None,
                    grants: Vec::new(),
                    cloned_into: None,
                });
                self.vaults.len() - 1
            });
        &mut self.vaults[place]
    }

    /// The admin who has been on this server the longest.
    pub(super) fn first_admin(&self) -> Option<String> {
        self.people
            .iter()
            .find(|person| person.is_here() && person.admin)
            .map(|person| person.id.clone())
    }

    pub(super) fn reach(&self, person_id: &str, vault_id: VaultId) -> Reach {
        // Someone removed reaches nothing, whatever a crash left on file.
        let Some(person) = self.person(person_id) else {
            return Reach::default();
        };
        let vault = self.vault(vault_id);
        let owns = self.owns(person_id, vault_id);
        // The highest of their own grant and those of the groups they are in.
        let granted = vault
            .iter()
            .flat_map(|vault| &vault.grants)
            .filter(|grant| self.lets_in(&grant.to, person_id))
            .map(|grant| grant.level)
            .max();
        Reach {
            level: if owns {
                Some(Level::ReadWrite)
            } else {
                granted
            },
            manages: owns || person.admin,
        }
    }

    pub(super) fn owns(&self, person_id: &str, vault_id: VaultId) -> bool {
        let vault = self.vault(vault_id);
        vault.is_some_and(|vault| vault.owner.as_deref() == Some(person_id))
    }

    /// Make this person the owner of each of `vaults`, whatever was on file.
    pub(super) fn give_every_vault_to(&mut self, vaults: &[VaultId], person_id: &str) {
        self.vaults = vaults
            .iter()
            .map(|vault_id| VaultOnFile {
                vault_id: *vault_id,
                owner: Some(person_id.to_string()),
                grants: Vec::new(),
                cloned_into: self
                    .vault(*vault_id)
                    .and_then(|vault| vault.cloned_into.clone()),
            })
            .collect();
    }

    /// End what a person holds: their grants, which it gives back, and their
    /// ownership, which nobody gets.
    pub(super) fn take_out_of_every_vault(&mut self, person_id: &str) -> Vec<(VaultId, Level)> {
        for vault in &mut self.vaults {
            if vault.owner.as_deref() == Some(person_id) {
                vault.owner = None;
            }
        }
        self.end_grants_of(&Holder::Person(person_id.to_string()))
    }

    /// End every grant a person or a group holds, and give those back.
    pub(super) fn end_grants_of(&mut self, holder: &Holder) -> Vec<(VaultId, Level)> {
        let vaults = self.vaults.iter_mut();
        vaults
            .filter_map(|vault| Some((vault.vault_id, vault.end_grant_of(holder)?)))
            .collect()
    }
}
