//! Signing in through the outside sign-in service, and the tie between a
//! person here and their account there (ADR-58 decisions 13 and 14).
//!
//! A person makes the tie themselves, from their own page. An account is known
//! by the service's permanent identifier and never by a name or an email
//! address. A stranger gets a page that says so and no person is made.
//!
//! A sign-in there that is no strong one stops half-way until a code from the
//! person's app comes with it, by the same rule as after a password.

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::service_exchange::{Account, Fault, Provider, Purpose, Trip};
use super::sign_in_service::SignInService;
use super::*;

/// How long a browser may take at the service, and how long a sign-in waits
/// half-way for a code.
pub const TRIP_LASTS: Duration = Duration::from_secs(10 * 60);
/// How many of those wait at once, and how many trips that connect an account
/// are remembered. The oldest go first.
const WAITING_KEPT: usize = 100;
/// What the service publishes about itself is asked for again after this long.
const PROVIDER_KEPT: Duration = Duration::from_secs(5 * 60);

/// A person's account at a service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    /// The address of the service it was made with. It opens nothing for any
    /// other.
    pub service: String,
    /// What that service was called at the last sign-in through it.
    pub service_name: String,
    /// The account's permanent identifier there.
    pub account: String,
    /// Its name there at that sign-in, or `None` when the service hides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub added_at: String,
}

/// How a sign-in made through a service came to be.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Through {
    /// The address of the service.
    pub service: String,
    /// The service's code for it, which its sign-out message names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The service vouched for the second step.
    pub strong: bool,
}

/// The tie as its person and the admins read it.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListedTie {
    /// The name of the service.
    pub service: String,
    /// The account name there. Missing when the service hides it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// That service is not connected any more, so it opens nothing for now.
    pub waiting: bool,
}

/// Where a browser goes to sign in at the service, and what it keeps until it
/// comes back.
pub struct Departure {
    pub address: String,
    pub cookie: String,
}

/// What a browser came back with.
#[derive(Default)]
pub struct CameBack {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// What became of a trip that did not fail.
pub enum Arrived {
    SignedIn(NewSignIn),
    CodeNeeded(HalfWayIn),
    /// The account belongs to nobody here.
    Stranger {
        service: String,
        account: Option<String>,
    },
    /// The account is the person's own from now on.
    Tied {
        service: String,
    },
}

/// Someone the service knows, who still has to give a code here.
pub struct HalfWayIn {
    /// What the browser sends along with that code. It opens nothing alone.
    pub cookie: String,
    pub service: String,
    pub sign_in_name: String,
    /// How they signed in there, in the words of the service.
    pub words: Vec<String>,
    /// For someone who has no authenticator app on file.
    pub authenticator: Option<Box<NewAuthenticator>>,
}

/// What they send then.
pub struct CodeAlong {
    pub authenticator_code: Option<String>,
    /// The key they gave their app, from someone who had none.
    pub authenticator_key: Option<String>,
    pub keep: bool,
}

/// A sign-in that waits for a code.
pub(super) struct HalfWay {
    /// Of the code in the cookie.
    fingerprint: String,
    ends_at: SystemTime,
    /// The address of the service.
    service: String,
    account: Account,
}

/// A trip that connects an account. The server remembers whose it is: the
/// browser can be somebody else's by the time it comes back.
pub(super) struct TieTrip {
    mark: String,
    ends_at: SystemTime,
    /// The fingerprint of the sign-in it began with, whose person had proved
    /// that it was them.
    sign_in: String,
}

/// What a service published about itself, for the next trips.
pub(super) struct KeptProvider {
    address: String,
    provider: Provider,
    asked_at: SystemTime,
}

impl PeopleAccess {
    /// Send somebody to the service to sign in. `callback` is where it sends
    /// them back to. `another`: they want to pick another account there.
    pub async fn leave_to_sign_in(
        &self,
        callback: String,
        keep: bool,
        another: bool,
    ) -> Result<Departure, Refused> {
        match self.standing() {
            Standing::Damaged => return Err(Refused::Damaged),
            Standing::NotSetUp => return Err(Refused::NotSetUp),
            Standing::SetUp => {}
        }
        let trip = Trip::new(callback, Purpose::SignIn { keep }).map_err(Refused::Failed)?;
        self.leave(trip, another).await
    }

