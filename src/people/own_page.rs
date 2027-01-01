//! A person's own page: how they sign in, where they are signed in, and what
//! happened to either while they were away.
//!
//! Each change here asks first for proof that it is really them (ADR-58
//! decision 6), because whoever finds a computer signed in could otherwise
//! take the account over. [`PeopleAccess::prove`] takes the proof and the
//! change itself checks that it stands, with [`Records::proved`]. A later
//! sensitive change does the same two things.

use std::time::{Duration, SystemTime};

use serde::Serialize;

use super::activity::SignedOut;
use super::device::{self, Place};
use super::tie::ListedTie;
use super::*;
use crate::home_folders::{PeopleFolder, SetupToAdd};

/// How long one proof counts, on the device it was given on.
const PROOF_LASTS: Duration = Duration::from_secs(15 * 60);

/// What the page shows.
#[derive(Debug, Serialize)]
pub struct OwnPage {
    pub sign_in_name: String,
    pub admin: bool,
    /// The other admins, whom a person can turn to.
    pub other_admins: Vec<String>,
    pub home_folders: HomeFoldersHere,
    /// `None` for a person who has none.
    pub password: Option<OwnPassword>,
    /// `None` for a person who has none. Their password then proves that it is
    /// them, or a fresh sign-in at the outside service.
    pub authenticator: Option<OwnAuthenticator>,
    /// Their account at an outside sign-in service.
    pub tie: Option<ListedTie>,
    /// The name of the service that is connected here, tied or not.
    pub sign_in_service: Option<String>,
    /// Whether this person has to have one. An admin can excuse everyone who
    /// is not an admin.
    pub code_needed: bool,
    /// Until when a change asks for no proof on this device.
    pub proved_until: Option<String>,
    /// This device first, then the one used last.
    pub sign_ins: Vec<OwnSignIn>,
    /// In the order they were made.
    pub agent_keys: Vec<ListedKey>,
    /// What happened since the person was last here, oldest first.
    pub notices: Vec<OwnNotice>,
}

/// Whether people can have Vaults of their own here (ADR-60). What it takes
/// where they cannot is for the admins.
#[derive(Debug, Default, Serialize)]
pub struct HomeFoldersHere {
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_add: Option<SetupToAdd>,
    /// The Vaults that are where the home folders go.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub in_the_way: Vec<VaultInTheWay>,
}

