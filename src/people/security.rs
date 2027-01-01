//! What the admins read on the Security page, and what they do there to other
//! people's sign-ins (ADR-58 decisions 5 and 7).
//!
//! The page also carries the mark on the Settings button: something happened
//! since this admin last opened it that they should know of. Those events are
//! in the activity record, and the start reads them from there. Guessing is in
//! no record (ADR-62 decision 7), so its events come from the daily counts.

use serde::Serialize;

use super::own_page::HomeFoldersHere;
use super::sign_in_service::{SHIPPED_STRONG_WORDS, ServiceReport};
use super::*;

/// How many events are kept to show. The activity record has all of them.
const EVENTS_KEPT: usize = 100;

/// Something an admin should hear of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SecurityEvent {
    pub at: String,
    pub what: Happened,
    /// Who did it, by the name of that day. `None` for the server itself, and
    /// for guesses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Whom it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// The agent key it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The outside sign-in service it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// How many wrong guesses there were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tries: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Happened {
    /// Somebody keeps guessing at the sign-in name of a person here.
    Guessing,
    AdminMade,
    AdminKeyMade,
    SecondStepLifted,
    /// Someone chose a new password with a reset link.
    WayInReset,
    /// An admin took somebody's authenticator app off file.
    CodeRemoved,
    /// An admin took somebody's account at the sign-in service away.
    AccountRemoved,
    ServiceConnected,
    ServiceChanged,
    ServiceDisconnected,
}

/// One of those, as one admin reads it.
#[derive(Debug, Serialize)]
pub struct ToldEvent {
    #[serde(flatten)]
    pub event: SecurityEvent,
    /// It happened since this admin last opened the page.
    pub is_new: bool,
}

/// The wrong guesses of the last 30 days.
#[derive(Debug, Default, Serialize)]
pub struct WrongTries {
    pub passwords: u64,
    pub codes: u64,
    pub agent_keys: u64,
    pub links: u64,
    /// Tries that had to wait because too many were wrong before them.
    pub made_to_wait: u64,
    /// Requests over plain HTTP from outside the home network.
    pub plain_http: u64,
    /// At the name of somebody here, the most first.
    pub names: Vec<TriedName>,
    /// At names nobody here has. Only their number is known.
    pub nobody: u64,
    /// The same since the day before.
    pub nobody_lately: u64,
}

#[derive(Debug, Serialize)]
pub struct TriedName {
    pub person_id: String,
    pub sign_in_name: String,
    pub has_code: bool,
    pub tries: u64,
    pub lately: u64,
}

#[derive(Debug, Serialize)]
pub struct TokenFrom2x {
    pub ends_at: String,
    /// It is among this admin's own keys.
    pub yours: bool,
}

/// What people and access knows of the page.
#[derive(Debug, Serialize)]
pub struct SecurityReport {
    /// The moment of this answer, for [`PeopleAccess::saw_security`].
    pub as_of: String,
    /// The newest first.
    pub events: Vec<ToldEvent>,
    pub wrong_tries: WrongTries,
    /// From this many tries since yesterday on, it is no person who forgot theirs.
    pub guessing_from: u64,
    /// Who has a password and no code. An admin among them needs one at the next sign-in,
    /// whatever the rule, and is not listed.
    pub without_a_code: Vec<String>,
    /// Agent keys that have not ended.
    pub agent_keys: usize,
    /// The token of 2.x, while agents still work with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_from_2x: Option<TokenFrom2x>,
    /// Whether people have home folders here, and what is missing if not.
    pub home_folders: HomeFoldersHere,
    /// The outside sign-in service, when one is connected.
    pub service: Option<ServiceReport>,
    /// Whether an admin here has a password, for the day that service is down.
    pub an_admin_has_a_password: bool,
    /// The words for a strong sign-in that a new service begins with.
    pub shipped_strong_words: [&'static str; 3],
    pub public_demo: PublicDemo,
}

/// For the line about it on the page. `demo_choices` has the rest.
#[derive(Debug, Serialize)]
pub struct PublicDemo {
    pub on: bool,
    /// Whom visitors look around as.
    pub person: Option<String>,
    /// The last time it was on, until the reader opened the page about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look_at: Option<PublicTime>,
}

impl PeopleAccess {
    pub fn security(&self, actor: &Actor) -> Result<SecurityReport, Refused> {
        let now = self.inner.clock.now();
        // It reads the disk, so before the people are locked.
        let home_folders = self.home_folders_here();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(&actor.into(), now)?;
        let reader = records.person_behind(actor, now)?;
        let joined = |person: &&Person| person.is_here() && person.has_joined();
        let mut without_a_code: Vec<String> = Vec::new();
        for person in records.people.iter().filter(joined) {
            let has_a_password = person.password_fingerprint().is_some();
            if has_a_password && person.authenticator.is_none() && !person.admin {
                without_a_code.push(person.sign_in_name.clone());
            }
        }
        let events = self.events(records);
        // Moments are kept in whole seconds. Something else can still happen in
        // this one, so it counts as seen only when it has something to show.
        let last_whole = written_time(now.checked_sub(Duration::from_secs(1)).unwrap_or(now));
        let this_one = written_time(now);
        let newest = events.iter().find(|event| event.at <= this_one);
        let newest = newest.map(|event| event.at.clone());
        Ok(SecurityReport {
            as_of: newest.map_or(last_whole.clone(), |newest| newest.max(last_whole)),
            events: (events.into_iter())
                .map(|event| ToldEvent {
                    is_new: event.is_new_to(reader, &this_one),
                    event,
                })
                .collect(),
            wrong_tries: self.inner.wrong_guesses.tries(records),
            guessing_from: wrong_guesses::GUESSING_FROM,
            without_a_code,
            agent_keys: (records.keys.iter())
                .filter(|key| !key.has_ended(now))
                .count(),
            token_from_2x: records.token_from_2x_ends(now).map(|ends_at| TokenFrom2x {
                ends_at,
                yours: records
                    .token_from_2x()
                    .is_some_and(|key| key.is_of(&reader.id)),
            }),
            home_folders,
            service: records.service_report(),
            an_admin_has_a_password: (records.people.iter()).any(|person| {
                person.is_here() && person.admin && person.password_fingerprint().is_some()
            }),
            shipped_strong_words: SHIPPED_STRONG_WORDS,
            public_demo: PublicDemo {
                on: self.is_a_demo(),
                person: records
                    .demo_person()
                    .map(|person| person.sign_in_name.clone()),
                look_at: self.demo_to_look_at(reader).cloned(),
            },
        })
    }