    /// Send the person of `actor` there to connect their account. `proof` is as
    /// in [`Self::prove`], and holds for the whole trip. `another` is as in
    /// [`Self::leave_to_sign_in`].
    pub async fn leave_to_tie(
        &self,
        actor: &Actor,
        proof: Option<String>,
        callback: String,
        another: bool,
        address: Option<IpAddr>,
    ) -> Result<Departure, Refused> {
        self.prove(actor, proof, address).await?;
        {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let (_, person) = records.behind(actor, self.inner.clock.now())?;
            records.may_tie(person)?;
        }
        let trip = Trip::new(callback, Purpose::Tie).map_err(Refused::Failed)?;
        let begun = TieTrip {
            mark: trip.mark(),
            ends_at: self.inner.clock.now() + TRIP_LASTS,
            sign_in: actor.sign_in().to_string(),
        };
        let left = self.leave(trip, another).await?;
        let mut trips = self.tie_trips();
        trips.push(begun);
        keep_newest(&mut trips, WAITING_KEPT);
        Ok(left)
    }

    /// Whether `actor` began `trip`, which counts once.
    fn end_tie_trip(&self, trip: &Trip, actor: &Actor) -> Result<(), Refused> {
        let now = self.inner.clock.now();
        let mut trips = self.tie_trips();
        trips.retain(|each| each.ends_at > now);
        let mark = trip.mark();
        let theirs = |each: &TieTrip| each.mark == mark && each.sign_in == actor.sign_in();
        let at = trips.iter().position(theirs).ok_or(Refused::DeadTrip)?;
        trips.remove(at);
        Ok(())
    }

    async fn leave(&self, trip: Trip, another: bool) -> Result<Departure, Refused> {
        self.with_a_service_turn(move |people| {
            let service = people.connected_service()?;
            let provider = people.provider(&service)?;
            Ok(Departure {
                address: provider.sign_in_address(&service.client_id, &trip, another),
                cookie: trip.as_cookie(),
            })
        })
        .await
    }

    /// Finish a trip. `cookie` is what [`Departure`] left with the browser, and
    /// `actor` whoever is signed in there now.
    pub async fn come_back(
        &self,
        cookie: Option<String>,
        came: CameBack,
        actor: Option<Actor>,
        caller: Caller,
    ) -> Result<Arrived, Refused> {
        let service = self.connected_service()?;
        let trip = cookie.as_deref().and_then(Trip::from_cookie);
        let trip = trip.ok_or(Refused::DeadTrip)?;
        // One that came without it is told all the same what the service said.
        if (came.state.as_deref()).is_none_or(|state| !trip.has_state(state))
            && (came.error.is_none() || came.state.is_some())
        {
            return Err(Refused::DeadTrip);
        }
        if let Some(error) = &came.error {
            return Err(refused_there(&service, &trip, error, &came));
        }
        let code = came.code.ok_or(Refused::DeadTrip)?;
        let actor = match trip.purpose {
            Purpose::SignIn { .. } => None,
            Purpose::Tie => Some(actor.ok_or(Refused::SignInEnded)?),
        };
        if let Some(actor) = &actor {
            self.end_tie_trip(&trip, actor)?;
        }
        self.with_a_service_turn(move |people| {
            let account = people.provider(&service).and_then(|provider| {
                let now = people.inner.clock.now();
                let account = provider.account_behind(&code, &service, &trip, now);
                account.map_err(|fault| {
                    // The next trip asks again how the service works. A made-up
                    // code says nothing about that.
                    if !matches!(fault, Fault::DeadCode(_)) {
                        *people.kept_provider() = None;
                    }
                    faulty(&service, fault)
                })
            })?;
            match (trip.purpose, actor) {
                (Purpose::SignIn { keep }, _) => people.arrive(&service, account, keep, &caller),
                (Purpose::Tie, None) => Err(Refused::SignInEnded),
                (Purpose::Tie, Some(actor)) => {
                    people.tie(&actor, &service, account, &caller)?;
                    Ok(Arrived::Tied {
                        service: service.name,
                    })
                }
            }
        })
        .await
    }