#[derive(Debug, Serialize)]
pub struct VaultInTheWay {
    pub vault_id: VaultId,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct OwnPassword {
    /// `None` while it is the one they began with.
    pub changed_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OwnAuthenticator {
    pub added_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OwnSignIn {
    pub id: String,
    pub this_device: bool,
    #[serde(flatten)]
    pub device: Device,
    pub way_in: String,
    pub signed_in_at: String,
    pub last_used_at: String,
    /// "Keep me signed in on this device". Without it, a day without use ends
    /// the sign-in before `ends_at`.
    pub kept: bool,
    pub ends_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OwnNotice {
    pub id: String,
    pub what: NoticeOf,
    pub at: String,
    /// The admin behind it, where one was.
    pub by: Option<String>,
    /// The name of the agent key that did it, where that was an agent of the
    /// person's own. `by` is then the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_agent: Option<String>,
    /// The same for two notices about one device. Its kind and address do not
    /// tell that: behind a proxy every address is the proxy's.
    pub device_id: String,
    /// The agent key it is about, as it was then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<NoticedKey>,
    /// The outside sign-in service it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// When this instance was a public demo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_demo: Option<PublicTime>,
    #[serde(flatten)]
    pub device: Device,
}

/// A device as a person can recognise it.
#[derive(Debug, Serialize)]
pub struct Device {
    /// "Firefox on Linux", or `None` when it did not say.
    pub device: Option<String>,
    pub address: Option<String>,
    pub place: Option<Place>,
}

impl Device {
    fn of(from: &CameFrom) -> Self {
        Self {
            device: from.device.as_deref().and_then(device::kind),
            address: from.address.clone(),
            place: Place::of(from.address.as_deref(), from.through_proxy),
        }
    }
}

/// What someone sends to change their password.
pub struct NewPassword {
    pub current: String,
    pub new: String,
    pub sign_out_others: bool,
}

/// What someone sends to stop using a code: a password long enough to stand
/// alone.
pub struct PasswordAlone {
    pub new: String,
    pub sign_out_others: bool,
}

impl PeopleAccess {
    /// Everything on the page of whoever `actor` is.
    pub fn own_page(&self, actor: &Actor) -> Result<OwnPage, Refused> {
        let now = self.inner.clock.now();
        // It reads the disk, so before the people are locked.
        let home_folders = self.home_folders_here();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let person = records.person_behind(actor, now)?;
        // Nobody on a demo sits at one of these devices.
        let here = if actor.is_a_visitor() {
            None
        } else {
            Some(records.behind(actor, now)?.0)
        };
        let is_here = |each: &SignIn| here.is_some_and(|here| here.fingerprint == each.fingerprint);
        let mut sign_ins: Vec<&SignIn> = records
            .sign_ins
            .iter()
            .filter(|each| each.person_id == person.id && !records.has_ended(each, now))
            .collect();
        // The token of 2.x can have been cancelled or shortened since they were
        // told of it.
        let token_ends = records.token_from_2x_ends(now);
        // Written times of one form sort as text.
        sign_ins.sort_by(|one, other| {
            (!is_here(one), &other.last_used_at).cmp(&(!is_here(other), &one.last_used_at))
        });
        Ok(OwnPage {
            sign_in_name: person.sign_in_name.clone(),
            admin: person.admin,
            other_admins: records
                .people
                .iter()
                .filter(|other| other.is_here() && other.admin && other.id != person.id)
                .map(|other| other.sign_in_name.clone())
                .collect(),
            home_folders: if person.admin {
                home_folders
            } else {
                HomeFoldersHere {
                    ready: home_folders.ready,
                    ..HomeFoldersHere::default()
                }
            },
            password: person.ways_in.iter().find_map(|way| match way {
                WayIn::Password { changed_at, .. } => Some(OwnPassword {
                    changed_at: changed_at.clone(),
                }),
                WayIn::Tie(_) => None,
            }),
            authenticator: person.authenticator.as_ref().map(|app| OwnAuthenticator {
                added_at: app.added_at().map(str::to_string),
            }),
            tie: records.listed_tie_of(person),
            sign_in_service: records.service.as_ref().map(|service| service.name.clone()),
            code_needed: records.rules.needs_code(person),
            proved_until: here
                .and_then(|here| proof_ends(here, now))
                .map(written_time),
            sign_ins: sign_ins
                .into_iter()
                .map(|each| OwnSignIn {
                    id: public_id(&each.fingerprint),
                    this_device: is_here(each),
                    device: Device::of(&each.from),
                    way_in: each.way_in.clone(),
                    signed_in_at: each.made_at.clone(),
                    last_used_at: each.last_used_at.clone(),
                    kept: each.keep,
                    ends_at: read_time(&each.made_at)
                        .map(|made| written_time(made + records.rules.longest_sign_in())),
                })
                .collect(),
            agent_keys: records.listed_keys_of(&person.id, now),
            notices: person
                .notices
                .iter()
                .filter(|notice| {
                    // They are for the person, and no visitor is them.
                    here.map(SignIn::known_as).is_some_and(|here| {
                        notice.on != here && !notice.answered_on.iter().any(|on| on == here)
                    })
                })
                .filter(|notice| notice.what != NoticeOf::KeyFrom2x || token_ends.is_some())
                .filter(|notice| notice.what != NoticeOf::PublicDemo || person.admin)
                .map(|notice| OwnNotice {
                    id: notice.id.clone(),
                    what: notice.what,
                    at: notice.at.clone(),
                    by: notice.by.clone(),
                    by_agent: notice.by_agent.clone(),
                    device_id: public_id(&notice.on),
                    key: notice.key.clone().map(|key| NoticedKey {
                        vaults: records.shown_picks(&key.vaults, &person.id),
                        ends_at: (token_ends.clone())
                            .filter(|_| notice.what == NoticeOf::KeyFrom2x),
                        ..key
                    }),
                    service: notice.service.clone(),
                    public_demo: notice.public_demo.clone(),
                    device: Device::of(&notice.from),
                })
                .collect(),
        })
    }

    pub(super) fn home_folders_here(&self) -> HomeFoldersHere {
        let mut here = HomeFoldersHere::default();
        let Some(homes) = &self.inner.homes else {
            return here;
        };
        match homes.people_folder() {
            PeopleFolder::Ready(_) => here.ready = true,
            PeopleFolder::Missing => here.to_add = Some(homes.setup_to_add()),
            PeopleFolder::TakenBy(vaults) => {
                here.in_the_way = vaults
                    .into_iter()
                    .map(|(vault_id, name)| VaultInTheWay { vault_id, name })
                    .collect();
            }
            // The Vault list says what is wrong with itself.
            PeopleFolder::Unknown => {}
        }
        here
    }

    /// Take `proof` for the changes of the next 15 minutes: the code the
    /// person's app shows, or their password when they have no app. Someone with
    /// neither gives it with [`Self::leave_to_prove`]. While an
    /// earlier one counts, nothing is asked and a code sent all the same is not
    /// used up.
    pub async fn prove(
        &self,
        actor: &Actor,
        proof: Option<String>,
        address: Option<IpAddr>,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        // Most changes come with a proof that stands. They need no write.
        let asked = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.proved(&actor, self.inner.clock.now())
        };
        match asked {
            Err(Refused::ProofNeeded) => {}
            Err(Refused::PasswordProofNeeded) => {
                let proof = proof.ok_or(Refused::PasswordProofNeeded)?;
                return self.prove_with_password(actor, proof, address).await;
            }
            answered => return answered,
        }
        self.off_the_async_threads(move |people| {
            let now = people.inner.clock.now();
            let proof = proof.as_deref().ok_or(Refused::ProofNeeded);
            let attempt = match proof {
                Ok(_) => Some(people.try_as(&actor, address)?),
                Err(_) => None,
            };
            let proved = people.change(Unsaved::Undone, |records| {
                match records.proved(&actor, now) {
                    Err(Refused::ProofNeeded) => {}
                    answered => return answered.map(|()| Vec::new()),
                }
                let proof = proof?;
                let person = records
                    .person_mut(&actor.person().id)
                    .ok_or(Refused::SignInEnded)?;
                // Without one it was removed since the question above.
                let app = person.authenticator.as_mut().ok_or(Refused::ProofNeeded)?;
                app.take(proof, now).map_err(Refused::WrongProof)?;
                records.sign_in_of(&actor)?.proved_at = Some(written_time(now));
                // Not a change to anything, so the record has no entry.
                Ok(Vec::new())
            });
            if let Some(attempt) = attempt
                && proved == Err(Refused::WrongProof(WrongCode::Wrong))
            {
                attempt.was(Wrong::Code, Some(&actor.person().id));
            }
            proved
        })
        .await?
    }

    /// [`Self::prove`] for someone whose password is all they have.
    async fn prove_with_password(
        &self,
        actor: Actor,
        proof: String,
        address: Option<IpAddr>,
    ) -> Result<(), Refused> {
        let attempt = self.try_as(&actor, address)?;
        self.with_a_password_turn(move |people| {
            let now = people.inner.clock.now();
            let known = {
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                let (_, person) = records.behind(&actor, now)?;
                person.password_fingerprint().map(str::to_string)
            };
            if !fingerprint::password_matches(&proof, known.as_deref()) {
                attempt.was(Wrong::Password, Some(&actor.person().id));
                return Err(Refused::WrongPasswordProof);
            }
            people.change(Unsaved::Undone, |records| {
                let (_, person) = records.behind(&actor, now)?;
                // Another request can have changed how they sign in meanwhile.
                if person.authenticator.is_some() {
                    return Err(Refused::ProofNeeded);
                }
                if person.password_fingerprint() != known.as_deref() {
                    return Err(Refused::WrongPasswordProof);
                }
                records.sign_in_of(&actor)?.proved_at = Some(written_time(now));
                Ok(Vec::new())
            })
        })
        .await
    }

    /// A try at a secret of whoever is signed in, counted by the device they
    /// are on.
    fn try_as(&self, actor: &Actor, address: Option<IpAddr>) -> Result<Try, Refused> {
        let device = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let (here, _) = records.behind(actor, self.inner.clock.now())?;
            here.known_as().to_string()
        };
        let guesses = &self.inner.wrong_guesses;
        guesses.begin(address, Some(CountedUnder::Device(device)), None)
    }

    /// Change the password of someone who knows the one they have.
    pub async fn change_password(
        &self,
        actor: &Actor,
        given: NewPassword,
        caller: Caller,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        let attempt = self.try_as(&actor, caller.address)?;
        self.with_a_password_turn(move |people| {
            let (before, with_a_code) = {
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                // Before the password is looked at, or this would tell anyone
                // at an open browser whether they guessed it.
                records.proved(&actor, people.inner.clock.now())?;
                let (_, person) = records.behind(&actor, people.inner.clock.now())?;
                let password = person.password_fingerprint();
                let password = password.ok_or(Refused::NoPassword)?.to_string();
                (password, person.authenticator.is_some())
            };
            if !fingerprint::password_matches(&given.current, Some(&before)) {
                attempt.was(Wrong::Password, Some(&actor.person().id));
                return Err(Refused::WrongCurrentPassword);
            }
            let unusable = |message| Refused::Unusable {
                field: "new_password",
                message,
            };
            password_rules::check(&given.new, with_a_code).map_err(unusable)?;
            if fingerprint::password_matches(&given.new, Some(&before)) {
                return Err(unusable(
                    "That is the password you have now. Choose another one.",
                ));
            }
            let fresh = fingerprint::of_password(&given.new).map_err(Refused::Failed)?;
            people.change_ways_in(&actor, &caller, given.sign_out_others, |person, now| {
                // Another request can have changed it during the check.
                if person.password_fingerprint() != Some(&before) {
                    return Err(Refused::WrongCurrentPassword);
                }
                person.use_password(fresh, now);
                Ok((Action::PasswordChanged, NoticeOf::PasswordChanged))
            })
        })
        .await
    }

    /// Give someone who has no password one, beside the outside service.
    pub async fn add_password(
        &self,
        actor: &Actor,
        new: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        self.with_a_password_turn(move |people| {
            let with_a_code = {
                let now = people.inner.clock.now();
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                records.proved(&actor, now)?;
                let (_, person) = records.behind(&actor, now)?;
                if person.password_fingerprint().is_some() {
                    return Err(Refused::HasAPassword);
                }
                // Someone who needs one and has none adds it at their first
                // sign-in with the password.
                !records.may_do_without_code(person)
            };
            password_rules::check(&new, with_a_code).map_err(|message| Refused::Unusable {
                field: "new_password",
                message,
            })?;
            let fresh = fingerprint::of_password(&new).map_err(Refused::Failed)?;
            people.change_ways_in(&actor, &caller, false, |person, now| {
                // Another request can have added one during the check.
                if person.password_fingerprint().is_some() {
                    return Err(Refused::HasAPassword);
                }
                person.use_password(fresh, now);
                Ok((Action::PasswordAdded, NoticeOf::PasswordAdded))
            })
        })
        .await
    }

    /// Take the password of someone off file whom the outside service lets in.
    /// The devices that came in with it are signed out, except the one this came
    /// from. [`Self::change`] refuses it to someone with no other way in.
    pub async fn remove_password(&self, actor: &Actor, caller: Caller) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            people.change(Unsaved::Undone, |records| {
                let now = people.inner.clock.now();
                records.proved(&actor, now)?;
                let change = |person: &mut Person, _| {
                    let had = person.ways_in.len();
                    person.ways_in.retain(|way| matches!(way, WayIn::Tie(_)));
                    if person.ways_in.len() == had {
                        return Err(Refused::NoPassword);
                    }
                    Ok((Action::PasswordRemoved, NoticeOf::PasswordRemoved))
                };
                let mut entries = records.change_ways_in(&actor, &caller, false, change, now)?;
                let signed_out = records.sign_out(&actor.person().id, |each| {
                    each.fingerprint != actor.sign_in() && each.through.is_none()
                });
                for entry in &mut entries {
                    entry.signed_out.clone_from(&signed_out);
                }
                Ok(entries)
            })
        })
        .await?
    }

    /// A key for the app on a new phone. Nothing keeps it.
    pub fn offer_authenticator(&self, actor: &Actor) -> Result<NewAuthenticator, Refused> {
        NewAuthenticator::for_person(&actor.person().sign_in_name)
    }

    /// Take the codes from the app that holds `key` from now on, once `code`
    /// proves that it does. Someone who had no app needs a code from then on.
    pub async fn replace_authenticator(
        &self,
        actor: &Actor,
        key: String,
        code: String,
        sign_out_others: bool,
        caller: Caller,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            people.change_ways_in(&actor, &caller, sign_out_others, |person, now| {
                let app = Authenticator::proved(read_key(&key)?, &code, now)
                    .map_err(Refused::WrongNewCode)?;
                let had_one = person.authenticator.is_some();
                person.use_authenticator(Some(app));
                Ok(if had_one {
                    (
                        Action::AuthenticatorReplaced,
                        NoticeOf::AuthenticatorReplaced,
                    )
                } else {
                    (Action::AuthenticatorAdded, NoticeOf::AuthenticatorAdded)
                })
            })
        })
        .await?
    }

    /// Stop asking the person of `actor` for a code, once an admin excused them
    /// from it. Their password stands alone from then on, so they choose a
    /// longer one with it.
    pub async fn give_up_code(
        &self,
        actor: &Actor,
        given: PasswordAlone,
        caller: Caller,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        self.with_a_password_turn(move |people| {
            {
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                records.may_give_up_code(&actor, people.inner.clock.now())?;
            }
            password_rules::check(&given.new, false).map_err(|message| Refused::Unusable {
                field: "new_password",
                message,
            })?;
            let fresh = fingerprint::of_password(&given.new).map_err(Refused::Failed)?;
            people.change(Unsaved::Undone, |records| {
                // Asked again now that no admin can change the rule.
                records.may_give_up_code(&actor, people.inner.clock.now())?;
                let entries = records.change_ways_in(
                    &actor,
                    &caller,
                    given.sign_out_others,
                    |person, now| {
                        person.use_authenticator(None);
                        person.use_password(fresh, now);
                        Ok((Action::CodeGivenUp, NoticeOf::CodeGivenUp))
                    },
                    people.inner.clock.now(),
                )?;
                // The code they came in with is no second step any more: made
                // an admin, they add an app like anyone without one. What the
                // outside service vouched for still stands.
                for sign_in in &mut records.sign_ins {
                    if sign_in.person_id == actor.person().id {
                        let through = sign_in.through.as_ref();
                        sign_in.second_step = through.is_some_and(|through| through.strong);
                    }
                }
                Ok(entries)
            })
        })
        .await
    }

    /// The same sign-in under a code nobody has seen, with whether it is kept.
    /// The one before opens nothing any more.
    pub async fn give_a_new_code(&self, actor: &Actor) -> Result<(String, bool), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let code = fingerprint::new_code().map_err(Refused::Failed)?;
            let mut keep = false;
            people.change(Unsaved::Undone, |records| {
                let sign_in = records.sign_in_of(&actor)?;
                sign_in.fingerprint = fingerprint::of_code(&code);
                keep = sign_in.keep;
                Ok(Vec::new())
            })?;
            Ok((code, keep))
        })
        .await?
    }

    /// Make `change` to how the person of `actor` gets in, tell their other
    /// devices, and sign those out when asked to.
    fn change_ways_in(
        &self,
        actor: &Actor,
        caller: &Caller,
        sign_out_others: bool,
        change: impl FnOnce(&mut Person, SystemTime) -> Result<(Action, NoticeOf), Refused>,
    ) -> Result<(), Refused> {
        self.change(Unsaved::Undone, |records| {
            let now = self.inner.clock.now();
            records.proved(actor, now)?;
            records.change_ways_in(actor, caller, sign_out_others, change, now)
        })
    }

    /// End the sign-in with this `id`, one of the person's others. The one in
    /// use ends with [`Self::sign_out`].
    pub async fn end_sign_in(
        &self,
        actor: &Actor,
        id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        let here = actor.sign_in().to_string();
        let ends =
            move |each: &SignIn| each.fingerprint != here && public_id(&each.fingerprint) == id;
        self.end_own(actor, caller, ends)
            .await
            .and_then(|ended| ended.then_some(()).ok_or(Refused::NoSuchSignIn))
    }

    /// End every sign-in of the person but the one this came with.
    pub async fn end_other_sign_ins(&self, actor: &Actor, caller: Caller) -> Result<(), Refused> {
        let here = actor.sign_in().to_string();
        self.end_own(actor, caller, move |each| each.fingerprint != here)
            .await
            .map(|_| ())
    }

    /// Whether any sign-in of the person was one that `ends`.
    async fn end_own(
        &self,
        actor: &Actor,
        caller: Caller,
        ends: impl Fn(&SignIn) -> bool + Send + 'static,
    ) -> Result<bool, Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let mut ended = false;
            people.change(Unsaved::Undone, |records| {
                let now = people.inner.clock.now();
                records.proved(&actor, now)?;
                let signed_out = records.sign_out(&actor.person().id, ends);
                if signed_out.is_empty() {
                    return Ok(Vec::new());
                }
                ended = true;
                let mut entry =
                    Doer::from(&actor).entry(Action::SignInsEnded, &caller.came_from(), now);
                entry.signed_out = signed_out;
                Ok(vec![entry])
            })?;
            Ok(ended)
        })
        .await?
    }

    /// The person has read the notices with these `ids`, and none of their
    /// devices shows them again. Whoever sits at the device this came from may
    /// be the one a notice warns about, though. So a notice about that device
    /// stays, and a device that nobody vouched for answers for itself alone,
    /// as long as another one can answer for all. `mine` when the person said
    /// that it was them, which vouches for the new devices among them.
    pub async fn settle_notices(
        &self,
        actor: &Actor,
        ids: Vec<String>,
        mine: bool,
    ) -> Result<(), Refused> {
        let actor = actor.clone();
        let now = self.inner.clock.now();
        self.off_the_async_threads(move |people| {
            people.change(Unsaved::Undone, |records| {
                let sign_in = records.sign_in_of(&actor)?;
                let here = sign_in.known_as().to_string();
                // One from before devices were told apart is older than any.
                let from_before = |each: &SignIn| each.device_fingerprint.is_none();
                let here_from_before = from_before(sign_in);
                let one_from_before = records
                    .sign_ins
                    .iter()
                    .any(|each| each.person_id == actor.person().id && from_before(each));
                let longest = records.rules.longest_sign_in();
                let person = records
                    .person_mut(&actor.person().id)
                    .ok_or(Refused::SignInEnded)?;
                let vouched_for = here_from_before
                    || person
                        .devices
                        .iter()
                        .any(|device| device.vouched_for && device.fingerprint == here);
                let for_all = vouched_for
                    || !(one_from_before || person.has_a_vouched_device_in_use(now, longest));
                let mut theirs = Vec::new();
                person.notices.retain_mut(|notice| {
                    if notice.on == here || !ids.contains(&notice.id) {
                        return true;
                    }
                    // How the instance was open says nothing about who holds this
                    // device, so it is said once.
                    if for_all || notice.what == NoticeOf::PublicDemo {
                        if mine && vouched_for && notice.what == NoticeOf::NewDevice {
                            theirs.push(notice.on.clone());
                        }
                        return false;
                    }
                    if !notice.answered_on.contains(&here) {
                        notice.answered_on.push(here.clone());
                    }
                    true
                });
                for device in &mut person.devices {
                    device.vouched_for |= theirs.contains(&device.fingerprint);
                }
                Ok(Vec::new())
            })
        })
        .await?
    }
}

