//! Getting back in (ADR-58 decisions 15 and 16): the reset link for a
//! forgotten password, the removed code for a lost phone, and the link the
//! command on the server prints.
//!
//! An admin's link is on the record of the person it is for, as an invite is.
//! The command writes its links to a file of its own, which the server only
//! reads, so neither program can undo a change of the other. What the server
//! has to keep about one of those, that it is spent, is on the person's record.
//! One link per person counts, the newest: an admin's new one spends the
//! command's, and while the command's works it is the one that counts.
//!
//! An admin's link asks a person who has an authenticator app for its code
//! before it takes a password. A code is gone in 30 seconds and choosing a
//! password takes longer, so [`PeopleAccess::prove_for_reset`] trades the code
//! for a proof, which goes with the password.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::one_time_link::is_live;
use super::*;

const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// How long someone has to choose a password after they gave their code.
const PROOF_LASTS: Duration = Duration::from_secs(15 * 60);

const PAGE: &str = "/reset";

/// Written by the command and only read by the server.
const SERVER_LINKS_FILE: &str = "reset-links.json";

/// A link an admin made that nobody has used yet, as `people.json` holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminLink {
    /// Of the code in the link.
    fingerprint: String,
    ends_at: String,
    /// The ID of that admin.
    made_by: String,
    /// Given on the page of the link by whoever holds the person's phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof: Option<PhoneProof>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PhoneProof {
    /// Of what that page got for the code.
    fingerprint: String,
    ends_at: String,
}

/// A link the command made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ServerLink {
    person_id: String,
    fingerprint: String,
    ends_at: String,
}

/// The one link that works for a person.
enum Live<'a> {
    FromAdmin(&'a AdminLink),
    FromServer(&'a ServerLink),
}

impl Live<'_> {
    fn fingerprint(&self) -> &str {
        match self {
            Self::FromAdmin(link) => &link.fingerprint,
            Self::FromServer(link) => &link.fingerprint,
        }
    }

    /// Whether it opens nothing without the code of the person's phone.
    fn asks_for_code_of(&self, person: &Person) -> bool {
        matches!(self, Self::FromAdmin(_)) && person.authenticator.is_some()
    }

    /// Whether the person adds an authenticator app with their password. An
    /// error while the code of the one they have was not given here.
    fn needs_app(
        &self,
        person: &Person,
        proof: Option<&str>,
        now: SystemTime,
    ) -> Result<bool, Refused> {
        if !self.asks_for_code_of(person) {
            return Ok(true);
        }
        let kept = match self {
            Self::FromAdmin(link) => link.proof.as_ref(),
            Self::FromServer(_) => None,
        };
        let given = proof.map(fingerprint::of_code);
        let stands = kept.is_some_and(|kept| {
            Some(&kept.fingerprint) == given.as_ref() && is_live(&kept.ends_at, now)
        });
        stands.then_some(false).ok_or(Refused::PhoneProofNeeded)
    }
}

/// An unused link, as an admin sees it.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListedReset {
    pub ends_at: String,
    pub made_on_server: bool,
}

/// Whom a reset link that works is for, and what its page asks first.
#[derive(Debug, Serialize)]
pub struct GettingBackIn {
    pub sign_in_name: String,
    /// The code of the app they have, before anything else. Without it they
    /// add an app after the password.
    pub authenticator_code_needed: bool,
    /// They have no app, and an admin excused them from one. They may choose a
    /// longer password instead of adding it.
    pub code_optional: bool,
}

/// What someone sends to finish a reset.
pub struct Resetting {
    /// What [`PeopleAccess::prove_for_reset`] gave, where a code was needed.
    pub proof: Option<String>,
    pub chosen: Joining,
}

