//! The demo person (ADR-63): whom visitors look around as while this instance
//! is a public demo.
//!
//! An admin picks one while the switch is off, or the environment names one.
//! A demo reads the people files once and never writes any of them. Its
//! visitors all act as one [`Actor`] of its own kind, who reaches what the
//! demo person reaches and has no sign-in to change anything with.

use serde::Serialize;

use super::device;
use super::*;

/// The sign-in name of the demo person, from the environment. It wins over the
/// one an admin picked.
pub const DEMO_PERSON: &str = "HATCHDOOR_DEMO_PERSON";

/// The value of [`DEMO_PERSON`], where it names anybody.
pub fn named_in(environment: &std::collections::BTreeMap<String, String>) -> Option<String> {
    let name = environment.get(DEMO_PERSON)?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// What a demo starts from.
pub struct DemoStart<'a> {
    pub state_dir: &'a Path,
    pub instance_state: &'a InstanceStateStore,
    pub homes: HomeFolders,
    /// What [`named_in`] found.
    pub named: Option<String>,
    /// The outside sign-in service that the environment names.
    pub service: Option<SignInService>,
    pub rules: SignInRules,
    pub clock: Clock,
}

/// Whom visitors would look around as.
pub(super) enum Picked<'a> {
    Nobody,
    Person(&'a Person),
    /// Somebody who is not here, by the name the environment gives when it did.
    /// A demo does not start then: read as nobody, it would open every Vault.
    Gone(Option<&'a str>),
}

/// Where somebody was made the demo person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickedAt {
    /// In the web app. Their removal leaves nobody picked.
    Here,
    /// In the environment, which goes on naming them after a removal.
    OnServer,
}

/// What the "Public demo" page says about the people of the instance.
#[derive(Debug, Serialize)]
pub struct DemoChoices {
    /// Whom visitors look around as.
    pub person_id: Option<String>,
    /// The name in the environment, which nobody changes in the web app.
    pub named_on_server: Option<String>,
    /// Somebody is picked who is not here, so a demo would not start.
    pub nobody_has_that_name: bool,
    pub people: Vec<Candidate>,
    /// The names of the groups.
    pub groups: Vec<String>,
    /// The name of the outside sign-in service.
    pub service: Option<String>,
    /// The last time this instance was a demo. Never on a demo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_time: Option<PublicTime>,
}

/// Someone an admin can pick, with what visitors would see of them.
#[derive(Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    pub sign_in_name: String,
    pub admin: bool,
    /// Whether they ever signed in.
    pub joined: bool,
    /// The Vaults they can read.
    pub reads: Vec<VaultId>,
    pub agent_keys: usize,
    /// The name of one of those.
    pub an_agent_key: Option<String>,
    pub devices: usize,
    /// The kind of one of those, such as "Firefox on Linux".
    pub a_device: Option<String>,
}

impl PeopleAccess {
    /// The people of a demo. The error is a reason not to start (ADR-63
    /// decision 4).
    pub fn open_for_a_demo(start: DemoStart<'_>) -> Result<Self, String> {
        let state_dir = start.state_dir;
        let mut records = match load_for_a_command(state_dir) {
            Loaded::Usable(records) => *records,
            // An instance from before there were people, or a new one.
            Loaded::Missing => Records::default(),
            Loaded::Damaged(damage) => {
                return Err(format!(
                    "HATCHDOOR_DEMO_MODE=true, and {damage}. Hatchdoor does not guess whom \
                     visitors may look around as, because that could open every Vault. {}",
                    saved_copies::what_to_put_back(state_dir)
                ));
            }
        };
        records.demo_person_on_server = start.named;
        match records.picked_for_a_demo() {
            // Nobody is looked at, so nobody is kept.
            Picked::Nobody => return Ok(Self::of_a_demo(start.clock)),
            Picked::Person(_) => {}
            Picked::Gone(Some(name)) => {
                return Err(format!(
                    "HATCHDOOR_DEMO_MODE=true, and {DEMO_PERSON} is '{name}', a sign-in name \
                     nobody here has. Correct the name, or switch the demo off and pick someone \
                     in Settings, under Security."
                ));
            }
            Picked::Gone(None) => {
                return Err(
                    "HATCHDOOR_DEMO_MODE=true, and the person picked for it is not here any \
                     more. Switch the demo off and pick someone in Settings, under Security."
                        .to_string(),
                );
            }
        }
        records.service = start.service.or(records.service);
        records.rules = start.rules;
        let mut inner = Self::parts(None, None, Some(start.homes), start.clock, Some(records));
        inner.demo = Some(OnADemo {
            reads_from: Some(state_dir.to_path_buf()),
        });
        inner.wrong_guesses = Arc::new(WrongGuesses::as_saved(
            start.instance_state,
            inner.clock.clone(),
        ));
        let people = Self {
            inner: Arc::new(inner),
        };
        people.read_security_events(state_dir);
        Ok(people)
    }

    /// The name the environment gives at an ordinary start. Whether anybody has
    /// it is only asked by a demo, and the "Public demo" page says so before.
    pub fn begin_with_demo_person(&self, named: Option<String>) {
        if let Some(records) = self.on_file().records.as_mut() {
            records.demo_person_on_server = named;
        }
    }

    /// Whether this is a demo, where nobody signs in and nothing changes.
    pub(crate) fn is_a_demo(&self) -> bool {
        self.inner.demo.is_some()
    }