impl Person {
    /// Whether one of them signed in within the time a sign-in can last. After
    /// that nobody may be left to answer for all, as for someone whose browser
    /// forgets its cookies each time.
    fn has_a_vouched_device_in_use(&self, now: SystemTime, longest: Duration) -> bool {
        self.devices.iter().any(|device| {
            device.vouched_for
                && read_time(&device.last_signed_in_at)
                    .and_then(|then| now.duration_since(then).ok())
                    .is_none_or(|passed| passed < longest)
        })
    }
}

impl Records {
    /// The sign-in behind `actor`, which can have ended since the request
    /// came in, and whose it is.
    pub(super) fn behind(
        &self,
        actor: &Actor,
        now: SystemTime,
    ) -> Result<(&SignIn, &Person), Refused> {
        let sign_in = self
            .sign_ins
            .iter()
            .find(|each| each.fingerprint == actor.sign_in() && !self.has_ended(each, now));
        let person = self
            .people
            .iter()
            .find(|person| person.id == actor.person().id && person.is_here());
        sign_in.zip(person).ok_or(Refused::SignInEnded)
    }

    /// Whose page or list a request reads: whoever is signed in, or the demo
    /// person for a visitor. Anything that changes something asks
    /// [`Self::behind`].
    pub(super) fn person_behind(&self, actor: &Actor, now: SystemTime) -> Result<&Person, Refused> {
        if actor.is_a_visitor() {
            return self.person(&actor.person().id).ok_or(Refused::SignInEnded);
        }
        self.behind(actor, now).map(|(_, person)| person)
    }

