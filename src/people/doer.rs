//! Whoever makes a change: a person signed in, or an agent of theirs with a
//! key that is high enough (ADR-59 decision 3).

use super::agent_keys::KeyOnFile;
use super::*;

#[derive(Clone, Debug)]
pub enum Doer {
    Person(Actor),
    /// An agent, which does no more than `most` whatever its key says: while
    /// agents may not change notes, that is reading (ADR-59 decision 7).
    Agent {
        agent: Agent,
        most: KeyLevel,
    },
}

impl From<&Actor> for Doer {
    fn from(actor: &Actor) -> Self {
        Self::Person(actor.clone())
    }
}

impl Doer {
    /// The person themselves, or the one the agent acts for. `None` for an
    /// agent with the token of 2.x, as for [`Agent::person`].
    pub fn person(&self) -> Option<&PersonRef> {
        match self {
            Self::Person(actor) => Some(actor.person()),
            Self::Agent { agent, .. } => agent.person(),
        }
    }

    /// The same where somebody has to be named, for what only an admin does. The
    /// token of 2.x is refused. Whether they are an admin is asked elsewhere.
    pub(super) fn named_person(&self) -> Result<&PersonRef, Refused> {
        self.person().ok_or(Refused::NotAnAdmin)
    }

    /// The person with this ID, when it is them and no agent of theirs.
    pub(super) fn in_person(&self, id: &str) -> Option<&Actor> {
        match self {
            Self::Person(actor) if actor.person().id == id => Some(actor),
            _ => None,
        }
    }

    /// The person whose key it is, when it is them and no agent of theirs.
    pub(super) fn owner_of(&self, key: &KeyOnFile) -> Option<&Actor> {
        self.in_person(key.person_id.as_deref()?)
    }

    /// The agent, when it is one of the person with this ID.
    pub(super) fn own_agent_of(&self, id: &str) -> Option<&Agent> {
        match self {
            Self::Agent { agent, .. } if agent.person().is_some_and(|person| person.id == id) => {
                Some(agent)
            }
            _ => None,
        }
    }

    /// The activity record entry for something they do, with nothing yet about
    /// what they do it to.
    pub(super) fn entry(&self, action: Action, from: &CameFrom, now: SystemTime) -> Entry {
        let (actor, way_in) = match self {
            Self::Person(actor) => (EntryActor::Person(actor.person().into()), actor.way_in()),
            Self::Agent { agent, .. } => {
                let key = agent.into();
                let actor = match agent.person() {
                    Some(person) => EntryActor::Agent {
                        person: person.into(),
                        key,
                    },
                    None => EntryActor::KeyAlone { key },
                };
                (actor, AGENT_KEY)
            }
        };
        Entry::new(action, actor, way_in, from, now)
    }
}

impl PeopleAccess {
    /// As [`Self::prove`]. An agent's key is its proof: making one that is high
    /// enough asked its admin for theirs (ADR-59 decision 4).
    pub(super) async fn prove_by(
        &self,
        by: &Doer,
        proof: Option<String>,
        address: Option<IpAddr>,
    ) -> Result<(), Refused> {
        match by {
            Doer::Person(actor) => self.prove(actor, proof, address).await,
            Doer::Agent { .. } => Ok(()),
        }
    }

    /// Before anything is asked of someone who may not make the change at
    /// all. The change itself asks again.
    pub(super) fn require_admin(&self, by: &Doer) -> Result<(), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(by, self.inner.clock.now())
    }

    /// The same for a change to what [`Records::spares_admins`] keeps from
    /// agents.
    pub(super) fn require_admin_for(&self, by: &Doer, person_id: &str) -> Result<(), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(by, self.inner.clock.now())?;
        records.spares_admins(by, person_id)
    }
}

impl Records {
    /// Whether whoever does it does an admin's work at this moment. The request
    /// can have come in before the role was taken from them, or before the key
    /// of an agent was lowered.
    pub(super) fn admin_behind(&self, by: &Doer, now: SystemTime) -> Result<(), Refused> {
        if let Doer::Person(actor) = by {
            let person = self.person_behind(actor, now)?;
            return person.admin.then_some(()).ok_or(Refused::NotAnAdmin);
        }
        self.key_has(by, KeyLevel::Admin, now)
    }

    /// Whether an agent's key is at `needs` or higher at this moment. A person
    /// needs none.
    pub(super) fn key_has(
        &self,
        by: &Doer,
        needs: KeyLevel,
        now: SystemTime,
    ) -> Result<(), Refused> {
        let Doer::Agent { agent, most } = by else {
            return Ok(());
        };
        let level = self.key_level(agent.key_id(), *most, now);
        let has = level.ok_or(Refused::KeyEnded)?;
        if has >= needs {
            Ok(())
        } else {
            Err(Refused::KeyTooLow { has, needs })
        }
    }

    /// No agent touches whether someone is an admin or how an admin signs in
    /// (ADR-59 decision 3). `person_id` is whom a change is about. For their
    /// keys it is [`Self::may_change_keys_of`].
    pub(super) fn spares_admins(&self, by: &Doer, person_id: &str) -> Result<(), Refused> {
        let is_admin = self.person(person_id).is_some_and(|person| person.admin);
        match by {
            Doer::Agent { .. } if is_admin => Err(Refused::NotForAKey),
            _ => Ok(()),
        }
    }

    /// As [`Self::proved`], which an agent's key is.
    pub(super) fn proved_by(&self, by: &Doer, now: SystemTime) -> Result<(), Refused> {
        match by {
            Doer::Person(actor) => self.proved(actor, now),
            Doer::Agent { .. } => Ok(()),
        }
    }
}
