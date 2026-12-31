//! Wrong guesses slow down (ADR-58 decision 7): a wrong password, a wrong
//! code, a wrong agent key or a wrong one-time link, counted by the address
//! they come from, and at a sign-in name when many addresses guess at it.
//! Nothing is ever locked: whoever waits half a minute may try again.
//!
//! What slows a try down is in memory only, so a restart forgets it. The
//! instance state file keeps how many there were, by day.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::Refused;
use super::files::{Records, read_time, written_time};
use super::security::{Happened, SecurityEvent, TriedName, WrongTries};
use crate::arrival::network_of;
use crate::clock::Clock;
use crate::instance_state::InstanceStateStore;

/// This many wrong guesses within [`WINDOW`] pass before the next one waits.
const GUESSES: usize = 10;
const WINDOW: Duration = Duration::from_secs(30 * 60);
/// From the last wrong guess to the next try.
const WAIT: Duration = Duration::from_secs(30);
/// While tries still being checked could be the guess too many.
const WAIT_FOR_THE_OTHERS: Duration = Duration::from_secs(1);
/// The tries at a name are spaced out once this many addresses guessed at it
/// within [`WINDOW`]. Fewer, and the count of each does it.
const MANY_ADDRESSES: usize = 3;
/// How many addresses, names and devices are counted at once. Someone with
/// more addresses than that makes the oldest go, and never the memory grow.
const COUNTED_AT_ONCE: usize = 10_000;
/// This many wrong guesses at one person's name today and the day before are no
/// longer somebody who forgot their password, and the admins hear of it.
pub(super) const GUESSING_FROM: u64 = 30;

/// The section of the instance state file with the counts by day.
const SECTION: &str = "wrong_guesses";
/// Today's included.
const DAYS_KEPT: Duration = Duration::from_secs(29 * 24 * 60 * 60);
const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// A crash loses these counts, and a flood of guesses does not become a flood
/// of writes.
const SAVE_EVERY: Duration = Duration::from_secs(60);

/// What was wrong. The names are in the log, in a format the manual promises.
#[derive(Clone, Copy)]
pub(super) enum Wrong {
    Password,
    Code,
    AgentKey,
    Link,
}

/// What tries are counted under.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Key {
    /// `None` is every address Hatchdoor cannot see.
    Address(Option<IpAddr>),
    /// A sign-in name as somebody typed it, which can be a password typed in
    /// the wrong field: salted and hashed, so not even the memory has it.
    Name([u8; 32]),
    /// A browser that signed in as the person before, by its fingerprint.
    Device(String),
    /// The reset link of the person with this ID.
    ResetOf(String),
}

struct Guess {
    at: SystemTime,
    /// Of a wrong agent key or link, so that the same one again is no second
    /// guess.
    secret: Option<blake3::Hash>,
}

#[derive(Default)]
struct Window {
    /// The newest [`GUESSES`] at most, oldest first.
    wrong: VecDeque<Guess>,
    /// The last [`MANY_ADDRESSES`] different addresses that guessed, and when.
    /// The newest guesses alone do not tell: addresses that take turns of ten
    /// would look like one or two.
    from: VecDeque<(Option<IpAddr>, SystemTime)>,
    /// Tries that are being checked.
    under_way: usize,
}

impl Window {
    /// A guess dated after `now` is from before the clock was set back.
    fn forget_the_old(&mut self, now: SystemTime) {
        let is_recent = |at: SystemTime| {
            now.duration_since(at)
                .map_or(at <= now + WAIT, |since| since < WINDOW)
        };
        self.wrong.retain(|guess| is_recent(guess.at));
        self.from.retain(|(_, at)| is_recent(*at));
    }

    fn wait(&self, key: &Key, now: SystemTime) -> Option<Duration> {
        let enough = self.wrong.len() >= GUESSES
            && (!matches!(key, Key::Name(_)) || self.from.len() >= MANY_ADDRESSES);
        if enough && let Some(last) = self.wrong.back() {
            let since = now.duration_since(last.at).unwrap_or_default();
            if since < WAIT {
                return Some(WAIT - since);
            }
        }
        (self.under_way > 0 && self.wrong.len() + self.under_way >= GUESSES)
            .then_some(WAIT_FOR_THE_OTHERS)
    }