    pub(super) fn sign_in_of(&mut self, actor: &Actor) -> Result<&mut SignIn, Refused> {
        self.sign_ins
            .iter_mut()
            .find(|each| each.fingerprint == actor.sign_in())
            .ok_or(Refused::SignInEnded)
    }

    /// Whether the person of `actor` proved on that device, within the last 15
    /// minutes, that it is really them. Every sensitive change asks this in
    /// the same step that makes it.
    pub(super) fn proved(&self, actor: &Actor, now: SystemTime) -> Result<(), Refused> {
        let (sign_in, person) = self.behind(actor, now)?;
        if proof_ends(sign_in, now).is_some() {
            Ok(())
        } else {
            Err(self.proof_of(person))
        }
    }

    /// Whether the person of `actor` proved that it is them, has a code and may
    /// do without it.
    fn may_give_up_code(&self, actor: &Actor, now: SystemTime) -> Result<(), Refused> {
        self.proved(actor, now)?;
        let (_, person) = self.behind(actor, now)?;
        if person.authenticator.is_none() || self.rules.needs_code(person) {
            return Err(Refused::CodeStays);
        }
        // The longer password it takes is one in place of another.
        if person.password_fingerprint().is_none() {
            return Err(Refused::NoPassword);
        }
        Ok(())
    }