    /// Sign the owner of `account` in, or stop half-way.
    fn arrive(
        &self,
        service: &SignInService,
        account: Account,
        keep: bool,
        caller: &Caller,
    ) -> Result<Arrived, Refused> {
        let Some(person) = self.tied_to(&service.address, &account.id) else {
            return Ok(Arrived::Stranger {
                service: service.name.clone(),
                account: account.label,
            });
        };
        let nothing_along = CodeAlong {
            authenticator_code: None,
            authenticator_key: None,
            keep,
        };
        let made = self.sign_in_tied(&person, &service.address, &account, &nothing_along, caller);
        let authenticator = match made {
            Err(Refused::CodeNeeded) => None,
            Err(Refused::AuthenticatorNeeded(offered)) => Some(offered),
            made => return made.map(Arrived::SignedIn),
        };
        let cookie = fingerprint::new_code().map_err(Refused::Failed)?;
        let words = account.words.clone();
        let now = self.inner.clock.now();
        let mut waiting = self.half_way();
        waiting.retain(|each| each.ends_at > now);
        waiting.push(HalfWay {
            fingerprint: fingerprint::of_code(&cookie),
            ends_at: now + TRIP_LASTS,
            service: service.address.clone(),
            account,
        });
        keep_newest(&mut waiting, WAITING_KEPT);
        Ok(Arrived::CodeNeeded(HalfWayIn {
            cookie,
            service: service.name.clone(),
            sign_in_name: person.sign_in_name,
            words,
            authenticator,
        }))
    }

    /// Go on from [`Arrived::CodeNeeded`] with a code from the person's app.
    pub async fn sign_in_with_the_code(
        &self,
        cookie: Option<String>,
        given: CodeAlong,
        caller: Caller,
    ) -> Result<NewSignIn, Refused> {
        let cookie = fingerprint::of_code(&cookie.ok_or(Refused::DeadTrip)?);
        let (service, account) = {
            let now = self.inner.clock.now();
            let waiting = self.half_way();
            let mut waiting = waiting.iter();
            let found = waiting.find(|each| each.fingerprint == cookie && each.ends_at > now);
            let found = found.ok_or(Refused::DeadTrip)?;
            (found.service.clone(), found.account.clone())
        };
        let person = self.tied_to(&service, &account.id);
        let person = person.ok_or(Refused::DeadTrip)?;
        let attempt = self.try_to_sign_in(&person.sign_in_name, &caller)?;
        self.off_the_async_threads(move |people| {
            let made = people.sign_in_tied(&person, &service, &account, &given, &caller);
            // As after a password: not the code of an app they are adding.
            if matches!(made, Err(Refused::WrongCode(WrongCode::Wrong)))
                && person.authenticator.is_some()
            {
                attempt.was(Wrong::Code, Some(&person.id));
            }
            if made.is_ok() {
                people.half_way().retain(|each| each.fingerprint != cookie);
            }
            made
        })
        .await?
    }

    /// Sign `person` in through the service at `service`, where they hold
    /// `account`. Without a strong word it takes the code of their app, unless
    /// an admin excused them and they have none.
    fn sign_in_tied(
        &self,
        person: &Person,
        service: &str,
        account: &Account,
        given: &CodeAlong,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let strong = {
            let connected = self.connected_service()?;
            connected.address == service && connected.is_strong(&account.words)
        };
        let through = Through {
            service: service.to_string(),
            session: account.session.clone(),
            strong,
        };
        self.sign_in_person(person, given.keep, Some(through), caller, |records, act| {
            // An admin can have changed the service meanwhile, and the person
            // can have removed their tie.
            let connected = records.service.clone();
            let connected = connected.filter(|connected| connected.address == service);
            let connected = connected.ok_or(Refused::DeadTrip)?;
            let rules = records.rules;
            let here = records.person_mut(&person.id).ok_or(Refused::DeadTrip)?;
            let tie = here.ways_in.iter_mut().find_map(|way| match way {
                WayIn::Tie(tie) if tie.is_for(service, &account.id) => Some(tie),
                _ => None,
            });
            let tie = tie.ok_or(Refused::DeadTrip)?;
            tie.label.clone_from(&account.label);
            tie.service_name.clone_from(&connected.name);
            if strong {
                return Ok(act.only(Action::SignedIn));
            }
            let code = given.authenticator_code.as_deref();
            if let Some(app) = &mut here.authenticator {
                app.take(code.ok_or(Refused::CodeNeeded)?, act.now)
                    .map_err(Refused::WrongCode)?;
                return Ok(act.only(Action::SignedIn));
            }
            if !rules.needs_code(here) && given.authenticator_key.is_none() {
                return Ok(act.only(Action::SignedIn));
            }
            self.add_authenticator_at_sign_in(here, given.authenticator_key.as_deref(), code, act)
        })
    }