    fn add(&mut self, guess: Guess, from: Option<IpAddr>) {
        self.from.retain(|(address, _)| *address != from);
        if self.from.len() == MANY_ADDRESSES {
            self.from.pop_front();
        }
        self.from.push_back((from, guess.at));
        if self.wrong.len() == GUESSES {
            self.wrong.pop_front();
        }
        self.wrong.push_back(guess);
    }
}

/// One day's, for the Security page an admin gets.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Day {
    passwords: u64,
    codes: u64,
    agent_keys: u64,
    links: u64,
    /// Tries that had to wait.
    slowed: u64,
    /// Requests over plain HTTP from outside.
    plain_http: u64,
    /// Wrong passwords and codes at the name of somebody here, by their ID.
    people: BTreeMap<String, u64>,
    /// When the guesses at somebody's name since the day before were
    /// [`GUESSING_FROM`] or more for the first time that day.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    guessing: BTreeMap<String, String>,
    /// At a name nobody here has. The name itself is kept nowhere.
    nobody: u64,
}

#[derive(Default)]
struct Counted {
    windows: HashMap<Key, Window>,
    /// By the date in UTC, as `2027-01-15`.
    days: BTreeMap<String, Day>,
    saved_at: Option<SystemTime>,
    unsaved: bool,
}

pub(super) struct WrongGuesses {
    counted: Mutex<Counted>,
    /// Held through a write to the disk, which must not hold up the count.
    saving: Mutex<()>,
    /// `None` where nothing is kept: a demo, and a test's bare state.
    store: Option<InstanceStateStore>,
    clock: Clock,
    salt: [u8; 32],
}

impl WrongGuesses {
    pub fn new(store: Option<InstanceStateStore>, clock: Clock) -> Self {
        let mut salt = [0; 32];
        if let Err(error) = getrandom::fill(&mut salt) {
            // Names are hashed all the same.
            tracing::warn!("No random numbers for the count of wrong guesses: {error}");
        }
        let days = store.as_ref().and_then(|store| store.section(SECTION));
        let mut counted = Counted {
            days: days.unwrap_or_default(),
            ..Counted::default()
        };
        counted.forget_old_days(clock.now());
        Self {
            counted: Mutex::new(counted),
            saving: Mutex::new(()),
            store,
            clock,
            salt,
        }
    }

    /// The counts `store` holds, for a demo, which saves none.
    pub fn as_saved(store: &InstanceStateStore, clock: Clock) -> Self {
        Self {
            store: None,
            ..Self::new(Some(store.clone()), clock)
        }
    }

    fn counted(&self) -> MutexGuard<'_, Counted> {
        self.counted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The key of a sign-in name, given as names are compared.
    pub fn name(&self, name: &str) -> Key {
        Key::Name(*blake3::keyed_hash(&self.salt, name.as_bytes()).as_bytes())
    }

    /// Start a try from `address`, or say how long it has to wait. A wrong
    /// guess counts under the address and each of `also`.
    ///
    /// `own` is for someone who showed already that they are no stranger: a
    /// browser the person signed in with before, or the holder of their reset
    /// link. They wait for their own wrong guesses and for nobody else's.
    /// Otherwise whoever keeps guessing at a name, or behind the same proxy,
    /// takes every turn and locks its owner out.
    pub fn begin(
        self: &Arc<Self>,
        address: Option<IpAddr>,
        own: Option<Key>,
        also: Option<Key>,
    ) -> Result<Try, Refused> {
        let by_address = Key::Address(address.map(counted_as));
        let now = self.clock.now();
        let (waits_for, others) = match own {
            Some(own) => (vec![own], [Some(by_address), also]),
            None => (
                [Some(by_address), also].into_iter().flatten().collect(),
                [None, None],
            ),
        };
        let mut counted = self.counted();
        counted.forget_old_days(now);
        if counted.unsaved {
            self.save_if_due(counted, now);
            counted = self.counted();
        }
        let wait = waits_for
            .iter()
            .filter_map(|key| counted.wait(key, now))
            .max();
        if let Some(wait) = wait {
            drop(counted);
            return Err(self.slowed(address, wait, now));
        }
        for key in &waits_for {
            counted.window(key, now).under_way += 1;
        }
        drop(counted);
        Ok(Try {
            guesses: Arc::clone(self),
            address,
            waits_for,
            others: others.into_iter().flatten().collect(),
        })
    }