    /// What this admin still has to see of a time this was a public demo. The
    /// person whose view a demo shows can have some too, and visitors do not
    /// hear of it.
    fn demo_to_look_at<'a>(&self, reader: &'a Person) -> Option<&'a PublicTime> {
        reader
            .demo_to_look_at
            .as_ref()
            .filter(|_| !self.is_a_demo())
    }

    /// Whether the Security page has something this admin has not seen yet.
    pub fn has_security_news(&self, actor: &Actor) -> Result<bool, Refused> {
        let now = self.inner.clock.now();
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.admin_behind(&actor.into(), now)?;
        let reader = records.person_behind(actor, now)?;
        Ok(self.demo_to_look_at(reader).is_some() || self.has_new_events(records, reader, now))
    }

    /// Whether something happened since this admin last opened the page.
    fn has_new_events(&self, records: &Records, reader: &Person, now: SystemTime) -> bool {
        let now = written_time(now);
        let events = self.events(records);
        events.iter().any(|event| event.is_new_to(reader, &now))
    }

    /// This admin saw the page as it was at `as_of`, the moment
    /// [`Self::security`] gave with it. What happened later stays new.
    pub async fn saw_security(&self, actor: &Actor, as_of: String) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let now = people.inner.clock.now();
            let as_of = read_time(&as_of)
                .filter(|as_of| *as_of <= now)
                .map(written_time)
                .ok_or(Refused::Unusable {
                    field: "as_of",
                    message: "Send the as_of that came with the page.",
                })?;
            // Nothing to write where nothing is new: every visit asks this.
            {
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                records.admin_behind(&(&actor).into(), now)?;
                let reader = records.person_behind(&actor, now)?;
                if !people.has_new_events(records, reader, now) {
                    return Ok(());
                }
            }
            people.change(Unsaved::Undone, |records| {
                records.admin_behind(&(&actor).into(), now)?;
                let id = &actor.person().id;
                let reader = records.person_mut(id).ok_or(Refused::SignInEnded)?;
                // Written times of one form sort as text.
                let before = reader.saw_security(&written_time(now));
                if before < Some(&as_of) {
                    reader.saw_security_at = Some(as_of);
                }
                // Reading the page is no change to anything.
                Ok(Vec::new())
            })
        })
        .await?
    }

    /// End every sign-in of somebody else. Nothing says where they were signed
    /// in: that list is theirs alone. `proof` is as in [`Self::prove`].
    pub async fn sign_out_person(
        &self,
        actor: &Actor,
        id: String,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        self.require_admin_over(&by, &id)?;
        self.prove_by(&by, proof, caller.address).await?;
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            let person = records.person(&id).ok_or(Refused::NoSuchPerson)?;
            if !person.has_joined() {
                return Err(Refused::NotJoined);
            }
            Ok(((), records.sign_out_wholly(&id, act).into_iter().collect()))
        })
        .await
    }

    /// End every sign-in on this instance but the one this came with. Agent
    /// keys go on working. `proof` is as in [`Self::prove`].
    pub async fn sign_everyone_out(
        &self,
        actor: &Actor,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        let here = actor.clone();
        self.require_admin(&by)?;
        self.prove_by(&by, proof, caller.address).await?;
        self.as_admin(by, &caller, move |records, act| {
            records.proved_by(act.by, act.now)?;
            let mut entries = Vec::new();
            let own = &here.person().id;
            let own_others = records.sign_out(own, |each| each.fingerprint != here.sign_in());
            if !own_others.is_empty() {
                entries.push(Entry {
                    signed_out: own_others,
                    ..act.own_entry(Action::SignInsEnded)
                });
            }
            let people = records.people.iter().map(|person| person.id.clone());
            let others: Vec<String> = people.filter(|id| id != own).collect();
            for id in others {
                entries.extend(records.sign_out_wholly(&id, act));
            }
            Ok(((), entries))
        })
        .await
    }

    /// The newest first.
    fn events(&self, records: &Records) -> Vec<SecurityEvent> {
        let mut events = self.inner.wrong_guesses.guessing(records);
        events.extend(self.security_events().iter().cloned());
        events.sort_by(|one, other| other.at.cmp(&one.at));
        events
    }

    fn security_events(&self) -> MutexGuard<'_, Vec<SecurityEvent>> {
        self.inner
            .security_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Keep what `entries`, just recorded, hold for the page.
    pub(super) fn keep_security_events(&self, entries: &[Entry]) {
        let mut events = self.security_events();
        for entry in entries {
            // As the record has it, so that a start reads the same.
            let written = serde_json::to_value(entry).unwrap_or_default();
            events.extend(event_in(&written));
        }
        keep_newest(&mut events, EVENTS_KEPT);
    }

    /// The same from the whole activity record, once at the start.
    pub(super) fn read_security_events(&self, state_dir: &Path) {
        match activity::read(state_dir) {
            Ok(written) => {
                let mut events = self.security_events();
                events.extend(written.iter().filter_map(event_in));
                keep_newest(&mut events, EVENTS_KEPT);
            }
            Err(error) => {
                tracing::warn!("The Security page misses what happened before this start: {error}");
            }
        }
    }
}