impl PeopleAccess {
    /// Make a reset link for somebody else. The one before it stops working.
    /// `proof` is as in [`Self::prove`].
    pub async fn make_reset_link(
        &self,
        by: impl Into<Doer>,
        id: String,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<OneTimeLink, Refused> {
        let by = by.into();
        self.require_admin_over(&by, &id)?;
        self.prove_by(&by, proof, caller.address).await?;
        let state_dir = self.inner.state_dir.clone();
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            records.spares_admins(act.by, &id)?;
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if !person.has_joined() {
                return Err(Refused::NotJoined);
            }
            let link = OneTimeLink::fresh(PAGE, LIFETIME, act.now).map_err(Refused::Failed)?;
            person.end_reset_links(&made_on_server(state_dir.as_deref()));
            person.reset_link = Some(AdminLink {
                fingerprint: link.fingerprint(),
                ends_at: link.ends_at.clone(),
                made_by: act.by.named_person()?.id.clone(),
                proof: None,
            });
            let entry = act.entry(Action::ResetLinkMade, person);
            Ok((link, vec![entry]))
        })
        .await
    }

    /// Make the unused reset link of a person worthless, whoever made it. It
    /// opens nothing, so nobody has to prove anything.
    pub async fn cancel_reset_link(
        &self,
        by: impl Into<Doer>,
        id: String,
        caller: Caller,
    ) -> Result<(), Refused> {
        let state_dir = self.inner.state_dir.clone();
        self.as_admin(by.into(), &caller, move |records, act| {
            records.spares_admins(act.by, &id)?;
            let from_server = made_on_server(state_dir.as_deref());
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.live_reset(&from_server, act.now).is_none() {
                return Ok(((), Vec::new()));
            }
            person.end_reset_links(&from_server);
            Ok(((), vec![act.entry(Action::ResetLinkCancelled, person)]))
        })
        .await
    }

    /// Take the authenticator app of somebody else off file, and end all their
    /// sign-ins: a lost phone is often still signed in. They add another app
    /// at their next sign-in. `proof` is as in [`Self::prove`].
    pub async fn remove_authenticator(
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
            let person = records.person_mut(&id).ok_or(Refused::NoSuchPerson)?;
            if person.authenticator.is_none() {
                return Ok(((), Vec::new()));
            }
            person.use_authenticator(None);
            let admin = act.by.named_person()?.sign_in_name.clone();
            // On no device of theirs, so each of them says it. Where the admin
            // was is not theirs to know.
            let nowhere = CameFrom::default();
            person.tell(
                NoticeOf::AuthenticatorRemoved,
                Some(admin),
                "",
                &nowhere,
                act.now,
            )?;
            let mut entry = act.entry(Action::AuthenticatorRemoved, person);
            entry.signed_out = records.sign_out(&id, |_| true);
            Ok(((), vec![entry]))
        })
        .await
    }

    /// Whom the reset link with this `code` is for. It works as before after
    /// that.
    pub async fn check_reset(
        &self,
        code: String,
        address: Option<IpAddr>,
    ) -> Result<GettingBackIn, Refused> {
        self.off_the_async_threads(move |people| {
            let answer = people.getting_back_in(&code);
            people.counting_dead_links(answer, &code, address)
        })
        .await?
    }

    fn getting_back_in(&self, code: &str) -> Result<GettingBackIn, Refused> {
        let from_server = made_on_server(self.inner.state_dir.as_deref());
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let now = self.inner.clock.now();
        let (person, link) = records.reset_with(code, &from_server, now)?;
        Ok(GettingBackIn {
            sign_in_name: person.sign_in_name.clone(),
            authenticator_code_needed: link.asks_for_code_of(person),
            code_optional: records.may_do_without_code(person),
        })
    }

    /// Take the code of the person's authenticator app on the page of their
    /// reset link. What this gives goes with the new password, within 15
    /// minutes.
    pub async fn prove_for_reset(
        &self,
        code: String,
        authenticator_code: String,
        address: Option<IpAddr>,
    ) -> Result<String, Refused> {
        self.off_the_async_threads(move |people| {
            let answer = people.take_code_for_reset(&code, &authenticator_code, address);
            people.counting_dead_links(answer, &code, address)
        })
        .await?
    }

    fn take_code_for_reset(
        &self,
        code: &str,
        authenticator_code: &str,
        address: Option<IpAddr>,
    ) -> Result<String, Refused> {
        let given = fingerprint::new_code().map_err(Refused::Failed)?;
        let from_server = made_on_server(self.inner.state_dir.as_deref());
        let id = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let (person, _) = records.reset_with(code, &from_server, self.inner.clock.now())?;
            person.id.clone()
        };
        // By the person and not by the link, or a new link would start a new
        // count of guesses at one app.
        let own = CountedUnder::ResetOf(id.clone());
        let attempt = (self.inner.wrong_guesses).begin(address, Some(own), None)?;
        let proved = self.change(Unsaved::Undone, |records| {
            let now = self.inner.clock.now();
            let (person, link) = records.reset_with(code, &from_server, now)?;
            if !link.asks_for_code_of(person) {
                let offered = NewAuthenticator::for_person(&person.sign_in_name)?;
                return Err(Refused::AuthenticatorNeeded(Box::new(offered)));
            }
            let person = records.person_mut(&id).ok_or(Refused::DeadReset)?;
            if let Some(app) = &mut person.authenticator {
                app.take(authenticator_code, now)
                    .map_err(Refused::WrongCode)?;
            }
            if let Some(link) = &mut person.reset_link {
                link.proof = Some(PhoneProof {
                    fingerprint: fingerprint::of_code(&given),
                    ends_at: written_time(now + PROOF_LASTS),
                });
            }
            // Not a change to how they get in, so the record has no entry.
            Ok(Vec::new())
        });
        if proved == Err(Refused::WrongCode(WrongCode::Wrong)) {
            attempt.was(Wrong::Code, Some(&id));
        }
        proved.map(|()| given)
    }

    /// Give the person a reset link is for the password they chose, and an app
    /// where they have none or the link came from the server. Then sign them
    /// in here and nowhere else. Only that spends the link.
    pub async fn finish_reset(
        &self,
        code: String,
        given: Resetting,
        caller: Caller,
    ) -> Result<NewSignIn, Refused> {
        self.with_a_password_turn(move |people| {
            let answer = people.reset_way_in(&code, given, &caller);
            people.counting_dead_links(answer, &code, caller.address)
        })
        .await
    }

    fn reset_way_in(
        &self,
        code: &str,
        Resetting { proof, chosen }: Resetting,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let state_dir = self.inner.state_dir.as_deref();
        let now = self.inner.clock.now();
        // The page says who is getting back in, so before anything is asked.
        let (person, adds_app, with_a_code) = {
            let from_server = made_on_server(state_dir);
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            let (person, link) = records.reset_with(code, &from_server, now)?;
            let needs_app = link.needs_app(person, proof.as_deref(), now)?;
            let goes_without = records.may_do_without_code(person) && !chosen.wants_a_code();
            (person.clone(), needs_app && !goes_without, !goes_without)
        };
        let is_renamed = |here: &Person| {
            let shown = chosen.sign_in_name.as_ref();
            shown.is_some_and(|name| *name != here.sign_in_name)
        };
        if is_renamed(&person) {
            return Err(Refused::Renamed(person.sign_in_name));
        }
        accept_password(&chosen.password, with_a_code)?;
        let keep = chosen.keep;
        let new_app = adds_app
            .then(|| {
                self.new_authenticator(
                    chosen.authenticator_key.as_deref(),
                    chosen.authenticator_code.as_deref(),
                    &person.sign_in_name,
                )
            })
            .transpose()?;
        let password = fingerprint::of_password(&chosen.password).map_err(Refused::Failed)?;
        self.sign_in_person(&person, keep, None, caller, |records, act| {
            // Asked again now that nobody else can change the answer. The link
            // can have been used, replaced or cancelled meanwhile, and the code
            // removed or set up.
            let from_server = made_on_server(state_dir);
            let (here, link) = records.reset_with(code, &from_server, act.now)?;
            if is_renamed(here) {
                return Err(Refused::Renamed(here.sign_in_name.clone()));
            }
            let needs_app = link.needs_app(here, proof.as_deref(), act.now)?;
            if needs_app && new_app.is_none() {
                if chosen.wants_a_code() || !records.may_do_without_code(here) {
                    let offered = NewAuthenticator::for_person(&here.sign_in_name)?;
                    return Err(Refused::AuthenticatorNeeded(Box::new(offered)));
                }
                // Somebody removed the code it went with.
                accept_password(&chosen.password, false)?;
            }
            let (mut reset, told) = match link {
                Live::FromAdmin(AdminLink { made_by, .. }) => {
                    let maker = records.people.iter().find(|admin| admin.id == *made_by);
                    let maker = maker.map(|admin| admin.sign_in_name.clone());
                    let reset = act.own_entry(Action::ResetLinkUsed);
                    (reset, (NoticeOf::PasswordReset, maker))
                }
                Live::FromServer(_) => {
                    let reset = Entry {
                        actor: EntryActor::SERVER,
                        way_in: ON_THE_SERVER,
                        ..act.entry(Action::ResetLinkUsed, here)
                    };
                    (reset, (NoticeOf::PasswordResetFromServer, None))
                }
            };
            let id = here.id.clone();
            reset.signed_out = records.sign_out(&id, |_| true);
            let here = records.person_mut(&id).ok_or(Refused::DeadReset)?;
            here.end_reset_links(&from_server);
            // The command also lets someone in who never used their invite.
            here.invite = None;
            here.use_password(password, act.now);
            let mut along = Along {
                entries: vec![reset],
                news: vec![told],
            };
            if let Some(app) = new_app.filter(|_| needs_app) {
                let (action, what) = if here.authenticator.is_some() {
                    (
                        Action::AuthenticatorReplaced,
                        NoticeOf::AuthenticatorReplaced,
                    )
                } else {
                    (Action::AuthenticatorAdded, NoticeOf::AuthenticatorAdded)
                };
                here.use_authenticator(Some(app));
                along.entries.push(act.own_entry(action));
                along.news.push((what, None));
            }
            Ok(along)
        })
    }

    /// The unused reset links of the people here, for the list an admin gets.
    pub(super) fn unused_reset_links(&self) -> impl Fn(&Person) -> Option<ListedReset> {
        let from_server = made_on_server(self.inner.state_dir.as_deref());
        let now = self.inner.clock.now();
        move |person| {
            person.live_reset(&from_server, now).map(|link| {
                let (ends_at, made_on_server) = match link {
                    Live::FromAdmin(link) => (&link.ends_at, false),
                    Live::FromServer(link) => (&link.ends_at, true),
                };
                ListedReset {
                    ends_at: ends_at.clone(),
                    made_on_server,
                }
            })
        }
    }

    /// Whether `by` may help the person with this `id` back in. Nobody opens
    /// their own locks this way.
    pub(super) fn require_admin_over(&self, by: &Doer, id: &str) -> Result<(), Refused> {
        self.require_admin_for(by, id)?;
        if by.person().is_some_and(|person| person.id == id) {
            return Err(Refused::NotYourself);
        }
        Ok(())
    }
}

