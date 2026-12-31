//! Signing in through the outside sign-in service, and the tie between a
//! person here and their account there (ADR-58 decisions 13 and 14).
//!
//! A person makes the tie themselves, from their own page or on the setup or
//! invite link that is for them. An account is known by the service's permanent
//! identifier and never by a name or an email address. A stranger gets a page
//! that says so and no person is made.
//!
//! A sign-in there that is no strong one stops half-way until a code from the
//! person's app comes with it, by the same rule as after a password.

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::service_exchange::{Account, Asking, Fault, Provider, Purpose, Trip};
use super::sign_in_service::SignInService;
use super::*;

/// How long a browser may take at the service, and how long a sign-in waits
/// half-way for a code.
pub const TRIP_LASTS: Duration = Duration::from_secs(10 * 60);
/// How many of those wait at once, and how many trips with an [`Errand`] are
/// remembered. The oldest go first.
const WAITING_KEPT: usize = 100;
/// How many of those trips one sign-in or one link has under way, so that
/// nobody pushes out the trips of others.
const TRIPS_EACH: usize = 5;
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
    /// The account's permanent identifier there. The person can have removed
    /// their tie since.
    #[serde(default)]
    pub account: String,
    /// The service's code for it, which its sign-out message names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// When the service vouched for it, in seconds by the clock there.
    #[serde(default)]
    pub issued_at: u64,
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
    /// The person showed that it is them, as with [`PeopleAccess::prove`].
    Proved {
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
#[derive(Default)]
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
    /// The link they came in on, or `None` for someone the account is tied to.
    link: Option<ServiceLink>,
}

/// The one-time link on which someone chose the service, by its code. No
/// browser gets to keep it.
#[derive(Clone)]
pub(super) enum ServiceLink {
    Setup { code: String, sign_in_name: String },
    Invite { code: String },
}

impl ServiceLink {
    fn code(&self) -> &str {
        match self {
            Self::Setup { code, .. } | Self::Invite { code } => code,
        }
    }
}

/// What a trip is for, when that is more than to sign in.
#[derive(Clone)]
enum Errand {
    /// Connect the account to the person with the sign-in of this fingerprint,
    /// who had proved that it was them. The browser can be somebody else's by
    /// the time it comes back.
    Tie { sign_in: String },
    /// Take a fresh sign-in at the service as proof for that same sign-in, on a
    /// trip that began at `left_at`.
    Prove {
        sign_in: String,
        left_at: SystemTime,
    },
    /// Give whoever holds a link their way in.
    Enter(ServiceLink),
}

impl Errand {
    /// The sign-in or the link it began from.
    fn begun_from(&self) -> &str {
        match self {
            Self::Tie { sign_in } | Self::Prove { sign_in, .. } => sign_in,
            Self::Enter(link) => link.code(),
        }
    }
}