impl SecurityEvent {
    /// One dated later than `now` is from before the clock was set back. It
    /// waits for its moment: nobody could mark it as seen until then.
    fn is_new_to(&self, admin: &Person, now: &String) -> bool {
        self.at <= *now && admin.saw_security(now).is_none_or(|saw| self.at > *saw)
    }
}

impl Person {
    /// When they last saw the page. A moment later than `now` is from before
    /// the clock was set back and would hide what happens until then.
    fn saw_security(&self, now: &String) -> Option<&String> {
        self.saw_security_at.as_ref().filter(|saw| *saw <= now)
    }
}

impl Records {
    /// End every sign-in of the person with this ID, with the entry for it when
    /// there was any.
    fn sign_out_wholly(&mut self, id: &str, act: &Act<'_>) -> Option<Entry> {
        let signed_out = self.sign_out(id, |_| true);
        let person = self.people.iter().find(|person| person.id == id)?;
        (!signed_out.is_empty()).then(|| Entry {
            signed_out,
            ..act.entry(Action::PersonSignedOut, person)
        })
    }
}

/// What a line of the activity record holds for the page.
fn event_in(entry: &serde_json::Value) -> Option<SecurityEvent> {
    let text = |place: &str| entry.pointer(place)?.as_str().map(str::to_string);
    let is_admin_key = entry["level"] == "admin";
    let action = serde_json::from_value(entry["action"].clone()).ok()?;
    let what = match action {
        Action::AdminMade => Happened::AdminMade,
        Action::KeyMade if is_admin_key => Happened::AdminKeyMade,
        // Raised to it. One that was at admin already has no earlier level.
        Action::KeyChanged if is_admin_key && entry["earlier_level"].is_string() => {
            Happened::AdminKeyMade
        }
        Action::SecondStepLifted => Happened::SecondStepLifted,
        Action::ResetLinkUsed => Happened::WayInReset,
        Action::AuthenticatorRemoved => Happened::CodeRemoved,
        // Not one's own, which has no person beside the actor.
        Action::TieRemoved if entry["person"].is_object() => Happened::AccountRemoved,
        Action::ServiceConnected => Happened::ServiceConnected,
        Action::ServiceChanged => Happened::ServiceChanged,
        Action::ServiceDisconnected => Happened::ServiceDisconnected,
        _ => return None,
    };
    let key = text("/new_name").or_else(|| text("/key/name"));
    Some(SecurityEvent {
        at: text("/at")?,
        what,
        by: text("/actor/sign_in_name"),
        person: text("/person/sign_in_name"),
        key: key.filter(|_| what == Happened::AdminKeyMade),
        service: text("/service"),
        tries: None,
    })
}