impl Person {
    fn live_reset<'a>(
        &'a self,
        from_server: &'a [ServerLink],
        now: SystemTime,
    ) -> Option<Live<'a>> {
        let from_server = from_server
            .iter()
            .find(|link| link.person_id == self.id && is_live(&link.ends_at, now))
            .filter(|link| self.spent_server_link.as_ref() != Some(&link.fingerprint));
        let from_admin = || {
            let link = self.reset_link.as_ref();
            link.filter(|link| is_live(&link.ends_at, now))
        };
        from_server
            .map(Live::FromServer)
            .or_else(|| from_admin().map(Live::FromAdmin))
    }

    /// The link an admin or an agent made for them stops working. Whether it
    /// still did.
    pub(super) fn end_admins_link(&mut self, now: SystemTime) -> bool {
        let link = self.reset_link.take();
        link.is_some_and(|link| is_live(&link.ends_at, now))
    }

    /// No reset link made for them until now works any more.
    fn end_reset_links(&mut self, from_server: &[ServerLink]) {
        self.reset_link = None;
        if let Some(link) = from_server.iter().find(|link| link.person_id == self.id) {
            self.spent_server_link = Some(link.fingerprint.clone());
        }
    }

    /// Take their codes from `app` from now on. What the one before it proved
    /// on the page of a reset link no longer counts.
    pub(super) fn use_authenticator(&mut self, app: Option<Authenticator>) {
        self.authenticator = app;
        if let Some(link) = &mut self.reset_link {
            link.proof = None;
        }
    }

    pub(super) fn use_password(&mut self, of_the_new: String, now: SystemTime) {
        // A tie stays.
        self.ways_in
            .retain(|way| !matches!(way, WayIn::Password { .. }));
        self.ways_in.push(WayIn::Password {
            fingerprint: of_the_new,
            changed_at: Some(written_time(now)),
        });
    }
}