    /// Count a key or a link code that opens nothing. The one that does is
    /// 256 random bits, so it is looked up before this and never waits. The
    /// same wrong one again is no new guess: an agent whose key was cancelled
    /// asks every minute, and would keep everybody at its address waiting.
    pub fn wrong_secret(
        self: &Arc<Self>,
        wrong: Wrong,
        address: Option<IpAddr>,
        secret: &str,
    ) -> Result<(), Refused> {
        let from = address.map(counted_as);
        let key = Key::Address(from);
        let secret = Some(blake3::keyed_hash(&self.salt, secret.as_bytes()));
        let now = self.clock.now();
        let mut counted = self.counted();
        let wait = counted.wait(&key, now);
        if counted.knows(&key, secret) {
            return Ok(());
        }
        if let Some(wait) = wait {
            drop(counted);
            return Err(self.slowed(address, wait, now));
        }
        let at = now;
        counted.window(&key, now).add(Guess { at, secret }, from);
        drop(counted);
        self.note(wrong.event(), address, now, |day| *wrong.of(day) += 1);
        Ok(())
    }

    /// Plain HTTP from outside, which the door refused.
    pub fn plain_http(self: &Arc<Self>, address: Option<IpAddr>) {
        let now = self.clock.now();
        self.note("plain_http_refused", address, now, |day| {
            day.plain_http += 1;
        });
    }

    fn slowed(
        self: &Arc<Self>,
        address: Option<IpAddr>,
        wait: Duration,
        now: SystemTime,
    ) -> Refused {
        self.note("too_many_tries", address, now, |day| day.slowed += 1);
        Refused::TooManyTries(wait)
    }

    /// Write the log line and add to the day's counts.
    ///
    /// Tools such as fail2ban read this line, and the manual promises its
    /// format. It is all message and no fields, so that no colour codes come
    /// in between, and belongs to no request, whose address would be in it as
    /// somebody typed it.
    fn note(
        self: &Arc<Self>,
        event: &str,
        address: Option<IpAddr>,
        now: SystemTime,
        add: impl FnOnce(&mut Day),
    ) {
        let address = address.map_or_else(
            || "unknown".to_string(),
            |address| address.to_canonical().to_string(),
        );
        tracing::warn!(parent: None, "Security: event={event} address={address}");
        let mut counted = self.counted();
        counted.forget_old_days(now);
        let today = date(now);
        // One after today is from before the clock was set back. Only a count
        // drops it: a computer can start before it knows the time.
        counted.days.retain(|day, _| *day <= today);
        add(counted.days.entry(today).or_default());
        counted.unsaved = true;
        self.save_if_due(counted, now);
    }

    fn save_if_due(self: &Arc<Self>, mut counted: MutexGuard<'_, Counted>, now: SystemTime) {
        let is_due = counted.saved_at.is_none_or(|saved| {
            now.duration_since(saved)
                .map_or(true, |since| since >= SAVE_EVERY)
        });
        if is_due && self.store.is_some() {
            counted.saved_at = Some(now);
            drop(counted);
            let guesses = Arc::clone(self);
            // Nobody waits for it, and a failure is in the log.
            tokio::task::spawn_blocking(move || guesses.save());
        }
    }

