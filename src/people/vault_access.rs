//! Who reaches which Vault: its owner and the grants on it (ADR-59).
//!
//! The four Vault cores each hold a [`VaultAccess`] and ask it before they
//! touch a Vault. It answers from what is on file at that moment, so a grant
//! that ended counts at the next request, with no new sign-in.

use serde::{Deserialize, Serialize};

use super::activity::{EntryGroup, EntryVault};
use super::*;
use crate::vault_registry::VaultId;

/// What a grant lets someone do with a Vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Read,
    ReadWrite,
}

impl Level {
    /// As the web app says it.
    fn in_words(self) -> &'static str {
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
}

impl std::fmt::Display for Denied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable => formatter.write_str("Vault definition was not found"),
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
        }
    }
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
enum Who {
    Person(Actor),
    /// Whoever holds the shared MCP token, which opens and manages every
    /// Vault until agent keys replace it (#1042).
    SharedToken,
    /// Anyone on a demo, which publishes the reads of every Vault it serves
    /// (ADR-63).
    Visitor,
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
        self.asked_by(Who::Person(actor.clone()), caller.came_from())
    }

    /// What the shared MCP token reaches. The door checked the token.
    pub fn vaults_of_the_shared_token(&self) -> VaultAccess {
        self.asked_by(Who::SharedToken, CameFrom::default())
    }

    /// What anyone reaches on a demo.
    pub fn vaults_of_a_visitor(&self) -> VaultAccess {
        self.asked_by(Who::Visitor, CameFrom::default())
    }

    fn asked_by(&self, who: Who, from: CameFrom) -> VaultAccess {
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
            entry.level = Some(level);
            entry.earlier_level = was;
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
            let own = matches!((act.who, &from), (Who::Person(actor), Holder::Person(id)) if actor.person().id == *id);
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
            entry.earlier_level = Some(level);
            Ok(vec![entry])
        })
        .await
    }

    /// Whoever connected a Vault owns it. One that an agent connected with the
    /// shared token is the first admin's, whose token that is (ADR-59), and
    /// setup gives them every Vault there is before it.
    pub async fn own_connected_vault(
        &self,
        access: &VaultAccess,
        vault_id: VaultId,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            let owner = match act.who {
                Who::Person(actor) => Some(actor.person().id.clone()),
                Who::SharedToken | Who::Visitor => records.first_admin(),
            };
            if owner.is_some() {
                records.vault_mut(vault_id).owner = owner;
            }
            Ok(Vec::new())
        })
        .await
    }

    /// End every grant on a Vault that was disconnected.
    pub async fn forget_vault(
        &self,
        access: &VaultAccess,
        vault: NamedVault,
    ) -> Result<(), Refused> {
        self.change_access(access, move |records, act| {
            let Some(place) = records
                .vaults
                .iter()
                .position(|on_file| on_file.vault_id == vault.id)
            else {
                return Ok(Vec::new());
            };
            let gone = records.vaults.remove(place);
            let ended = gone.grants.iter().filter_map(|grant| {
                let named = records.named(&grant.to).ok()?;
                let mut entry = act.entry(Action::VaultSharingStopped, &vault, named);
                entry.earlier_level = Some(grant.level);
                Some(entry)
            });
            Ok(ended.collect())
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
                if let Who::Person(actor) = act.who {
                    records.behind(actor, act.now)?;
                }
                change(records, &act)
            })
        })
        .await?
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
            .reach(Some(records), vault_id)
            .allows(Need::Manage)
            .map_err(Refused::NoVaultAccess)
    }

    fn entry(&self, action: Action, vault: &NamedVault, about: Named) -> Entry {
        let (person, group) = match about {
            Named::Person(person) => (Some(person), None),
            Named::Group(group) => (None, Some(group)),
            Named::Nobody => (None, None),
        };
        let (actor, way_in) = match self.who {
            Who::Person(actor) => (EntryActor::Person(actor.person().into()), PASSWORD),
            Who::SharedToken | Who::Visitor => (EntryActor::SHARED_TOKEN, SHARED_TOKEN),
        };
        Entry {
            at: written_time(self.now),
            action,
            actor,
            way_in,
            person,
            vault: Some(vault.into()),
            group,
            level: None,
            earlier_level: None,
            new_name: None,
            address: self.from.address.clone(),
            device: self.from.device.clone(),
            signed_out: Vec::new(),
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
    /// `records` is `None` while a damaged file leaves nobody to tell who is
    /// who. The shared token names no person, so it goes on as before.
    fn reach(&self, records: Option<&Records>, vault_id: VaultId) -> Reach {
        match self {
            Self::Person(actor) => records
                .map(|records| records.reach(&actor.person().id, vault_id))
                .unwrap_or_default(),
            Self::SharedToken => Reach {
                level: Some(Level::ReadWrite),
                manages: true,
            },
            Self::Visitor => Reach {
                level: Some(Level::Read),
                manages: false,
            },
        }
    }
}

impl VaultAccess {
    /// What they can do with this Vault now.
    pub fn reach(&self, vault_id: VaultId) -> Reach {
        let on_file = self.people.on_file();
        self.who.reach(on_file.records.as_ref(), vault_id)
    }

    pub fn allows(&self, vault_id: VaultId, need: Need) -> Result<(), Denied> {
        self.reach(vault_id).allows(need)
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
            Who::Person(actor) => self.people.require_admin(actor),
            Who::SharedToken => Ok(()),
            Who::Visitor => Err(Refused::NotAnAdmin),
        }
    }

    /// Whether this is a person who is an admin now.
    pub fn is_an_admin(&self) -> bool {
        self.person()
            .is_some_and(|actor| self.people.require_admin(actor).is_ok())
    }

    /// Whether this is a person, who sees with whom a Vault is shared. A demo
    /// and the shared token name nobody.
    fn person(&self) -> Option<&Actor> {
        match &self.who {
            Who::Person(actor) => Some(actor),
            Who::SharedToken | Who::Visitor => None,
        }
    }

    /// Who has access to a Vault. `None` for a reader who is no person.
    pub fn who_has_access(&self, vault_id: VaultId) -> Option<WhoHasAccess> {
        let reader = &self.person()?.person().id;
        let on_file = self.people.on_file();
        let records = on_file.records.as_ref()?;
        let reach = records.reach(reader, vault_id);
        let someone = |person: &Person| SomeoneWithAccess {
            person_id: person.id.clone(),
            sign_in_name: person.sign_in_name.clone(),
            you: person.id == *reader,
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
                _ if owner.is_some_and(|owner| owner.id == *reader) => ReaderLevel::Owner,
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

    fn reach(&self, person_id: &str, vault_id: VaultId) -> Reach {
        // Someone removed reaches nothing, whatever a crash left on file.
        let Some(person) = self.person(person_id) else {
            return Reach::default();
        };
        let vault = self.vault(vault_id);
        let owns = vault.is_some_and(|vault| vault.owner.as_deref() == Some(person_id));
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

    /// Make this person the owner of each of `vaults`, whatever was on file.
    pub(super) fn give_every_vault_to(&mut self, vaults: &[VaultId], person_id: &str) {
        self.vaults = vaults
            .iter()
            .map(|vault_id| VaultOnFile {
                vault_id: *vault_id,
                owner: Some(person_id.to_string()),
                grants: Vec::new(),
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