    /// Connect `account` to the person of `actor`, who proved that it was them
    /// before the trip.
    fn tie(
        &self,
        actor: &Actor,
        service: &SignInService,
        account: Account,
        caller: &Caller,
    ) -> Result<(), Refused> {
        self.change(Unsaved::Undone, |records| {
            let now = self.inner.clock.now();
            let connected = records.service.as_ref();
            if connected.is_none_or(|connected| connected.address != service.address) {
                return Err(Refused::DeadTrip);
            }
            let (_, person) = records.behind(actor, now)?;
            records.may_tie(person)?;
            let owner = records.owner_of(&service.address, &account.id);
            if owner.is_some_and(|owner| owner.id != person.id) {
                return Err(Refused::AccountTaken(service.name.clone()));
            }
            let tie = Tie {
                service: service.address.clone(),
                service_name: service.name.clone(),
                account: account.id,
                label: account.label,
                added_at: written_time(now),
            };
            records.change_tie(actor, caller, Some(tie), now)
        })
    }

    /// Take the tie of the person of `actor` off file. The devices that came in
    /// through it are signed out, except the one this came from.
    pub async fn untie(&self, actor: &Actor, caller: Caller) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            people.change(Unsaved::Undone, |records| {
                let now = people.inner.clock.now();
                records.proved(&actor, now)?;
                records.change_tie(&actor, &caller, None, now)
            })
        })
        .await?
    }

    fn tied_to(&self, service: &str, account: &str) -> Option<Person> {
        let on_file = self.on_file();
        on_file
            .records
            .as_ref()?
            .owner_of(service, account)
            .cloned()
    }

    fn connected_service(&self) -> Result<SignInService, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.service.clone().ok_or(Refused::NoService)
    }

    /// How the service works, asked again when that was a while ago. Waits for
    /// the network.
    fn provider(&self, service: &SignInService) -> Result<Provider, Refused> {
        let now = self.inner.clock.now();
        if let Some(kept) = &*self.kept_provider()
            && kept.address == service.address
            && now
                .duration_since(kept.asked_at)
                .is_ok_and(|passed| passed < PROVIDER_KEPT)
        {
            return Ok(kept.provider.clone());
        }
        let provider = Provider::discover(&service.address);
        let provider = provider.map_err(|fault| faulty(service, fault))?;
        self.keep_provider(&service.address, provider.clone());
        Ok(provider)
    }

    pub(super) fn keep_provider(&self, address: &str, provider: Provider) {
        *self.kept_provider() = Some(KeptProvider {
            address: address.to_string(),
            provider,
            asked_at: self.inner.clock.now(),
        });
    }

    fn kept_provider(&self) -> MutexGuard<'_, Option<KeptProvider>> {
        let kept = self.inner.provider.lock();
        kept.unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn tie_trips(&self) -> MutexGuard<'_, Vec<TieTrip>> {
        let trips = self.inner.tie_trips.lock();
        trips.unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn half_way(&self) -> MutexGuard<'_, Vec<HalfWay>> {
        let waiting = self.inner.half_way.lock();
        waiting.unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The refusal for a service that failed. The log has the reason.
fn faulty(service: &SignInService, fault: Fault) -> Refused {
    let name = service.name.clone();
    match fault {
        Fault::NoAnswer(reason) => {
            tracing::warn!("The sign-in service '{name}' cannot be reached: {reason}");
            Refused::ServiceDown(name)
        }
        Fault::NoService(reason) | Fault::Untrusted(reason) => {
            tracing::warn!(
                "The sign-in service '{name}' gave an answer that will not do: {reason}"
            );
            Refused::ServiceNotTrusted(name)
        }
        Fault::AnswersAs(other) => {
            tracing::warn!(
                "The sign-in service '{name}' says that its address is '{other}', and it is \
                 connected as '{}'",
                service.address
            );
            Refused::ServiceNotTrusted(name)
        }
        Fault::DeadCode(reason) => {
            tracing::warn!("The sign-in service '{name}' did not take a code: {reason}");
            Refused::DeadTrip
        }
    }
}