/// A trip the server remembers.
pub(super) struct ErrandTrip {
    mark: String,
    ends_at: SystemTime,
    errand: Errand,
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
        self.leave(trip, asking_for(another)).await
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
        let sign_in = actor.sign_in().to_string();
        self.leave_on(Errand::Tie { sign_in }, callback, asking_for(another))
            .await
    }

    /// Send the person of `actor` there to sign in once more, as the proof before
    /// a sensitive change. For someone with no authenticator app: it is all that
    /// a person without a password has, and one who forgot theirs has it too.
    pub async fn leave_to_prove(
        &self,
        actor: &Actor,
        callback: String,
    ) -> Result<Departure, Refused> {
        let left_at = self.inner.clock.now();
        {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let (_, person) = records.behind(actor, left_at)?;
            records.proves_at_the_service(person)?;
        }
        let sign_in = actor.sign_in().to_string();
        let errand = Errand::Prove { sign_in, left_at };
        self.leave_on(errand, callback, Asking::FreshSignIn).await
    }

    /// Send whoever holds the setup link with this `code` there, to become the
    /// first admin through the service. `another` is as in
    /// [`Self::leave_to_sign_in`].
    pub async fn leave_to_set_up(
        &self,
        code: String,
        sign_in_name: String,
        callback: String,
        another: bool,
        address: Option<IpAddr>,
    ) -> Result<Departure, Refused> {
        self.check_setup_code(code.clone(), address).await?;
        let sign_in_name = accept_name(&sign_in_name)?;
        let link = ServiceLink::Setup { code, sign_in_name };
        self.leave_on(Errand::Enter(link), callback, asking_for(another))
            .await
    }

    /// The same for the person an invite link is for.
    pub async fn leave_to_join(
        &self,
        code: String,
        callback: String,
        another: bool,
        address: Option<IpAddr>,
    ) -> Result<Departure, Refused> {
        self.check_invite(&code, address)?;
        let link = ServiceLink::Invite { code };
        self.leave_on(Errand::Enter(link), callback, asking_for(another))
            .await
    }

    async fn leave_on(
        &self,
        errand: Errand,
        callback: String,
        asking: Asking,
    ) -> Result<Departure, Refused> {
        let trip = Trip::new(callback, Purpose::Errand).map_err(Refused::Failed)?;
        let begun = ErrandTrip {
            mark: trip.mark(),
            ends_at: self.inner.clock.now() + TRIP_LASTS,
            errand,
        };
        let left = self.leave(trip, asking).await?;
        let mut trips = self.errand_trips();
        let is_theirs = |each: &ErrandTrip| each.errand.begun_from() == begun.errand.begun_from();
        if trips.iter().filter(|each| is_theirs(each)).count() >= TRIPS_EACH
            && let Some(oldest) = trips.iter().position(is_theirs)
        {
            trips.remove(oldest);
        }
        trips.push(begun);
        keep_newest(&mut trips, WAITING_KEPT);
        Ok(left)
    }

    /// What `trip` was for, which counts once. `actor` is whoever is signed in
    /// to the browser now, and only the person who began it can end it.
    fn end_errand(&self, trip: &Trip, actor: Option<&Actor>) -> Result<Errand, Refused> {
        let now = self.inner.clock.now();
        let mut trips = self.errand_trips();
        trips.retain(|each| each.ends_at > now);
        let mark = trip.mark();
        let at = trips.iter().position(|each| each.mark == mark);
        let at = at.ok_or(Refused::DeadTrip)?;
        if let Errand::Tie { sign_in } | Errand::Prove { sign_in, .. } = &trips[at].errand
            && actor.ok_or(Refused::SignInEnded)?.sign_in() != sign_in
        {
            return Err(Refused::DeadTrip);
        }
        Ok(trips.remove(at).errand)
    }

    async fn leave(&self, trip: Trip, asking: Asking) -> Result<Departure, Refused> {
        self.with_a_service_turn(move |people| {
            let service = people.connected_service()?;
            let provider = people.provider(&service)?;
            Ok(Departure {
                address: provider.sign_in_address(&service.client_id, &trip, asking),
                cookie: trip.as_cookie(),
            })
        })
        .await
    }

    /// Finish a trip. `cookie` is what [`Departure`] left with the browser, and
    /// `actor` whoever is signed in there now. `vaults` is as in
    /// [`Self::finish_setup`].
    pub async fn come_back(
        &self,
        cookie: Option<String>,
        came: CameBack,
        actor: Option<Actor>,
        vaults: impl FnOnce() -> Vec<VaultId> + Send + 'static,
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
        let errand = match trip.purpose {
            Purpose::SignIn { .. } => None,
            Purpose::Errand => Some(self.end_errand(&trip, actor.as_ref())?),
        };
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
            match errand {
                None => {
                    let keep = matches!(trip.purpose, Purpose::SignIn { keep: true });
                    people.arrive(&service, account, keep, &caller)
                }
                Some(Errand::Enter(link)) => {
                    people.arrive_on_a_link(&service, account, link, vaults, &caller)
                }
                Some(Errand::Prove { left_at, .. }) => {
                    let actor = actor.ok_or(Refused::SignInEnded)?;
                    people.prove_through(&actor, &service, &account, left_at)?;
                    Ok(Arrived::Proved {
                        service: service.name,
                    })
                }
                Some(Errand::Tie { .. }) => {
                    let actor = actor.ok_or(Refused::SignInEnded)?;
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
        self.stop_half_way(service, account, person.sign_in_name, authenticator, None)
    }

    /// The same for someone the account is not tied to yet, who holds `link`.
    fn arrive_on_a_link(
        &self,
        service: &SignInService,
        account: Account,
        link: ServiceLink,
        vaults: impl FnOnce() -> Vec<VaultId>,
        caller: &Caller,
    ) -> Result<Arrived, Refused> {
        let nothing_along = CodeAlong::default();
        let made = self.enter(
            &link,
            &service.address,
            &account,
            &nothing_along,
            vaults,
            caller,
        );
        let (sign_in_name, offered) = match made {
            Err((name, Refused::AuthenticatorNeeded(offered))) => (name, offered),
            made => {
                return made.map(Arrived::SignedIn).map_err(|(_, refused)| refused);
            }
        };
        self.stop_half_way(service, account, sign_in_name, Some(offered), Some(link))
    }

    fn stop_half_way(
        &self,
        service: &SignInService,
        account: Account,
        sign_in_name: String,
        authenticator: Option<Box<NewAuthenticator>>,
        link: Option<ServiceLink>,
    ) -> Result<Arrived, Refused> {
        let cookie = fingerprint::new_code().map_err(Refused::Failed)?;
        let words = account.words.clone();
        let now = self.inner.clock.now();
        let known_by = fingerprint::of_code(&cookie);
        {
            let mut waiting = self.half_way();
            waiting.retain(|each| each.ends_at > now);
            waiting.push(HalfWay {
                fingerprint: known_by.clone(),
                ends_at: now + TRIP_LASTS,
                service: service.address.clone(),
                account: account.clone(),
                link,
            });
            keep_newest(&mut waiting, WAITING_KEPT);
        }
        // Looked at once it waits, so that a message now finds it either way.
        let session = account.session.as_deref();
        if self.is_signed_out_there(&service.address, &account.id, session, account.issued_at) {
            (self.half_way()).retain(|each| each.fingerprint != known_by);
            return Err(Refused::ServiceRefused(service.name.clone()));
        }
        Ok(Arrived::CodeNeeded(HalfWayIn {
            cookie,
            service: service.name.clone(),
            sign_in_name,
            words,
            authenticator,
        }))
    }

    /// Go on from [`Arrived::CodeNeeded`] with a code from the person's app.
    /// `vaults` is as in [`Self::finish_setup`].
    pub async fn sign_in_with_the_code(
        &self,
        cookie: Option<String>,
        given: CodeAlong,
        vaults: impl FnOnce() -> Vec<VaultId> + Send + 'static,
        caller: Caller,
    ) -> Result<NewSignIn, Refused> {
        let cookie = fingerprint::of_code(&cookie.ok_or(Refused::DeadTrip)?);
        let (service, account, link) = {
            let now = self.inner.clock.now();
            let waiting = self.half_way();
            let mut waiting = waiting.iter();
            let found = waiting.find(|each| each.fingerprint == cookie && each.ends_at > now);
            let found = found.ok_or(Refused::DeadTrip)?;
            (
                found.service.clone(),
                found.account.clone(),
                found.link.clone(),
            )
        };
        if let Some(link) = link {
            let entered = self.off_the_async_threads(move |people| {
                let made = people.enter(&link, &service, &account, &given, vaults, &caller);
                if made.is_ok() {
                    people.half_way().retain(|each| each.fingerprint != cookie);
                }
                made.map_err(|(_, refused)| refused)
            });
            return entered.await?;
        }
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
        let through = self.through(service, account)?;
        let strong = through.strong;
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

    /// How a sign-in as `account` at the service at `service` came to be.
    fn through(&self, service: &str, account: &Account) -> Result<Through, Refused> {
        let connected = self.connected_service()?;
        Ok(Through {
            service: service.to_string(),
            account: account.id.clone(),
            session: account.session.clone(),
            issued_at: account.issued_at,
            strong: connected.address == service && connected.is_strong(&account.words),
        })
    }

    /// Give whoever holds `link` their way in, `account` at the service at
    /// `service`, and sign them in. They hold no password. Without a strong word
    /// they add an authenticator app, unless an admin excused them. Nobody asks
    /// them about staying signed in, so the sign-in ends after a day without
    /// use. A refusal comes with their sign-in name, once that is known.
    fn enter(
        &self,
        link: &ServiceLink,
        service: &str,
        account: &Account,
        given: &CodeAlong,
        vaults: impl FnOnce() -> Vec<VaultId>,
        caller: &Caller,
    ) -> Result<NewSignIn, (String, Refused)> {
        let code = link.code();
        let nameless = |refused| (String::new(), refused);
        let holder = match link {
            ServiceLink::Setup { sign_in_name, .. } => self
                .setup_code_is_good(self.standing(), code)
                .map(|()| (sign_in_name.clone(), None)),
            ServiceLink::Invite { .. } => {
                self.invited_person(code).map(|(person, may_do_without)| {
                    (person.sign_in_name.clone(), Some((person, may_do_without)))
                })
            }
        };
        let holder = self.counting_dead_links(holder, code, caller.address);
        let (sign_in_name, invited) = holder.map_err(nameless)?;
        let refused = |refused| (sign_in_name.clone(), refused);
        let through = self.through(service, account).map_err(refused)?;
        let tie = self.fresh_tie(service, account).map_err(refused)?;
        let excused = invited
            .as_ref()
            .is_some_and(|(_, may_do_without)| *may_do_without);
        let goes_without = through.strong || (excused && given.authenticator_key.is_none());
        let authenticator = (!goes_without).then(|| {
            let (key, code) = (&given.authenticator_key, &given.authenticator_code);
            self.new_authenticator(key.as_deref(), code.as_deref(), &sign_in_name)
        });
        let way_in = FirstWayIn {
            way_in: WayIn::Tie(tie),
            authenticator: authenticator.transpose().map_err(refused)?,
            through: Some(through),
            keep: false,
        };
        let made = match &invited {
            None => self.add_first_admin(code, &sign_in_name, way_in, vaults, caller),
            Some((person, _)) => self.let_in(code, person, way_in, caller),
        };
        self.counting_dead_links(made, code, caller.address)
            .map_err(refused)
    }

    /// The tie of somebody new with `account`, which nobody here has.
    fn fresh_tie(&self, service: &str, account: &Account) -> Result<Tie, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let connected = records.service.as_ref();
        let connected = connected.filter(|connected| connected.address == service);
        let tie = Tie {
            service: service.to_string(),
            service_name: connected.ok_or(Refused::DeadTrip)?.name.clone(),
            account: account.id.clone(),
            label: account.label.clone(),
            added_at: written_time(self.inner.clock.now()),
        };
        records.is_free(&tie)?;
        Ok(tie)
    }

    /// Take a sign-in as `account`, on a trip that began at `left_at`, as proof
    /// that it is the person of `actor`.
    fn prove_through(
        &self,
        actor: &Actor,
        service: &SignInService,
        account: &Account,
        left_at: SystemTime,
    ) -> Result<(), Refused> {
        self.change(Unsaved::Undone, |records| {
            let now = self.inner.clock.now();
            let (_, person) = records.behind(actor, now)?;
            // Any of it can have changed during the trip.
            let tie = records.proves_at_the_service(person)?;
            if !tie.is_for(&service.address, &account.id) {
                return Err(Refused::AnotherAccount(service.name.clone()));
            }
            if !account.is_signed_in_since(left_at, now) {
                return Err(Refused::NotFresh(service.name.clone()));
            }
            // As at a sign-in, which would ask for a code now.
            if records.rules.needs_code(person) && !service.is_strong(&account.words) {
                return Err(Refused::WeakProof(service.name.clone()));
            }
            records.sign_in_of(actor)?.proved_at = Some(written_time(now));
            // Not a change to anything, so the record has no entry.
            Ok(Vec::new())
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

    /// Take the tie of somebody else off file, also when it is their only way in,
    /// and end the sign-ins made through it. `proof` is as in [`Self::prove`].
    pub async fn untie_person(
        &self,
        by: impl Into<Doer>,
        id: String,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = by.into();
        self.require_admin_over(&by, &id)?;
        self.prove_by(&by, proof, caller.address).await?;
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            records.spares_admins(act.by, &id)?;
            let person = records.person(&id).ok_or(Refused::NoSuchPerson)?;
            let listed = records.listed_tie_of(person);
            let service = person.tie().map(|tie| tie.service.clone());
            let Some(name) = listed.map(|tie| tie.service) else {
                return Ok(((), Vec::new()));
            };
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            person.ways_in.retain(|way| !matches!(way, WayIn::Tie(_)));
            let admin = act.by.named_person()?.sign_in_name.clone();
            // As for an authenticator app.
            let nowhere = CameFrom::default();
            person.tell(NoticeOf::TieRemoved, Some(admin), "", &nowhere, act.now)?;
            if let Some(notice) = person.notices.last_mut() {
                notice.service = Some(name.clone());
            }
            let mut entry = act.entry(Action::TieRemoved, person);
            entry.service = Some(name);
            entry.signed_out = records.sign_out(&id, |each| {
                (each.through.as_ref()).is_some_and(|it| Some(&it.service) == service.as_ref())
            });
            Ok(((), vec![entry]))
        })
        .await
    }

    fn tied_to(&self, service: &str, account: &str) -> Option<Person> {
        let on_file = self.on_file();
        on_file
            .records
            .as_ref()?
            .owner_of(service, account)
            .cloned()
    }

    /// The browsers of the sign-ins that `ends` picks, by the address of the
    /// service and the account, start over instead of giving a code.
    pub(super) fn end_half_way(&self, ends: impl Fn(&str, &Account) -> bool) {
        self.half_way()
            .retain(|each| !ends(&each.service, &each.account));
    }

    pub(super) fn connected_service(&self) -> Result<SignInService, Refused> {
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

    fn errand_trips(&self) -> MutexGuard<'_, Vec<ErrandTrip>> {
        let trips = self.inner.errand_trips.lock();
        trips.unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn half_way(&self) -> MutexGuard<'_, Vec<HalfWay>> {
        let waiting = self.inner.half_way.lock();
        waiting.unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// `another`: they want to pick another account there.
fn asking_for(another: bool) -> Asking {
    if another {
        Asking::AnotherAccount
    } else {
        Asking::Nothing
    }
}

/// The refusal for a service that failed. The log has the reason.
pub(super) fn faulty(service: &SignInService, fault: Fault) -> Refused {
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

    /// Whether `tie`, of somebody who comes in on a link, is with the service of
    /// today and an account that nobody here has.
    pub(super) fn is_free(&self, tie: &Tie) -> Result<(), Refused> {
        let connected = self.service.as_ref();
        if connected.is_none_or(|connected| connected.address != tie.service) {
            return Err(Refused::DeadTrip);
        }
        match self.owner_of(&tie.service, &tie.account) {
            Some(_) => Err(Refused::AccountTakenOnALink(tie.service_name.clone())),
            None => Ok(()),
        }
    }

    /// Whether the person has something to sign in with today. A tie that waits
    /// for its service is nothing.
    pub(super) fn gets_in(&self, person: &Person) -> bool {
        person.password_fingerprint().is_some() || person.tie_with(self.service.as_ref()).is_some()
    }

    /// The tie of a person who can prove that it is them with a fresh sign-in at
    /// the service. The refusal says what they have instead.
    fn proves_at_the_service<'a>(&self, person: &'a Person) -> Result<&'a Tie, Refused> {
        let tie = person.tie_with(self.service.as_ref());
        tie.filter(|_| person.authenticator.is_none())
            .ok_or_else(|| self.proof_of(person))
    }

    /// The refusal that names the proof this person gives.
    pub(super) fn proof_of(&self, person: &Person) -> Refused {
        if person.authenticator.is_some() {
            return Refused::ProofNeeded;
        }
        if person.password_fingerprint().is_some() {
            return Refused::PasswordProofNeeded;
        }
        let service = self.service.as_ref();
        match service.filter(|_| person.tie_with(service).is_some()) {
            Some(service) => Refused::ServiceProofNeeded(service.name.clone()),
            None => Refused::NoProofPossible,
        }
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