impl Records {
    /// Whom the link with this `code` lets back in. One answer for every link
    /// that does not, whatever became of it.
    fn reset_with<'a>(
        &'a self,
        code: &str,
        from_server: &'a [ServerLink],
        now: SystemTime,
    ) -> Result<(&'a Person, Live<'a>), Refused> {
        let fingerprint = fingerprint::of_code(code);
        self.people
            .iter()
            .filter(|person| person.is_here())
            .find_map(|person| {
                person
                    .live_reset(from_server, now)
                    .filter(|link| link.fingerprint() == fingerprint)
                    .map(|link| (person, link))
            })
            .ok_or(Refused::DeadReset)
    }
}

#[derive(Serialize, Deserialize)]
struct ServerLinksFile {
    schema_version: u32,
    links: Vec<ServerLink>,
}

/// What the command wrote. A file that cannot be read holds no link that
/// works, and the command replaces it.
fn made_on_server(state_dir: Option<&Path>) -> Vec<ServerLink> {
    let Some(state_dir) = state_dir else {
        return Vec::new();
    };
    match files::read::<ServerLinksFile>(&state_dir.join(SERVER_LINKS_FILE)) {
        Ok(file) => file.map(|file| file.links).unwrap_or_default(),
        Err(error) => {
            tracing::warn!("No reset link made on the server works: {error}");
            Vec::new()
        }
    }
}