/// The refusal for a browser the service sent back with an `error`.
fn refused_there(service: &SignInService, trip: &Trip, error: &str, came: &CameBack) -> Refused {
    let clean = |text: &str| crate::instance_state::clean_line(text, 300).unwrap_or_default();
    let name = service.name.clone();
    tracing::warn!(
        error = clean(error),
        description = clean(came.error_description.as_deref().unwrap_or_default()),
        "The sign-in service '{name}' signed nobody in"
    );
    // Pocket ID says this of an app at an http:// address until its operator
    // allows one. Nothing else we send could be invalid only there.
    if error == "invalid_request" && trip.is_over_plain_http() {
        Refused::ServiceRefusesAddress(name)
    } else {
        Refused::ServiceRefused(name)
    }
}

impl Tie {
    fn is_for(&self, service: &str, account: &str) -> bool {
        self.service == service && self.account == account
    }
}

impl Person {
    pub(super) fn tie(&self) -> Option<&Tie> {
        self.ways_in.iter().find_map(|way| match way {
            WayIn::Tie(tie) => Some(tie),
            WayIn::Password { .. } => None,
        })
    }

    /// Their tie, when it is with this service.
    pub(super) fn tie_with(&self, service: Option<&SignInService>) -> Option<&Tie> {
        self.tie()
            .filter(|tie| service.is_some_and(|service| service.address == tie.service))
    }
}

impl Records {
    fn owner_of(&self, service: &str, account: &str) -> Option<&Person> {
        self.people.iter().find(|person| {
            person.is_here() && person.tie().is_some_and(|tie| tie.is_for(service, account))
        })
    }

    /// Whether the person has something to sign in with today. A tie that waits
    /// for its service is nothing.
    pub(super) fn gets_in(&self, person: &Person) -> bool {
        person.password_fingerprint().is_some() || person.tie_with(self.service.as_ref()).is_some()
    }

    fn may_tie(&self, person: &Person) -> Result<(), Refused> {
        let service = self.service.as_ref().ok_or(Refused::NoService)?;
        match person.tie_with(Some(service)) {
            Some(_) => Err(Refused::TiedAlready(service.name.clone())),
            None => Ok(()),
        }
    }

    pub(super) fn listed_tie_of(&self, person: &Person) -> Option<ListedTie> {
        let tie = person.tie()?;
        let current = (self.service.as_ref()).filter(|service| service.address == tie.service);
        Some(ListedTie {
            service: current
                .map_or(&tie.service_name, |service| &service.name)
                .clone(),
            account: tie.label.clone(),
            waiting: current.is_none(),
        })
    }

    /// Give the person of `actor` this tie, in place of one that waits, or take
    /// theirs away.
    fn change_tie(
        &mut self,
        actor: &Actor,
        caller: &Caller,
        new: Option<Tie>,
        now: SystemTime,
    ) -> Result<Vec<Entry>, Refused> {
        let (_, person) = self.behind(actor, now)?;
        let listed = self.listed_tie_of(person).map(|tie| tie.service);
        let before = person.tie().map(|tie| tie.service.clone());
        let is_new = new.is_some();
        let name = match &new {
            Some(tie) => tie.service_name.clone(),
            None => listed.ok_or(Refused::NoTie)?,
        };
        let change = |person: &mut Person, _| {
            person.ways_in.retain(|way| !matches!(way, WayIn::Tie(_)));
            person.ways_in.extend(new.map(WayIn::Tie));
            Ok(if is_new {
                (Action::TieMade, NoticeOf::TieMade)
            } else {
                (Action::TieRemoved, NoticeOf::TieRemoved)
            })
        };
        let mut entries = self.change_ways_in(actor, caller, false, change, now)?;
        let id = &actor.person().id;
        let person = self.person_mut(id).ok_or(Refused::SignInEnded)?;
        if let Some(notice) = person.notices.last_mut() {
            notice.service = Some(name.clone());
        }
        let signed_out = self.sign_out(id, |each| {
            each.fingerprint != actor.sign_in()
                && (each.through.as_ref()).is_some_and(|it| Some(&it.service) == before.as_ref())
        });
        for entry in &mut entries {
            entry.service = Some(name.clone());
            entry.signed_out.clone_from(&signed_out);
        }
        Ok(entries)
    }
}