    /// Make `change` to how the person of `actor` gets in, tell their other
    /// devices, and sign those out when asked to. `change` says what it was.
    /// The caller has seen to it that they [proved](Self::proved) who they are.
    pub(super) fn change_ways_in(
        &mut self,
        actor: &Actor,
        caller: &Caller,
        sign_out_others: bool,
        change: impl FnOnce(&mut Person, SystemTime) -> Result<(Action, NoticeOf), Refused>,
        now: SystemTime,
    ) -> Result<Vec<Entry>, Refused> {
        let on = self.sign_in_of(actor)?.known_as().to_string();
        let person = self
            .person_mut(&actor.person().id)
            .ok_or(Refused::SignInEnded)?;
        let (action, what) = change(person, now)?;
        let from = caller.came_from();
        person.tell(what, None, &on, &from, now)?;
        if action == Action::AuthenticatorAdded {
            // They gave the second step on this device just now.
            self.sign_in_of(actor)?.second_step = true;
        }
        let mut entry = Doer::from(actor).entry(action, &from, now);
        if sign_out_others {
            entry.signed_out = self.sign_out(&actor.person().id, |each| {
                each.fingerprint != actor.sign_in()
            });
        }
        Ok(vec![entry])
    }

    /// End the sign-ins of the person with this `id` that `ends` picks, and
    /// say where they were.
    pub(super) fn sign_out(&mut self, id: &str, ends: impl Fn(&SignIn) -> bool) -> Vec<SignedOut> {
        let (ended, kept) = std::mem::take(&mut self.sign_ins)
            .into_iter()
            .partition(|each: &SignIn| each.person_id == id && ends(each));
        self.sign_ins = kept;
        ended
            .into_iter()
            .map(|SignIn { from, .. }| SignedOut {
                address: from.address,
                device: from.device,
            })
            .collect()
    }
}

/// When the proof given at `sign_in` stops counting, or `None` when it has or
/// there is none. One from later than now is from before the clock was set
/// back, and does not count.
fn proof_ends(sign_in: &SignIn, now: SystemTime) -> Option<SystemTime> {
    let given = read_time(sign_in.proved_at.as_deref()?)?;
    let passed = now.duration_since(given).ok()?;
    (passed < PROOF_LASTS).then(|| given + PROOF_LASTS)
}

/// What the page calls the sign-in or the device with this fingerprint, which
/// stays in the state folder itself.
fn public_id(fingerprint: &str) -> String {
    let id = fingerprint::of_code(&format!("a name for {fingerprint}"));
    id.chars().take(16).collect()
}