/// The command on the server that prints a reset link for whoever signs in as
/// `sign_in_name` (ADR-58 decision 16). It changes nothing: the link does, once
/// somebody uses it.
pub fn print_reset_link(
    state_dir: &Path,
    address: &str,
    sign_in_name: &str,
) -> Result<String, String> {
    let records = match load_for_a_command(state_dir) {
        Loaded::Usable(records) => records,
        Loaded::Missing => {
            return Err(format!(
                "There are no people files in '{}'. Start Hatchdoor first: its first start \
                 writes them.",
                state_dir.display()
            ));
        }
        Loaded::Damaged(damage) => {
            return Err(format!(
                "No reset link was made: {damage}. {}",
                saved_copies::what_to_put_back(state_dir)
            ));
        }
    };
    if records.people.is_empty() {
        return Err(
            "Nobody has set up this Hatchdoor yet, so there is nobody to let back in. \
             --setup-link prints the link that sets it up."
                .to_string(),
        );
    }
    let key = sign_in_name::key(sign_in_name);
    let person = records
        .people
        .iter()
        .find(|person| person.is_here() && sign_in_name::key(&person.sign_in_name) == key)
        .ok_or_else(|| format!("Nobody signs in to this Hatchdoor as '{sign_in_name}'."))?;
    let now = Clock::default().now();
    let link = OneTimeLink::fresh(PAGE, LIFETIME, now)?;
    // Two commands at once take turns, or the last would drop the link of the
    // other. Where a folder cannot be locked they go on without.
    let _turn = std::fs::File::open(state_dir)
        .and_then(|folder| folder.lock().map(|()| folder))
        .ok();
    let mut links = made_on_server(Some(state_dir));
    links.retain(|other| other.person_id != person.id && is_live(&other.ends_at, now));
    links.push(ServerLink {
        person_id: person.id.clone(),
        fingerprint: link.fingerprint(),
        ends_at: link.ends_at.clone(),
    });
    files::write_json(
        &state_dir.join(SERVER_LINKS_FILE),
        &ServerLinksFile {
            schema_version: files::SCHEMA_VERSION,
            links,
        },
        // The command can run as `root` beside a server that runs as someone
        // else and has to read the file.
        Some(&state_dir.join(files::PEOPLE_FILE)),
    )?;
    Ok(link.at(address))
}