    /// Who every visitor to this demo is. `None` on an ordinary instance, and
    /// on a demo with nobody picked.
    pub fn visitor(&self) -> Option<Actor> {
        self.inner.demo.as_ref()?;
        self.demo_person().map(Actor::visiting_as)
    }

    /// The demo person, whether or not this is a demo now.
    pub fn demo_person(&self) -> Option<PersonRef> {
        let on_file = self.on_file();
        on_file.records.as_ref()?.demo_person().map(person_ref)
    }

    /// For the admin who picks one. `vaults` are the ones on the Vault list.
    pub fn demo_choices(&self, actor: &Actor, vaults: &[VaultId]) -> Result<DemoChoices, Refused> {
        let now = self.inner.clock.now();
        // It reads the disk, so before the people are locked.
        let last_time = self.last_public_time();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(&actor.into(), now)?;
        let picked = records.picked_for_a_demo();
        let candidate = |person: &Person| {
            let keys = records.listed_keys_of(&person.id, now);
            let used = |sign_in: &&SignIn| {
                sign_in.person_id == person.id && !records.has_ended(sign_in, now)
            };
            let sign_ins: Vec<&SignIn> = records.sign_ins.iter().filter(used).collect();
            Candidate {
                id: person.id.clone(),
                sign_in_name: person.sign_in_name.clone(),
                admin: person.admin,
                joined: person.has_joined(),
                reads: (vaults.iter().copied())
                    .filter(|vault| records.reach(&person.id, *vault).level.is_some())
                    .collect(),
                agent_keys: keys.len(),
                an_agent_key: keys.first().map(|key| key.name.clone()),
                devices: sign_ins.len(),
                a_device: (sign_ins.iter())
                    .find_map(|sign_in| device::kind(sign_in.from.device.as_deref()?)),
            }
        };
        Ok(DemoChoices {
            person_id: match &picked {
                Picked::Person(person) => Some(person.id.clone()),
                Picked::Nobody | Picked::Gone(_) => None,
            },
            named_on_server: records.demo_person_on_server.clone(),
            nobody_has_that_name: matches!(picked, Picked::Gone(_)),
            people: (records.people.iter())
                .filter(|person| person.is_here())
                .map(candidate)
                .collect(),
            groups: records
                .groups
                .iter()
                .map(|each| each.name.clone())
                .collect(),
            service: (records.service.as_ref()).map(|service| service.name.clone()),
            last_time,
        })
    }

    /// Pick the person with this `id` for when this instance is a demo, or
    /// nobody. `proof` is as in [`Self::prove`]. No agent does this, so it
    /// takes a signed-in [`Actor`] (ADR-58 decision 17).
    pub async fn pick_demo_person(
        &self,
        actor: &Actor,
        id: Option<String>,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        self.require_admin(&by)?;
        self.on_file()
            .records
            .as_ref()
            .ok_or(Refused::Damaged)?
            .takes_a_demo_person()?;
        self.prove_by(&by, proof, caller.address).await?;
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            if records.demo_person == id {
                return Ok(((), Vec::new()));
            }
            let entry = match &id {
                Some(id) => {
                    let person = records.person(id).ok_or(Refused::NoSuchPerson)?;
                    act.entry(Action::DemoPersonPicked, person)
                }
                None => act.own_entry(Action::DemoPersonUnpicked),
            };
            records.demo_person = id;
            Ok(((), vec![entry]))
        })
        .await
    }
}

impl Records {
    pub(super) fn picked_for_a_demo(&self) -> Picked<'_> {
        if let Some(name) = &self.demo_person_on_server {
            let person = self.person_named(&sign_in_name::key(name));
            return person.map_or(Picked::Gone(Some(name)), Picked::Person);
        }
        match &self.demo_person {
            None => Picked::Nobody,
            Some(id) => self.person(id).map_or(Picked::Gone(None), Picked::Person),
        }
    }

    pub(super) fn demo_person(&self) -> Option<&Person> {
        match self.picked_for_a_demo() {
            Picked::Person(person) => Some(person),
            Picked::Nobody | Picked::Gone(_) => None,
        }
    }

    pub(super) fn is_demo_person(&self, id: &str) -> bool {
        self.demo_person().is_some_and(|person| person.id == id)
    }

    pub(super) fn picked_at(&self, id: &str) -> Option<PickedAt> {
        self.is_demo_person(id)
            .then_some(match self.demo_person_on_server {
                Some(_) => PickedAt::OnServer,
                None => PickedAt::Here,
            })
    }

    /// Whether an admin can pick one here.
    fn takes_a_demo_person(&self) -> Result<(), Refused> {
        match self.demo_person_on_server {
            Some(_) => Err(Refused::DemoPersonSetOnServer),
            None => Ok(()),
        }
    }

    /// What goes with the removal of the person with this `id`: a demo then has
    /// nobody. An agent may not bring that about, because visitors would get
    /// the notes of every Vault (ADR-63 decision 3).
    pub(super) fn unpick_removed(&mut self, id: &str, act: &Act<'_>) -> Option<Entry> {
        (self.demo_person.as_deref() == Some(id)).then(|| {
            self.demo_person = None;
            act.own_entry(Action::DemoPersonUnpicked)
        })
    }

    /// The person an admin picked counts too while the environment names
    /// another: they are the demo person again once it does not.
    pub(super) fn spares_demo_person(&self, by: &Doer, id: &str) -> Result<(), Refused> {
        let is_picked = self.is_demo_person(id) || self.demo_person.as_deref() == Some(id);
        match by {
            Doer::Agent { .. } if is_picked => Err(Refused::NotForAKey),
            _ => Ok(()),
        }
    }
}