    /// The counts of the last 30 days, with the names `records` has for whom
    /// they were at. Somebody removed since is left out.
    pub fn tries(&self, records: &Records) -> WrongTries {
        let now = self.clock.now();
        let mut counted = self.counted();
        counted.forget_old_days(now);
        let day_before = now.checked_sub(A_DAY).map(date);
        let mut all = WrongTries::default();
        let mut people: BTreeMap<&String, (u64, u64)> = BTreeMap::new();
        for (date, day) in &counted.days {
            let lately = |count: u64| {
                if Some(date) >= day_before.as_ref() {
                    count
                } else {
                    0
                }
            };
            all.passwords += day.passwords;
            all.codes += day.codes;
            all.agent_keys += day.agent_keys;
            all.links += day.links;
            all.made_to_wait += day.slowed;
            all.plain_http += day.plain_http;
            all.nobody += day.nobody;
            all.nobody_lately += lately(day.nobody);
            for (id, count) in &day.people {
                let tries = people.entry(id).or_default();
                tries.0 += count;
                tries.1 += lately(*count);
            }
        }
        for (id, (tries, lately)) in people {
            if let Some(person) = records.person(id) {
                all.names.push(TriedName {
                    person_id: person.id.clone(),
                    sign_in_name: person.sign_in_name.clone(),
                    has_code: person.authenticator.is_some(),
                    tries,
                    lately,
                });
            }
        }
        all.names.sort_by_key(|name| std::cmp::Reverse(name.tries));
        all
    }

    /// Each run of days on which somebody guessed at the name of a person here,
    /// as one event from the first of them on.
    pub fn guessing(&self, records: &Records) -> Vec<SecurityEvent> {
        let counted = self.counted();
        let mut events = Vec::new();
        for person in records.people.iter().filter(|person| person.is_here()) {
            let mut run: Option<(SecurityEvent, String)> = None;
            let mut earlier: Option<(&String, u64)> = None;
            for (date, day) in &counted.days {
                let tries = day.people.get(&person.id).copied().unwrap_or_default();
                let earlier = earlier.replace((date, tries));
                let Some(began) = day.guessing.get(&person.id) else {
                    continue;
                };
                match &mut run {
                    Some((event, last)) if day_after(last).as_ref() == Some(date) => {
                        event.tries = event.tries.map(|before| before + tries);
                        last.clone_from(date);
                    }
                    _ => {
                        events.extend(run.take().map(|(event, _)| event));
                        let day_before =
                            earlier.filter(|(day, _)| day_after(day).as_ref() == Some(date));
                        let tries = tries + day_before.map_or(0, |(_, tries)| tries);
                        let event = SecurityEvent {
                            at: began.clone(),
                            what: Happened::Guessing,
                            by: None,
                            person: Some(person.sign_in_name.clone()),
                            key: None,
                            service: None,
                            tries: Some(tries),
                        };
                        run = Some((event, date.clone()));
                    }
                }
            }
            events.extend(run.map(|(event, _)| event));
        }
        // Fewer are left of a run whose first day is off the counts.
        events.retain(|event| event.tries >= Some(GUESSING_FROM));
        events
    }

    /// Write what was counted since the last time. Waits for the disk.
    pub fn save(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let _saving = self
            .saving
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let days = {
            let mut counted = self.counted();
            if !std::mem::take(&mut counted.unsaved) {
                return;
            }
            counted.days.clone()
        };
        if let Err(error) = store.write_section(SECTION, &days) {
            self.counted().unsaved = true;
            tracing::warn!("Could not save how many wrong guesses there were: {error}");
        }
    }
}

impl Counted {
    fn forget_old_days(&mut self, now: SystemTime) {
        let before = self.days.len();
        let first = now.checked_sub(DAYS_KEPT).map(date);
        self.days.retain(|day, _| Some(day) >= first.as_ref());
        self.unsaved |= self.days.len() < before;
    }

    fn wait(&mut self, key: &Key, now: SystemTime) -> Option<Duration> {
        let window = self.windows.get_mut(key)?;
        window.forget_the_old(now);
        window.wait(key, now)
    }

    fn window(&mut self, key: &Key, now: SystemTime) -> &mut Window {
        if self.windows.len() >= COUNTED_AT_ONCE && !self.windows.contains_key(key) {
            self.make_room(now);
        }
        self.windows.entry(key.clone()).or_default()
    }

    /// Whether this wrong key or link is among the guesses counted there.
    fn knows(&self, key: &Key, secret: Option<blake3::Hash>) -> bool {
        (self.windows.get(key))
            .is_some_and(|window| window.wrong.iter().any(|guess| guess.secret == secret))
    }

    fn make_room(&mut self, now: SystemTime) {
        self.windows.retain(|_, window| {
            window.forget_the_old(now);
            window.under_way > 0 || !window.wrong.is_empty()
        });
        if self.windows.len() < COUNTED_AT_ONCE {
            return;
        }
        // A tenth at once, or every guess of a flood would look through all.
        let mut last: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, window)| window.under_way == 0)
            .filter_map(|(key, window)| Some((window.wrong.back()?.at, key.clone())))
            .collect();
        last.sort_unstable_by_key(|(at, _)| *at);
        for (_, key) in last.into_iter().take(COUNTED_AT_ONCE / 10) {
            self.windows.remove(&key);
        }
    }
}

impl Wrong {
    fn event(self) -> &'static str {
        match self {
            Self::Password => "wrong_password",
            Self::Code => "wrong_code",
            Self::AgentKey => "wrong_agent_key",
            Self::Link => "wrong_link",
        }
    }

    fn of(self, day: &mut Day) -> &mut u64 {
        match self {
            Self::Password => &mut day.passwords,
            Self::Code => &mut day.codes,
            Self::AgentKey => &mut day.agent_keys,
            Self::Link => &mut day.links,
        }
    }
}

/// One IPv6 connection owns a whole /64 and can use a new address for every
/// guess.
fn counted_as(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        address @ IpAddr::V4(_) => address,
        address @ IpAddr::V6(_) => network_of(address, 64),
    }
}

fn date(at: SystemTime) -> String {
    let mut written = written_time(at);
    written.truncate("2027-01-15".len());
    written
}

/// The date after `date`.
fn day_after(day: &str) -> Option<String> {
    read_time(&format!("{day}T00:00:00Z")).map(|start| date(start + A_DAY))
}

/// A try that is being checked. Until it is over it counts as a guess, so a
/// burst of them gets no further than one after the other.
pub(super) struct Try {
    guesses: Arc<WrongGuesses>,
    address: Option<IpAddr>,
    waits_for: Vec<Key>,
    others: Vec<Key>,
}

impl Try {
    /// It was wrong. `person` is whom it was at, when they are here.
    pub fn was(&self, wrong: Wrong, person: Option<&str>) {
        let from = self.address.map(counted_as);
        let at = self.guesses.clock.now();
        let mut counted = self.guesses.counted();
        for key in self.waits_for.iter().chain(&self.others) {
            let guess = Guess { at, secret: None };
            counted.window(key, at).add(guess, from);
        }
        let day_before = at.checked_sub(A_DAY).map(date).unwrap_or_default();
        let day_before = counted.days.get(&day_before);
        let tries_before = person
            .and_then(|id| day_before?.people.get(id).copied())
            .unwrap_or_default();
        drop(counted);
        self.guesses.note(wrong.event(), self.address, at, |day| {
            *wrong.of(day) += 1;
            match person {
                Some(id) => {
                    let tries = day.people.entry(id.to_string()).or_default();
                    *tries += 1;
                    if tries_before + *tries >= GUESSING_FROM && !day.guessing.contains_key(id) {
                        day.guessing.insert(id.to_string(), written_time(at));
                    }
                }
                // At a link nobody typed a name.
                None if matches!(wrong, Wrong::Link) => {}
                None => day.nobody += 1,
            }
        });
    }
}

impl Try {
    /// The same for a key somebody may have chosen themselves, which was looked
    /// at slowly. As in [`WrongGuesses::wrong_secret`], the same one again is no
    /// new guess, also when several with it were looked at together.
    pub fn was_no_key(&self, secret: &str) {
        let from = self.address.map(counted_as);
        let at = self.guesses.clock.now();
        let secret = Some(blake3::keyed_hash(&self.guesses.salt, secret.as_bytes()));
        let key = Key::Address(from);
        let mut counted = self.guesses.counted();
        if counted.knows(&key, secret) {
            return;
        }
        counted.window(&key, at).add(Guess { at, secret }, from);
        drop(counted);
        let wrong = Wrong::AgentKey;
        self.guesses
            .note(wrong.event(), self.address, at, |day| *wrong.of(day) += 1);
    }
}

impl Drop for Try {
    fn drop(&mut self) {
        let mut counted = self.guesses.counted();
        for key in &self.waits_for {
            if let Some(window) = counted.windows.get_mut(key) {
                window.under_way = window.under_way.saturating_sub(1);
            }
        }
    }
}
