//! People and access (ADR-58): who a request acts as.
//!
//! The one place that turns a presented credential into an [`Actor`], and
//! that changes who can sign in. Every change here is made together with its
//! activity record entry (ADR-62). A door (a web handler, a middleware, the
//! command on the server) hands over what it was given and gets an answer
//! back. It decides nothing itself.
//!
//! What is on file lives in the state folder (ADR-61): `files` for people,
//! sign-ins, access to Vaults and agent keys, `setup_link` for the link a fresh instance waits on, `activity`
//! for the record. The server reads the first two once, at its start, and is
//! the only one that writes them.

mod activity;
mod actor;
mod agent_keys;
mod authenticator;
mod circles;
mod demo_person;
mod device;
mod doer;
mod files;
mod fingerprint;
mod getting_back_in;
mod groups;
mod homes;
mod invite;
mod managing;
mod old_web_token;
mod one_time_link;
mod own_page;
mod password_rules;
mod refusals;
mod rules;
pub mod saved_copies;
mod security;
mod server_settings;
mod service_exchange;
mod service_sign_out;
mod setup_link;
mod sign_in_name;
mod sign_in_service;
mod tie;
mod token_from_2x;
#[cfg(test)]
pub(crate) use service_exchange::reach_a_sign_in_service;
mod vault_access;
mod was_public;
mod wrong_guesses;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime};

use tokio::sync::Semaphore;

pub use actor::{Actor, PersonRef};
pub use agent_keys::{
    Agent, KeyChange, KeyLevel, KeyVaults, ListedKey, MadeKey, NewKey, NoticedKey, sent,
};
pub use circles::Circle;
pub use demo_person::{DEMO_PERSON, DemoChoices, DemoStart, named_in as demo_person_in};
pub use doer::Doer;
pub use getting_back_in::{GettingBackIn, Resetting, print_reset_link};
pub use groups::AddedGroup;
pub use invite::{Invited, Joining};
pub use managing::{Added, PeopleList};
pub use one_time_link::OneTimeLink;
pub use own_page::{NewPassword, OwnPage, PasswordAlone};
pub use refusals::DEMO_CHANGES_NOTHING;
pub use rules::{
    LONGEST_SIGN_IN_DAYS, SECOND_STEP, SECOND_STEP_CHOICES, SIGN_IN_DAYS, SignInRules, days,
};
pub use security::SecurityReport;
pub use sign_in_service::{NewService, OldService, SignInService};
pub use tie::{Arrived, CameBack, CodeAlong, Departure, HalfWayIn, TRIP_LASTS};
pub use token_from_2x::LeftBy2x;
pub use vault_access::{
    Denied, Holder, Level, MadeBy, NamedVault, Need, Reach, VaultAccess, VaultChange, WhoHasAccess,
};

use crate::clock::Clock;
use crate::home_folders::HomeFolders;
use crate::instance_state::InstanceStateStore;
use crate::vault_registry::VaultId;
use activity::{Action, Entry, EntryActor, EntryPerson};
use authenticator::{Authenticator, Key, WrongCode};
use files::{
    CameFrom, KnownDevice, Loaded, Notice, NoticeKind, NoticeOf, Person, Records, SignIn, WayIn,
    read_time, written_time,
};
use getting_back_in::ListedReset;
use managing::Act;
use security::SecurityEvent;
use service_sign_out::{Heard, SignedOutThere};
use tie::{ErrandTrip, HalfWay, KeptProvider, Through};
use token_from_2x::SeenToken;
use vault_access::named_in;
use was_public::PublicTime;
use wrong_guesses::{Key as CountedUnder, Try, Wrong, WrongGuesses};

/// How long one lasts without being used, when the person did not ask to stay
/// signed in.
const LONGEST_PAUSE: Duration = Duration::from_secs(24 * 60 * 60);
/// The moment of a sign-in's last use is saved this often at most, so a crash
/// loses these minutes and a request seldom waits for the disk.
const SAVE_USES_EVERY: Duration = Duration::from_secs(10 * 60);

/// Checking a password takes 19 MiB and a processor for a moment, and anyone
/// can ask for it. This many at a time; the others wait.
const PASSWORD_CHECKS_AT_ONCE: usize = 4;
/// Anyone can also make this server ask the outside sign-in service something.
const SERVICE_TRIPS_AT_ONCE: usize = 8;

/// The way in of a sign-in made with a password.
const PASSWORD: &str = "password";
/// And of one made through the outside sign-in service.
const SERVICE: &str = "service";
/// What the activity record calls the way in of whoever ran a command there.
const ON_THE_SERVER: &str = "server";
/// And that of an agent.
const AGENT_KEY: &str = "agent_key";

/// The longest device description kept, in characters. Browsers send about
/// 120.
const DEVICE_MAX_CHARS: usize = 300;

/// How many devices of one person are remembered. A script that keeps no
/// cookies is a new one at each sign-in.
const DEVICES_REMEMBERED: usize = 50;
/// How many of those can be ones nobody vouched for before they make room for
/// each other. Below that the oldest of the others goes.
const STRANGERS_REMEMBERED: usize = 25;
/// How many things of one [`NoticeKind`] a person is told about at once. The
/// oldest go first.
const NOTICES_KEPT: usize = 20;

/// The section of the instance state file that says the people files were
/// written here. From then on, files that are gone are damage and not a fresh
/// install (ADR-61 decision 8).
const WRITTEN_SECTION: &str = "people";
/// The files that joined the first two later, each with what that section says
/// once it was written too.
const LATER_FILES: [(&str, &str); 2] = [
    ("vault_access", files::VAULT_ACCESS_FILE),
    ("agent_keys", files::AGENT_KEYS_FILE),
];

/// Where this instance stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Nobody has set it up yet.
    NotSetUp,
    SetUp,
    /// The people files cannot be read, so nobody gets in.
    Damaged,
}

/// What a request says about where it comes from, for the activity record.
#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub address: Option<IpAddr>,
    /// The request came over HTTPS.
    pub https: bool,
    /// The request has a header that only a proxy adds, and nobody named that
    /// proxy.
    pub through_proxy: bool,
    /// The browser's or script's own description of itself.
    pub user_agent: Option<String>,
    /// The marks this instance gave it at earlier sign-ins. Usually one.
    pub device_marks: Vec<String>,
}

impl Caller {
    fn came_from(&self) -> CameFrom {
        CameFrom {
            address: self
                .address
                .map(|address| address.to_canonical().to_string()),
            through_proxy: self.through_proxy,
            device: self
                .user_agent
                .as_deref()
                .and_then(|raw| crate::instance_state::clean_line(raw, DEVICE_MAX_CHARS)),
        }
    }
}

/// What someone picks or signs in with, and whether they asked to stay signed
/// in.
pub struct Credentials {
    pub sign_in_name: String,
    pub password: String,
    /// The six digits their authenticator app shows.
    pub authenticator_code: Option<String>,
    /// The key they gave that app, from someone who has none on file.
    pub authenticator_key: Option<String>,
    pub keep: bool,
}

/// A key someone can add to their authenticator app. Nothing keeps it: it goes
/// on file once they send it back with the code their app then shows.
#[derive(Clone, PartialEq, Eq)]
pub struct NewAuthenticator {
    /// To type or paste in the app.
    pub key: Key,
    /// The `otpauth://` address that opens the app with the key in it.
    pub address: String,
    /// That address as a code to scan, one string of `0` and `1` per row.
    pub scan: Vec<String>,
}

/// The address and the code to scan hold the key too, so none of it is shown.
impl std::fmt::Debug for NewAuthenticator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("NewAuthenticator(hidden)")
    }
}

impl NewAuthenticator {
    fn for_person(sign_in_name: &str) -> Result<Self, Refused> {
        let key = Key::fresh().map_err(Refused::Failed)?;
        Ok(Self {
            address: key.address(sign_in_name),
            scan: key.scan(sign_in_name).map_err(Refused::Failed)?,
            key,
        })
    }
}

/// A sign-in just made. The code is what the cookie carries, and exists
/// nowhere else.
pub struct NewSignIn {
    pub code: String,
    pub keep: bool,
    pub actor: Actor,
    /// What the browser keeps, after the sign-in ends too, to be known by.
    pub device_mark: String,
}

/// How someone who comes in by a one-time link gets in from now on.
struct FirstWayIn {
    way_in: WayIn,
    authenticator: Option<Authenticator>,
    /// The outside service they came through, or `None` after a password.
    through: Option<Through>,
    keep: bool,
}

impl FirstWayIn {
    /// Put it on file for `person`.
    fn give_to(self, person: &mut Person) {
        person.ways_in = vec![self.way_in];
        person.use_authenticator(self.authenticator);
    }

    /// Whether `records` still take it.
    fn check(&self, records: &Records) -> Result<(), Refused> {
        match &self.way_in {
            WayIn::Password { .. } => Ok(()),
            WayIn::Tie(tie) => records.is_free(tie),
        }
    }

    /// What the record says of the link they used.
    fn entry(&self, act: &Act<'_>, action: Action) -> Along {
        let mut along = act.only(action);
        if let WayIn::Tie(tie) = &self.way_in {
            for entry in &mut along.entries {
                entry.service = Some(tie.service_name.clone());
            }
        }
        along
    }
}

/// What a new sign-in comes with.
struct Along {
    entries: Vec<Entry>,
    /// What the person hears of on their other devices, and the admin behind
    /// it.
    news: Vec<(NoticeOf, Option<String>)>,
}

/// What becomes of a change the disk does not take.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsaved {
    /// None of it happened.
    Undone,
    /// It holds until a restart, or until a later change is saved with it.
    Kept,
}

/// Why nobody was signed in, no setup or invite was finished, or a change to
/// a person was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A wrong name, a wrong password or a removed person: one answer for all
    /// three.
    WrongNameOrPassword,
    /// The password is right, and the code of the person's app is missing.
    CodeNeeded,
    /// The password will do, and the person has no authenticator app on file.
    AuthenticatorNeeded(Box<NewAuthenticator>),
    /// The password is right, and the code is not.
    WrongCode(WrongCode),
    /// Nobody has set the instance up.
    NotSetUp,
    /// The setup link was used, has ended or never was one.
    DeadSetupLink,
    /// Not the web token this instance had on 2.x.
    WrongOldToken,
    /// It had none, or somebody finished the setup since.
    DeadOldToken,
    /// The chosen name or password will not do. The words say why.
    Unusable {
        field: &'static str,
        message: &'static str,
    },
    /// The sign-in the change came with has ended meanwhile.
    SignInEnded,
    /// The change needs proof that it is really them, and nobody gave any
    /// here in the last 15 minutes.
    ProofNeeded,
    /// The same of someone with no authenticator app, who proves it with their
    /// password.
    PasswordProofNeeded,
    /// The same of someone who has only the outside service, by its name. They
    /// prove it with a fresh sign-in there.
    ServiceProofNeeded(String),
    /// And of someone who has nothing left that works, because their service is
    /// not connected any more.
    NoProofPossible,
    WrongProof(WrongCode),
    WrongPasswordProof,
    /// They came back from the service, by its name, with an account that is not
    /// the one on file.
    AnotherAccount(String),
    /// It did not say that they signed in there just now.
    NotFresh(String),
    /// It says that they did, in a way that is easy to steal.
    WeakProof(String),
    /// Someone who needs a code cannot stop using theirs.
    CodeStays,
    WrongCurrentPassword,
    /// The person has no password to change or remove.
    NoPassword,
    /// They have one already, which is changed and not added.
    HasAPassword,
    /// The new app does not hold the key it was given.
    WrongNewCode(WrongCode),
    /// It would leave the person with no way to sign in.
    LastWayIn,
    /// The same by a change of the service with this name.
    ServiceIsOnlyWayIn(String),
    /// Somebody else changed the service since this change began.
    ServiceChangedMeanwhile,
    /// The person is not signed in there.
    NoSuchSignIn,
    /// The invite link was used, ran out, was replaced or cancelled, or never
    /// was one: one answer for all of them.
    DeadInvite,
    /// The same for a reset link.
    DeadReset,
    /// A reset link takes no password before the code of the person's app was
    /// given on its page, in the last 15 minutes.
    PhoneProofNeeded,
    /// An admin gave whoever is joining this other name meanwhile.
    Renamed(String),
    /// Only an admin does this.
    NotAnAdmin,
    /// An admin does this for others only.
    NotYourself,
    /// It would leave the instance without an admin.
    LastAdmin,
    NoSuchPerson,
    /// Someone here has that sign-in name.
    NameTaken(String),
    /// Someone signed in with that name before, and it stays theirs.
    NameUsedBefore(String),
    /// The person never signed in yet.
    NotJoined,
    /// The person has no use for an invite link any more.
    AlreadyJoined,
    /// They do not reach the Vault, or not at the level the change needs.
    NoVaultAccess(Denied),
    /// The owner of a Vault has it whole, so nobody grants it to them or takes
    /// it from them.
    OwnsTheVault,
    NoSuchGroup,
    /// Another group has that name.
    GroupNameTaken(String),
    /// The Vault is not shared with that person or group.
    NoSuchGrant,
    /// Cancelled already, or not a key of that person.
    NoSuchKey,
    /// A key past its end date can only go off the list.
    KeyEnded,
    /// The key of an agent stops short of what it asks.
    KeyTooLow {
        has: KeyLevel,
        needs: KeyLevel,
    },
    /// It takes a person in the web app, whatever the level of the key: it is
    /// about an admin's way in, an admin key or a key of another admin, or [`VaultAccess`] says it needs one.
    NotForAKey,
    /// The token of 2.x ended at this moment, and an agent still sends it.
    TokenFrom2xEnded(SystemTime),
    /// Somebody limited the token of 2.x to some Vaults, so it adds none.
    TokenFrom2xIsLimited,
    /// No outside sign-in service is connected.
    NoService,
    /// The environment names it, so nobody changes it in the web app.
    ServiceSetOnServer,
    /// One is connected already, with this name.
    HasAService(String),
    /// Nothing answered at the address of a new service.
    NothingThere(String),
    /// What answered there is no such service.
    NoServiceThere(String),
    /// It is one, and says that its address is this other one.
    ServiceIsElsewhere(String),
    /// The connected service, by its name, cannot be reached.
    ServiceDown(String),
    /// Its answer does not hold.
    ServiceNotTrusted(String),
    /// It takes no app at an http:// address.
    ServiceRefusesAddress(String),
    /// It sent the browser back without signing anybody in.
    ServiceRefused(String),
    /// The browser came back from a trip to the service that did not begin in
    /// it, or not lately.
    DeadTrip,
    /// The account there belongs to someone else here.
    AccountTaken(String),
    /// The same for somebody on a setup or invite link, who can choose a
    /// password too.
    AccountTakenOnALink(String),
    /// The person has one at that service already.
    TiedAlready(String),
    /// The person has none.
    NoTie,
    /// Too many wrong guesses came before this try, so nothing it sent was
    /// looked at. It may come again after this long.
    TooManyTries(Duration),
    /// The environment names the demo person, so nobody picks one in the web app.
    DemoPersonSetOnServer,
    /// This is a demo, where nothing changes (ADR-63 decision 5).
    Demo,
    /// The people files cannot be read.
    Damaged,
    /// The state folder did not take the change. The reason is for the log.
    Failed(String),
}

/// Everything about people on one instance. Clones share it.
#[derive(Clone)]
pub struct PeopleAccess {
    inner: Arc<Inner>,
}

struct Inner {
    /// Where changes are written. `None` keeps everything in memory: a demo,
    /// which never writes the people files (ADR-63), and a test's bare state.
    state_dir: Option<PathBuf>,
    /// `Some` on a demo.
    demo: Option<OnADemo>,
    /// `None` where nobody is ever added: a test's bare state.
    homes: Option<HomeFolders>,
    /// The instance's bookkeeping file. `None` where nothing is kept.
    instance_state: Option<InstanceStateStore>,
    clock: Clock,
    /// What every request looks at, so nobody holds it during slow work.
    on_file: Mutex<OnFile>,
    /// Held through a change, its writes to the disk included, so that
    /// changes come one after the other. Always taken before `on_file`.
    changing: Mutex<()>,
    password_checks: Arc<Semaphore>,
    service_trips: Arc<Semaphore>,
    /// Its sign-out messages, one after the other.
    sign_out_messages: Arc<Semaphore>,
    heard: Mutex<Heard>,
    signed_out_there: Mutex<Vec<SignedOutThere>>,
    /// What the connected service published about itself, for a while.
    provider: Mutex<Option<KeptProvider>>,
    /// The sign-ins through it that wait for a code.
    half_way: Mutex<Vec<HalfWay>>,
    /// The trips to it that are for more than to sign in.
    errand_trips: Mutex<Vec<ErrandTrip>>,
    wrong_guesses: Arc<WrongGuesses>,
    token_from_2x: Mutex<SeenToken>,
    /// What happened that the admins hear of on the Security page.
    security_events: Mutex<Vec<SecurityEvent>>,
    /// What the setup link starts with, once the server knows.
    setup_address: OnceLock<String>,
}

/// What a demo has in place of a state folder to write in.
struct OnADemo {
    /// The state folder, to read. `None` with nobody picked, when nothing about
    /// the people of the instance is looked at.
    reads_from: Option<PathBuf>,
}

struct OnFile {
    /// `None` when the files are damaged.
    records: Option<Records>,
    uses_saved_at: SystemTime,
    /// When the last use of each agent key was last saved, by the key's ID.
    key_uses_saved: HashMap<Arc<str>, SystemTime>,
}

impl PeopleAccess {
    /// A demo's with nobody picked: nobody is on file, and nothing is read or
    /// written.
    pub fn of_a_demo(clock: Clock) -> Self {
        let mut inner = Self::parts(None, None, None, clock, Some(Records::default()));
        inner.demo = Some(OnADemo { reads_from: None });
        Self {
            inner: Arc::new(inner),
        }
    }

    /// The state folder, for what is read from it at each request.
    fn reads_from(&self) -> Option<&Path> {
        let demo = self.inner.demo.as_ref();
        let read = demo.and_then(|demo| demo.reads_from.as_deref());
        read.or(self.inner.state_dir.as_deref())
    }

    fn holding(
        state_dir: Option<PathBuf>,
        instance_state: Option<InstanceStateStore>,
        homes: Option<HomeFolders>,
        clock: Clock,
        records: Option<Records>,
    ) -> Self {
        let inner = Self::parts(state_dir, instance_state, homes, clock, records);
        Self {
            inner: Arc::new(inner),
        }
    }

    fn parts(
        state_dir: Option<PathBuf>,
        instance_state: Option<InstanceStateStore>,
        homes: Option<HomeFolders>,
        clock: Clock,
        records: Option<Records>,
    ) -> Inner {
        let uses_saved_at = clock.now();
        Inner {
            state_dir,
            demo: None,
            homes,
            wrong_guesses: Arc::new(WrongGuesses::new(instance_state.clone(), clock.clone())),
            instance_state,
            clock,
            on_file: Mutex::new(OnFile {
                records,
                uses_saved_at,
                key_uses_saved: HashMap::new(),
            }),
            changing: Mutex::new(()),
            password_checks: Arc::new(Semaphore::new(PASSWORD_CHECKS_AT_ONCE)),
            service_trips: Arc::new(Semaphore::new(SERVICE_TRIPS_AT_ONCE)),
            sign_out_messages: Arc::new(Semaphore::new(1)),
            heard: Mutex::new(Heard::default()),
            signed_out_there: Mutex::default(),
            provider: Mutex::new(None),
            half_way: Mutex::new(Vec::new()),
            errand_trips: Mutex::new(Vec::new()),
            token_from_2x: Mutex::default(),
            security_events: Mutex::new(Vec::new()),
            setup_address: OnceLock::new(),
        }
    }

    /// Read the people files in `state_dir`, or write empty ones on the first
    /// start. Damage is logged, and the instance then lets nobody in. The
    /// error is a state folder that takes no files. `vaults` are those on the
    /// Vault list: where people signed in before Vaults had owners, the first
    /// admin owns them from now on, as after a setup (ADR-60 decision 11).
    /// `left_by_2x` is what the tokens of 2.x open, at a start right after it.
    pub fn open(
        state_dir: &Path,
        instance_state: &InstanceStateStore,
        vaults: &[VaultId],
        left_by_2x: LeftBy2x,
        homes: HomeFolders,
        clock: Clock,
    ) -> Result<Self, String> {
        let written_before = were_written(instance_state);
        let old_web_token = left_by_2x.web_token.as_deref();
        let records = match files::load(state_dir) {
            Loaded::Usable(mut records) => {
                // Back from 2.x before anybody finished the setup.
                if !written_before && records.people.is_empty() && old_web_token.is_some() {
                    records.old_web_token = old_web_token::fingerprint_of(old_web_token)?;
                    files::write_people(state_dir, &records)?;
                }
                // A first start that was cut between its two writes.
                if !state_dir.join(files::SIGN_INS_FILE).exists() {
                    files::write_sign_ins(state_dir, &records.sign_ins)?;
                }
                if let Some(gone) = later_file_gone(state_dir, instance_state) {
                    Err(files::missing(&gone))
                } else {
                    if !state_dir.join(files::VAULT_ACCESS_FILE).exists() {
                        if let Some(first_admin) = records.first_admin() {
                            records.give_every_vault_to(vaults, &first_admin);
                        }
                        files::write_vaults(state_dir, &records.vaults)?;
                    }
                    // A setup cut short before its last write.
                    let handed_over = records.give_the_token_of_2x_away().is_some();
                    if handed_over || !state_dir.join(files::AGENT_KEYS_FILE).exists() {
                        files::write_keys(state_dir, &records.keys)?;
                    }
                    Ok(records)
                }
            }
            Loaded::Missing if written_before => {
                Err(files::missing(&state_dir.join(files::PEOPLE_FILE)))
            }
            Loaded::Missing => {
                let now = clock.now();
                let token = token_from_2x::key_for(left_by_2x.agents.as_ref(), now)?;
                let records = Box::new(Records {
                    old_web_token: old_web_token::fingerprint_of(old_web_token)?,
                    keys: token.into_iter().collect(),
                    ..Records::default()
                });
                // First: once the people are there, no start makes the token of
                // 2.x a key again.
                files::write_keys(state_dir, &records.keys)?;
                files::write_people(state_dir, &records)?;
                files::write_sign_ins(state_dir, &[])?;
                files::write_vaults(state_dir, &[])?;
                let made = records.keys.iter().map(|key| Entry {
                    key: Some(key.for_an_entry()),
                    level: Some(key.level),
                    ..Entry::new(
                        Action::KeyMade,
                        EntryActor::SERVER,
                        ON_THE_SERVER,
                        &CameFrom::default(),
                        now,
                    )
                });
                let made: Vec<Entry> = made.collect();
                activity::append(state_dir, &made)?;
                made.iter().for_each(activity::log);
                Ok(records)
            }
            Loaded::Damaged(damage) => Err(damage),
        };
        let all_marked = (LATER_FILES.iter()).all(|(mark, _)| was_written(instance_state, mark));
        if !all_marked && records.is_ok() {
            let mut written = serde_json::json!({
                "files_written_by": crate::config::version_string(),
            });
            for (mark, _) in LATER_FILES {
                written[mark] = true.into();
            }
            // Without the mark, a later start would take lost files for a
            // fresh install. It is no reason to stop this one.
            if let Err(error) = instance_state.write_section(WRITTEN_SECTION, &written) {
                tracing::warn!("Could not record that the people files were written: {error}");
            }
        }
        let records = records
            .inspect_err(|damage| {
                tracing::error!(
                    "Nobody can sign in: {damage}. Hatchdoor leaves it as it is. {}",
                    saved_copies::what_to_put_back(state_dir)
                );
            })
            .ok()
            .map(|records| *records);
        let people = Self::holding(
            Some(state_dir.to_path_buf()),
            Some(instance_state.clone()),
            Some(homes),
            clock,
            records,
        );
        people.begin_with_the_last_rules();
        people.read_security_events(state_dir);
        people.make_missing_homes();
        Ok(people)
    }

    fn on_file(&self) -> MutexGuard<'_, OnFile> {
        self.inner
            .on_file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn standing(&self) -> Standing {
        self.on_file().standing()
    }

    /// On an instance nobody has set up: the file with a setup link that
    /// works, made now when there is none. `address` is what the link starts
    /// with.
    pub fn offer_setup_link(&self, address: &str) -> Result<Option<PathBuf>, String> {
        let Some(state_dir) = &self.inner.state_dir else {
            return Ok(None);
        };
        if self.standing() != Standing::NotSetUp {
            return Ok(None);
        }
        let _ = self.inner.setup_address.set(address.to_string());
        let now = self.inner.clock.now();
        if let Some(live) = setup_link::live_file(state_dir, now) {
            return Ok(Some(live));
        }
        setup_link::write(state_dir, setup_link::FIRST_FILE, address, now)?;
        Ok(Some(state_dir.join(setup_link::FIRST_FILE)))
    }

    /// Run `work` on a thread where it may wait for the disk or the processor.
    async fn off_the_async_threads<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> T + Send + 'static,
    ) -> Result<T, Refused> {
        let people = self.clone();
        // That thread has no log of its own to write an entry to.
        let dispatch = tracing::dispatcher::get_default(tracing::Dispatch::clone);
        tokio::task::spawn_blocking(move || {
            tracing::dispatcher::with_default(&dispatch, || work(&people))
        })
        .await
        .map_err(|error| Refused::Failed(format!("the work stopped: {error}")))
    }

    /// The same for work that checks or fingerprints a password. The turn goes
    /// with the work: a caller who hangs up does not end it, so it has to
    /// count until it is done.
    async fn with_a_password_turn<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        self.with_a_turn(&self.inner.password_checks, work).await
    }

    /// And for work that asks the outside sign-in service something.
    async fn with_a_service_turn<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        self.with_a_turn(&self.inner.service_trips, work).await
    }

    async fn with_a_turn<T: Send + 'static>(
        &self,
        turns: &Arc<Semaphore>,
        work: impl FnOnce(&Self) -> Result<T, Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        let turn = Arc::clone(turns)
            .acquire_owned()
            .await
            .map_err(|error| Refused::Failed(error.to_string()))?;
        self.off_the_async_threads(move |people| {
            let _turn = turn;
            work(people)
        })
        .await?
    }

    /// Whether `code`, from a setup link, still opens the setup.
    pub async fn check_setup_code(
        &self,
        code: String,
        address: Option<IpAddr>,
    ) -> Result<(), Refused> {
        self.off_the_async_threads(move |people| {
            let answer = people.setup_code_is_good(people.standing(), &code);
            people.counting_dead_links(answer, &code, address)
        })
        .await?
    }

    /// `answer`, where a link code that opens nothing counts as a wrong guess.
    /// Nobody can guess the setup link of an instance that is set up.
    fn counting_dead_links<T>(
        &self,
        answer: Result<T, Refused>,
        code: &str,
        address: Option<IpAddr>,
    ) -> Result<T, Refused> {
        let is_guess = match &answer {
            Err(Refused::DeadInvite | Refused::DeadReset) => true,
            Err(Refused::DeadSetupLink) => self.standing() == Standing::NotSetUp,
            _ => false,
        };
        if is_guess {
            let guesses = &self.inner.wrong_guesses;
            guesses.wrong_secret(Wrong::Link, address, code)?;
        }
        answer
    }

    /// Plain HTTP from outside the home network, which the door refused.
    pub fn refused_plain_http(&self, address: Option<IpAddr>) {
        self.inner.wrong_guesses.plain_http(address);
    }

    /// Save how many wrong guesses there were. Waits for the disk.
    pub fn save_wrong_guesses(&self) {
        self.inner.wrong_guesses.save();
    }

    fn setup_code_is_good(&self, standing: Standing, code: &str) -> Result<(), Refused> {
        match (standing, &self.inner.state_dir) {
            (Standing::Damaged, _) => Err(Refused::Damaged),
            (Standing::SetUp, _) | (_, None) => Err(Refused::DeadSetupLink),
            (Standing::NotSetUp, Some(state_dir)) => {
                if setup_link::is_live(state_dir, code, self.inner.clock.now()) {
                    Ok(())
                } else {
                    Err(Refused::DeadSetupLink)
                }
            }
        }
    }

    /// Make the first admin and sign them in. They own each of `vaults`, the
    /// ones the instance lists already.
    pub async fn finish_setup(
        &self,
        code: String,
        chosen: Credentials,
        vaults: impl FnOnce() -> Vec<VaultId> + Send + 'static,
        caller: Caller,
    ) -> Result<NewSignIn, Refused> {
        self.with_a_password_turn(move |people| {
            let answer = people.make_first_admin(&code, chosen, vaults, &caller);
            people.counting_dead_links(answer, &code, caller.address)
        })
        .await
    }

    fn make_first_admin(
        &self,
        code: &str,
        chosen: Credentials,
        vaults: impl FnOnce() -> Vec<VaultId>,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        self.setup_code_is_good(self.standing(), code)?;
        let sign_in_name = accept_name(&chosen.sign_in_name)?;
        let chosen = Credentials {
            sign_in_name,
            ..chosen
        };
        let way_in = self.first_way_in(&chosen, true)?;
        self.add_first_admin(code, &chosen.sign_in_name, way_in, vaults, caller)
    }

    /// Make the first admin under this name, with `way_in`, and sign them in.
    fn add_first_admin(
        &self,
        code: &str,
        sign_in_name: &str,
        way_in: FirstWayIn,
        vaults: impl FnOnce() -> Vec<VaultId>,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let mut person = Person {
            admin: true,
            ..Person::new(new_id()?, sign_in_name.to_string(), self.inner.clock.now())
        };
        let (keep, through) = (way_in.keep, way_in.through.clone());
        let was_public = self.untold_public_times();
        let signed_in =
            self.sign_in_person(&person.clone(), keep, through, caller, |records, act| {
                // Asked again now that nobody else can change the answer: two
                // people can have finished the same link's page at once.
                self.setup_code_is_good(records.standing(), code)?;
                way_in.check(records)?;
                let along = way_in.entry(act, Action::SetupFinished);
                way_in.give_to(&mut person);
                // Read here, so that a Vault an agent connects meanwhile is either
                // in this list or finds the first admin on file.
                records.give_every_vault_to(&vaults(), &person.id);
                records.people.push(person);
                records.old_web_token = None;
                records.tell_of_the_token_of_2x(act.now)?;
                records.tell_admins_it_was_public(&was_public, act.now)?;
                Ok(along)
            })?;
        self.told_it_was_public();
        if let Some(state_dir) = &self.inner.state_dir {
            setup_link::end_all(state_dir);
        }
        Ok(signed_in)
    }

    /// What someone who joins signs in with from now on: the password they
    /// chose and, `with_a_code`, the app a code proves they hold. Without one
    /// the password stands alone, so it has to be longer.
    fn first_way_in(&self, chosen: &Credentials, with_a_code: bool) -> Result<FirstWayIn, Refused> {
        accept_password(&chosen.password, with_a_code)?;
        let authenticator = with_a_code
            .then(|| {
                self.new_authenticator(
                    chosen.authenticator_key.as_deref(),
                    chosen.authenticator_code.as_deref(),
                    &chosen.sign_in_name,
                )
            })
            .transpose()?;
        let fingerprint = fingerprint::of_password(&chosen.password).map_err(Refused::Failed)?;
        Ok(FirstWayIn {
            way_in: WayIn::Password {
                fingerprint,
                changed_at: None,
            },
            authenticator,
            through: None,
            keep: chosen.keep,
        })
    }

    /// The app of someone who has none on file, once a code proves that it
    /// holds the key they sent. Without the two, a fresh key for them to add.
    fn new_authenticator(
        &self,
        key: Option<&str>,
        code: Option<&str>,
        sign_in_name: &str,
    ) -> Result<Authenticator, Refused> {
        let (Some(key), Some(code)) = (key, code) else {
            let offered = NewAuthenticator::for_person(sign_in_name)?;
            return Err(Refused::AuthenticatorNeeded(Box::new(offered)));
        };
        let key = read_key(key)?;
        Authenticator::proved(key, code, self.inner.clock.now()).map_err(Refused::WrongCode)
    }

    /// Sign someone in with their name, their password and a code. Someone
    /// with no authenticator app on file adds one with it.
    pub async fn sign_in(&self, given: Credentials, caller: Caller) -> Result<NewSignIn, Refused> {
        let attempt = self.try_to_sign_in(&given.sign_in_name, &caller)?;
        self.with_a_password_turn(move |people| people.check_and_sign_in(&given, &caller, &attempt))
            .await
    }

    /// Asked before the password is looked at, so a try that waits costs no
    /// turn and its answer says nothing about the name.
    fn try_to_sign_in(&self, sign_in_name: &str, caller: &Caller) -> Result<Try, Refused> {
        let guesses = &self.inner.wrong_guesses;
        let name = sign_in_name::key(sign_in_name);
        let own = {
            let on_file = self.on_file();
            let person = on_file
                .records
                .as_ref()
                .and_then(|each| each.person_named(&name));
            person.and_then(|person| {
                let marks = caller.device_marks.iter();
                marks.map(|mark| fingerprint::of_code(mark)).find(|mark| {
                    let mut devices = person.devices.iter();
                    devices.any(|device| device.fingerprint == *mark)
                })
            })
        };
        guesses.begin(
            caller.address,
            own.map(CountedUnder::Device),
            Some(guesses.name(&name)),
        )
    }

    fn check_and_sign_in(
        &self,
        given: &Credentials,
        caller: &Caller,
        attempt: &Try,
    ) -> Result<NewSignIn, Refused> {
        match self.standing() {
            Standing::Damaged => return Err(Refused::Damaged),
            Standing::NotSetUp => return Err(Refused::NotSetUp),
            Standing::SetUp => {}
        }
        let key = sign_in_name::key(&given.sign_in_name);
        let find = |records: &Records| records.person_named(&key).cloned();
        let person = self.on_file().records.as_ref().and_then(find);
        let fingerprint = person.as_ref().and_then(Person::password_fingerprint);
        let is_right = fingerprint::password_matches(&given.password, fingerprint);
        let Some(person) = person.as_ref().filter(|_| is_right) else {
            attempt.was(Wrong::Password, person.as_ref().map(|each| &*each.id));
            return Err(Refused::WrongNameOrPassword);
        };
        let made = self.sign_in_person(person, given.keep, None, caller, |records, act| {
            // How long a password is, is not on file. This one was just
            // typed, so here it can count as one that stands alone.
            let stands_alone = password_rules::check(&given.password, false).is_ok()
                && given.authenticator_key.is_none();
            let rules = records.rules;
            // The person can have changed while the password was checked.
            let here = records
                .people
                .iter_mut()
                .find(|here| here.id == person.id && here.is_here())
                .filter(|here| {
                    here.sign_in_name == person.sign_in_name
                        && here.admin == person.admin
                        && here.password_fingerprint() == person.password_fingerprint()
                })
                .ok_or(Refused::WrongNameOrPassword)?;
            // Asked here, where codes come one after the other, so that two
            // requests cannot use the same one.
            if let Some(app) = &mut here.authenticator {
                let code = given.authenticator_code.as_deref();
                app.take(code.ok_or(Refused::CodeNeeded)?, self.inner.clock.now())
                    .map_err(Refused::WrongCode)?;
                Ok(act.only(Action::SignedIn))
            } else if stands_alone && !rules.needs_code(here) {
                Ok(act.only(Action::SignedIn))
            } else {
                let key = given.authenticator_key.as_deref();
                let code = given.authenticator_code.as_deref();
                self.add_authenticator_at_sign_in(here, key, code, act)
            }
        });
        // Not the code of an app they are adding: its key came with it.
        if matches!(made, Err(Refused::WrongCode(WrongCode::Wrong)))
            && person.authenticator.is_some()
        {
            attempt.was(Wrong::Code, Some(&person.id));
        }
        made
    }

    /// Give someone with no authenticator app on file the one they add as they
    /// sign in.
    fn add_authenticator_at_sign_in(
        &self,
        person: &mut Person,
        key: Option<&str>,
        code: Option<&str>,
        act: &Act<'_>,
    ) -> Result<Along, Refused> {
        let app = self.new_authenticator(key, code, &person.sign_in_name)?;
        person.use_authenticator(Some(app));
        Ok(Along {
            entries: vec![
                act.own_entry(Action::AuthenticatorAdded),
                act.own_entry(Action::SignedIn),
            ],
            news: vec![(NoticeOf::AuthenticatorAdded, None)],
        })
    }

    /// Give `person` a sign-in, together with `also`, in one change. `also`
    /// says what goes in the activity record and what the person hears of.
    /// Nothing happens when it refuses. `through` is the outside service they
    /// came through, or `None` after a password.
    fn sign_in_person(
        &self,
        person: &Person,
        keep: bool,
        through: Option<Through>,
        caller: &Caller,
        also: impl FnOnce(&mut Records, &Act<'_>) -> Result<Along, Refused>,
    ) -> Result<NewSignIn, Refused> {
        let code = fingerprint::new_code().map_err(Refused::Failed)?;
        let sign_in = fingerprint::of_code(&code);
        let fresh_mark = fingerprint::new_code().map_err(Refused::Failed)?;
        let now = self.inner.clock.now();
        let from = caller.came_from();
        let way_in = way_in_through(through.as_ref());
        let actor = Actor::person_signed_in(person_ref(person), sign_in.clone(), way_in);
        let by = Doer::from(&actor);
        let mut device_mark = String::new();
        self.change(Unsaved::Undone, |records| {
            // Before `also`, which can end all of them.
            let was_in = records
                .sign_ins
                .iter()
                .any(|each| each.person_id == person.id && each.second_step);
            let act = Act {
                by: &by,
                from: &from,
                now,
            };
            let Along { entries, news } = also(records, &act)?;
            // Only a mark given out here is kept, so that nobody can choose
            // the one a browser will be known by.
            device_mark = caller
                .device_marks
                .iter()
                .find(|mark| records.knows_device(&fingerprint::of_code(mark)))
                .cloned()
                .unwrap_or(fresh_mark);
            let device = fingerprint::of_code(&device_mark);
            let here = records.person_mut(&person.id).ok_or(Refused::SignInEnded)?;
            // Nobody is told of the device they began on. Someone from before
            // devices were told apart has signed in without one on file.
            let first_ever = here.devices.is_empty() && !was_in;
            if here.signed_in_from(&device, first_ever, now) && !first_ever {
                here.tell(NoticeOf::NewDevice, None, &device, &from, now)?;
            }
            for (what, by) in news {
                here.tell(what, by, &device, &from, now)?;
            }
            // `also` took a code of theirs, or refused. A strong sign-in at the
            // service is the second step too.
            let vouched_for = through.as_ref().is_some_and(|through| through.strong);
            let second_step = vouched_for || here.authenticator.is_some();
            records.sign_ins.push(SignIn {
                fingerprint: sign_in,
                person_id: person.id.clone(),
                keep,
                made_at: written_time(now),
                last_used_at: written_time(now),
                way_in: way_in.to_string(),
                through,
                second_step,
                device_fingerprint: Some(device),
                proved_at: None,
                from: from.clone(),
            });
            Ok(entries)
        })?;
        Ok(NewSignIn {
            code,
            keep,
            actor,
            device_mark,
        })
    }

    /// What tells this instance's cookie from that of another Hatchdoor at
    /// the same host name: cookies do not look at the port. `None` while
    /// nobody is on file, when no sign-in exists either.
    pub fn cookie_mark(&self) -> Option<String> {
        let on_file = self.on_file();
        // The first person stays on file for good, also once removed.
        let first = on_file.records.as_ref()?.people.first()?;
        Some(first.id.chars().take(8).collect())
    }

    /// Who the first of these codes that still is a sign-in belongs to.
    /// `in_use` says that the person is there, which keeps it going.
    pub fn actor(&self, codes: &[&str], in_use: bool) -> Option<Actor> {
        // Nobody is signed in to a demo, also with a sign-in that is on file.
        if self.is_a_demo() {
            return None;
        }
        let now = self.inner.clock.now();
        let mut on_file = self.on_file();
        let (sign_in, person) = codes
            .iter()
            .find_map(|code| on_file.records.as_ref()?.standing_sign_in(code, now))?;
        let records = on_file.records.as_ref()?;
        let found = &records.sign_ins[sign_in];
        let way_in = way_in_through(found.through.as_ref());
        let actor = Actor::person_signed_in(person_ref(person), found.fingerprint.clone(), way_in);
        if !in_use {
            return Some(actor);
        }
        let records = on_file.records.as_mut()?;
        records.sign_ins[sign_in].last_used_at = written_time(now);
        let due = now
            .duration_since(on_file.uses_saved_at)
            .is_ok_and(|since| since >= SAVE_USES_EVERY);
        if due {
            on_file.uses_saved_at = now;
            drop(on_file);
            let people = self.clone();
            // Nobody waits for it, and a failure is in the log.
            tokio::task::spawn_blocking(move || people.save_uses());
        }
        Some(actor)
    }

    /// Whether one of these codes still is a sign-in, without that counting as
    /// a use.
    pub fn stands(&self, codes: &[String]) -> bool {
        if self.is_a_demo() {
            return false;
        }
        let now = self.inner.clock.now();
        let on_file = self.on_file();
        on_file.records.as_ref().is_some_and(|records| {
            codes
                .iter()
                .any(|code| records.standing_sign_in(code, now).is_some())
        })
    }

    fn save_uses(&self) {
        let Some(state_dir) = &self.inner.state_dir else {
            return;
        };
        let _changing = self.changing();
        let sign_ins = self
            .on_file()
            .records
            .as_ref()
            .map(|records| records.sign_ins.clone());
        if let Some(sign_ins) = sign_ins
            && let Err(error) = files::write_sign_ins(state_dir, &sign_ins)
        {
            tracing::warn!("Could not save when sign-ins were last used: {error}");
        }
    }

    /// End the sign-ins behind `codes`. They end even when the disk does not
    /// take it: someone leaving a shared computer has to be able to.
    pub async fn sign_out(&self, codes: Vec<String>) {
        let ended = self
            .off_the_async_threads(move |people| people.end_sign_ins(&codes))
            .await;
        if let Err(Refused::Failed(error)) = ended {
            tracing::error!("A sign-out stopped: {error}");
        }
    }

    fn end_sign_ins(&self, codes: &[String]) {
        let fingerprints: Vec<String> = codes
            .iter()
            .map(|code| fingerprint::of_code(code))
            .collect();
        let stays = |sign_in: &SignIn| !fingerprints.contains(&sign_in.fingerprint);
        let known = self
            .on_file()
            .records
            .as_ref()
            .is_some_and(|records| !records.sign_ins.iter().all(stays));
        if !known {
            return;
        }
        // A person ending their own sign-in is not on ADR-62's list, so it
        // has no entry.
        let saved = self.change(Unsaved::Kept, |records| {
            records.sign_ins.retain(stays);
            Ok(Vec::new())
        });
        if let Err(Refused::Failed(error)) = saved {
            tracing::error!(
                "A sign-out ended the sign-in, but it could not be saved, so a restart before \
                 the next saved change brings it back: {error}"
            );
        }
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.inner
            .changing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Make `change`, on disk first, with the activity record entries it
    /// gives. When it refuses, none of it happened. When any part of it cannot
    /// be written, that is the answer, and `unsaved` says what becomes of it.
    /// Waits for the disk, so it runs off the async threads.
    fn change(
        &self,
        unsaved: Unsaved,
        change: impl FnOnce(&mut Records) -> Result<Vec<Entry>, Refused>,
    ) -> Result<(), Refused> {
        if self.is_a_demo() {
            return Err(Refused::Demo);
        }
        let _changing = self.changing();
        let before = self.on_file().records.clone().ok_or(Refused::Damaged)?;
        let now = self.inner.clock.now();
        let mut after = before.clone();
        let longest = after.rules.longest_sign_in();
        (after.sign_ins).retain(|sign_in| !has_ended(sign_in, now, longest));
        let entries = change(&mut after)?;
        self.make_homes_of_the_new(&before, &mut after);
        if after.took_the_last_way_in_since(&before, &entries) {
            return Err(Refused::LastWayIn);
        }
        if after.lost_the_last_admin_since(&before) {
            return Err(Refused::LastAdmin);
        }
        self.no_sign_in_that_ended_there(&before, &after)?;
        let mut answer = Ok(());
        if let Some(state_dir) = &self.inner.state_dir {
            let written = save_change(state_dir, &before, &after)
                .and_then(|()| activity::append(state_dir, &entries));
            if let Err(error) = written {
                for put_back in [
                    files::write_keys(state_dir, &before.keys),
                    files::write_vaults(state_dir, &before.vaults),
                    files::write_people(state_dir, &before),
                    files::write_sign_ins(state_dir, &before.sign_ins),
                    save_service(state_dir, &after, &before),
                ] {
                    if let Err(second) = put_back {
                        tracing::error!("Could not put the people files back: {second}");
                    }
                }
                answer = Err(Refused::Failed(error));
                if unsaved == Unsaved::Undone {
                    return answer;
                }
            }
        }
        entries.iter().for_each(activity::log);
        self.keep_security_events(&entries);
        let mut on_file = self.on_file();
        // Requests went on meanwhile, and each was a use of its sign-in.
        for sign_in in on_file.records.iter().flat_map(|records| &records.sign_ins) {
            if let Some(kept) = after
                .sign_ins
                .iter_mut()
                .find(|kept| kept.fingerprint == sign_in.fingerprint)
            {
                kept.last_used_at.clone_from(&sign_in.last_used_at);
            }
        }
        // And so did agents.
        for key in on_file.records.iter().flat_map(|records| &records.keys) {
            if let Some(kept) = after.keys.iter_mut().find(|kept| kept.id == key.id) {
                kept.last_used_at.clone_from(&key.last_used_at);
            }
        }
        on_file.records = Some(after);
        on_file.uses_saved_at = now;
        answer
    }
}

/// Write what a change made of `before`. A crash can come between two writes, so
/// sign-ins that end go before the change to the person that ends them, and new
/// ones come after it. The other way round a lost phone would stay signed in,
/// with nothing left on the person that says so.
///
/// Who has which Vault goes before the people. A setup cut short then leaves
/// Vaults of somebody who is not on file, and the next one makes them its own.
/// The other way round it would leave an admin who owns nothing.
///
/// Agent keys go first, so that a change that ends one never stops short of it.
/// A key that is new or can do more goes last: its person is told of it by then.
/// So does the token of 2.x when it gets its person, who is on file by then.
fn save_change(state_dir: &Path, before: &Records, after: &Records) -> Result<(), String> {
    let some_do_more = after.keys.iter().any(|key| {
        let mut was = before.keys.iter();
        was.find(|was| was.id == key.id)
            .is_none_or(|was| key.gives_more_than(was) || key.person_id != was.person_id)
    });
    if after.keys != before.keys && !some_do_more {
        files::write_keys(state_dir, &after.keys)?;
    }
    if after.vaults != before.vaults {
        files::write_vaults(state_dir, &after.vaults)?;
    }
    if after.people != before.people
        || after.groups != before.groups
        || after.old_web_token != before.old_web_token
        || after.demo_person != before.demo_person
    {
        let mut staying = before.sign_ins.clone();
        staying.retain(|sign_in| {
            let mut kept = after.sign_ins.iter();
            kept.any(|kept| kept.fingerprint == sign_in.fingerprint)
        });
        if staying.len() < before.sign_ins.len() {
            files::write_sign_ins(state_dir, &staying)?;
        }
        files::write_people(state_dir, after)?;
    }
    files::write_sign_ins(state_dir, &after.sign_ins)?;
    save_service(state_dir, before, after)?;
    if some_do_more {
        files::write_keys(state_dir, &after.keys)?;
    }
    Ok(())
}

/// The service that an admin connected. One that the environment names is
/// written nowhere, and the one on file waits until it names none.
fn save_service(state_dir: &Path, before: &Records, after: &Records) -> Result<(), String> {
    let (before, after) = (before.service.as_ref(), after.service.as_ref());
    let is_on_the_server =
        |service: Option<&SignInService>| service.is_some_and(|service| service.set_on_server);
    if before == after || is_on_the_server(before) || is_on_the_server(after) {
        return Ok(());
    }
    files::write_service(state_dir, after)
}

impl OnFile {
    fn standing(&self) -> Standing {
        self.records
            .as_ref()
            .map_or(Standing::Damaged, Records::standing)
    }
}

impl Records {
    /// Someone removed still counts: only an instance that never had a person
    /// is open to whoever holds a setup link.
    fn standing(&self) -> Standing {
        if self.people.is_empty() {
            Standing::NotSetUp
        } else {
            Standing::SetUp
        }
    }

    /// Who is here under a sign-in name, given as names are compared.
    fn person_named(&self, name: &str) -> Option<&Person> {
        self.people
            .iter()
            .find(|person| person.is_here() && sign_in_name::key(&person.sign_in_name) == name)
    }

    fn person_mut(&mut self, id: &str) -> Option<&mut Person> {
        self.people
            .iter_mut()
            .find(|person| person.id == id && person.is_here())
    }

    /// Whether anybody here ever signed in from it.
    fn knows_device(&self, fingerprint: &str) -> bool {
        self.people
            .iter()
            .flat_map(|person| &person.devices)
            .any(|device| device.fingerprint == fingerprint)
    }

    /// No change to a person may lock them out who could get in before it. Both
    /// are asked with the service of today: another service locks people out
    /// without any change to them. An admin who takes somebody else's tie away
    /// may, as `entries` says: a reset link gives them another way in.
    fn took_the_last_way_in_since(&self, before: &Self, entries: &[Entry]) -> bool {
        let lost_a_tie = |id: &str| {
            entries.iter().any(|entry| {
                matches!(entry.action, Action::TieRemoved)
                    && (entry.person.as_ref()).is_some_and(|person| person.person_id == id)
            })
        };
        self.people.iter().any(|person| {
            person.is_here()
                && !self.gets_in(person)
                && !lost_a_tie(&person.id)
                && before
                    .people
                    .iter()
                    .any(|earlier| earlier.id == person.id && self.gets_in(earlier))
        })
    }

    /// Whether no admin is left, or none who can sign in, where there was one.
    /// An admin whose only way in another one took away does not count (#1049).
    fn lost_the_last_admin_since(&self, before: &Self) -> bool {
        let is_one = |person: &&Person| person.is_here() && person.admin;
        let gets_in = |person: &Person| self.gets_in(person);
        let had = || before.people.iter().filter(is_one);
        let has = || self.people.iter().filter(is_one);
        (had().next().is_some() && has().next().is_none())
            || (had().any(gets_in) && !has().any(gets_in))
    }

    /// The person with this `id`, while they are here.
    fn person(&self, id: &str) -> Option<&Person> {
        self.people
            .iter()
            .find(|person| person.id == id && person.is_here())
    }

    /// The sign-in behind `code`, by its place in the list, and whose it is.
    fn standing_sign_in(&self, code: &str, now: SystemTime) -> Option<(usize, &Person)> {
        let fingerprint = fingerprint::of_code(code);
        let place = self.sign_ins.iter().position(|sign_in| {
            sign_in.fingerprint == fingerprint && !self.has_ended(sign_in, now)
        })?;
        let sign_in = &self.sign_ins[place];
        let person = self.person(&sign_in.person_id)?;
        // Nothing opens for an admin without the second step. Anyone else who
        // got in without one was excused from it that day, and stays signed in
        // when the rule comes back.
        (sign_in.second_step || !person.admin).then_some((place, person))
    }
}

impl Person {
    /// Remember the device they signed in from, `vouched_for` when it is the
    /// first they ever had. Whether it is a new one.
    fn signed_in_from(&mut self, fingerprint: &str, vouched_for: bool, now: SystemTime) -> bool {
        let known = self
            .devices
            .iter()
            .position(|device| device.fingerprint == fingerprint);
        let mut device = match known {
            Some(place) => self.devices.remove(place),
            None => KnownDevice {
                fingerprint: fingerprint.to_string(),
                vouched_for,
                last_signed_in_at: String::new(),
            },
        };
        device.last_signed_in_at = written_time(now);
        self.devices.push(device);
        if self.devices.len() > DEVICES_REMEMBERED {
            // Many sign-ins from new devices cannot push out all of theirs, and
            // the one that just signed in, the last, always stays.
            let strangers = |device: &&KnownDevice| !device.vouched_for;
            let full = self.devices.iter().filter(strangers).count() > STRANGERS_REMEMBERED;
            let oldest = self
                .devices
                .iter()
                .position(|device| device.vouched_for != full);
            self.devices.remove(oldest.unwrap_or(0));
        }
        known.is_none()
    }

    /// Tell them at their next visit from another device than `on`. `by` is
    /// the admin behind it.
    fn tell(
        &mut self,
        what: NoticeOf,
        by: Option<String>,
        on: &str,
        from: &CameFrom,
        now: SystemTime,
    ) -> Result<(), Refused> {
        let notice = Notice {
            id: new_id()?,
            what,
            at: written_time(now),
            by,
            by_agent: None,
            on: on.to_string(),
            answered_on: Vec::new(),
            key: None,
            service: None,
            public_demo: None,
            from: from.clone(),
        };
        let kind = notice.counts_as();
        self.notices.push(notice);
        let most = match kind {
            NoticeKind::PublicDemo => was_public::TIMES_KEPT,
            NoticeKind::SignIn => NOTICES_KEPT,
            // `Records::tell_of_key` knows which of those can go.
            NoticeKind::KeysByOthers => return Ok(()),
        };
        let is_alike = |notice: &Notice| notice.counts_as() == kind;
        if self
            .notices
            .iter()
            .filter(|notice| is_alike(notice))
            .count()
            > most
        {
            let oldest = self.notices.iter().position(is_alike);
            self.notices.remove(oldest.unwrap_or(0));
        }
        Ok(())
    }
}

/// What the activity record calls the way in of a sign-in: the outside service
/// it came through, or else a password.
fn way_in_through(through: Option<&Through>) -> &'static str {
    through.map_or(PASSWORD, |_| SERVICE)
}

fn keep_newest<T>(list: &mut Vec<T>, most: usize) {
    list.drain(..list.len().saturating_sub(most));
}

impl Entry {
    fn new(
        action: Action,
        actor: EntryActor,
        way_in: &'static str,
        from: &CameFrom,
        now: SystemTime,
    ) -> Self {
        Self {
            at: written_time(now),
            action,
            actor,
            way_in: way_in.into(),
            person: None,
            vault: None,
            group: None,
            key: None,
            service: None,
            level: None,
            earlier_level: None,
            new_name: None,
            settings: Vec::new(),
            address: from.address.clone(),
            device: from.device.clone(),
            signed_out: Vec::new(),
        }
    }
}

fn person_ref(person: &Person) -> PersonRef {
    PersonRef {
        id: person.id.clone(),
        sign_in_name: person.sign_in_name.clone(),
        admin: person.admin,
    }
}

fn accept_name(raw: &str) -> Result<String, Refused> {
    sign_in_name::accept(raw).map_err(|error| Refused::Unusable {
        field: "sign_in_name",
        message: error.message(),
    })
}

fn read_key(key: &str) -> Result<Key, Refused> {
    Key::read(key).ok_or(Refused::Unusable {
        field: "authenticator_key",
        message: "An authenticator key is 26 or more letters and digits, as Hatchdoor gives it.",
    })
}

fn accept_password(password: &str, with_a_code: bool) -> Result<(), Refused> {
    password_rules::check(password, with_a_code).map_err(|message| Refused::Unusable {
        field: "password",
        message,
    })
}

/// A sign-in whose dates cannot be read has ended. `longest` is how long one
/// lasts at most ([`Records::rules`]).
fn has_ended(sign_in: &SignIn, now: SystemTime, longest: Duration) -> bool {
    let older_than = |moment: &str, limit: Duration| {
        read_time(moment).is_none_or(|moment| {
            now.duration_since(moment)
                .is_ok_and(|passed| passed >= limit)
        })
    };
    older_than(&sign_in.made_at, longest)
        || (!sign_in.keep && older_than(&sign_in.last_used_at, LONGEST_PAUSE))
}

fn new_id() -> Result<String, Refused> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| Refused::Failed(format!("could not make an ID: {error}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The people files as a command beside the server finds them. Like the server,
/// it takes files that were there once and are gone for damaged ones.
fn load_for_a_command(state_dir: &Path) -> Loaded {
    let instance_state = InstanceStateStore::in_folder(state_dir);
    match files::load(state_dir) {
        Loaded::Missing if were_written(&instance_state) => {
            Loaded::Damaged(files::missing(&state_dir.join(files::PEOPLE_FILE)))
        }
        Loaded::Usable(records) => match later_file_gone(state_dir, &instance_state) {
            Some(gone) => Loaded::Damaged(files::missing(&gone)),
            None => Loaded::Usable(records),
        },
        loaded => loaded,
    }
}

/// Whether a start of this instance wrote the people files before.
fn were_written(instance_state: &InstanceStateStore) -> bool {
    instance_state
        .section::<serde_json::Value>(WRITTEN_SECTION)
        .is_some()
}

/// The first of [`LATER_FILES`] that was written here once and is not there.
fn later_file_gone(state_dir: &Path, instance_state: &InstanceStateStore) -> Option<PathBuf> {
    LATER_FILES
        .iter()
        .filter(|(mark, _)| was_written(instance_state, mark))
        .map(|(_, file)| state_dir.join(file))
        .find(|file| !file.exists())
}

fn was_written(instance_state: &InstanceStateStore, mark: &str) -> bool {
    instance_state
        .section::<serde_json::Value>(WRITTEN_SECTION)
        .is_some_and(|written| written[mark] == true)
}

/// The command on the server that prints a fresh setup link, which ends the
/// one before it. It writes a file of its own and none the server writes
/// (ADR-58 decision 16), and refuses once anyone is on file.
pub fn print_fresh_setup_link(state_dir: &Path, address: &str) -> Result<String, String> {
    match load_for_a_command(state_dir) {
        Loaded::Usable(records) if records.people.is_empty() => setup_link::write(
            state_dir,
            setup_link::FRESH_FILE,
            address,
            Clock::default().now(),
        ),
        Loaded::Usable(_) => Err(
            "This Hatchdoor is already set up, so there is no setup link. Sign in, or ask an \
             admin of it to add you."
                .to_string(),
        ),
        Loaded::Missing => Err(format!(
            "There are no people files in '{}'. Start Hatchdoor first: its first start writes \
             them, and a setup link with them.",
            state_dir.display()
        )),
        Loaded::Damaged(damage) => Err(format!(
            "No setup link was made: {damage}. {}",
            saved_copies::what_to_put_back(state_dir)
        )),
    }
}

#[cfg(test)]
mod for_tests {
    use super::*;

    /// The cookie of the admin every bare test state is signed in as.
    pub(crate) const TEST_COOKIE: &str = "hatchdoor_sign_in_test-adm=test-sign-in";

    impl VaultAccess {
        /// Of a caller who reads, changes and manages every Vault.
        pub(crate) fn to_everything() -> Self {
            Self::to_everything_on(&PeopleAccess::for_tests())
        }

        /// The same on an instance the test holds.
        pub(crate) fn to_everything_on(people: &PeopleAccess) -> Self {
            people.asked_by(vault_access::Who::Everything, CameFrom::default())
        }
    }

    impl PeopleAccess {
        /// Make the admin of [`Self::for_tests`] the owner of exactly these.
        pub(crate) fn test_admin_owns(&self, vaults: &[VaultId]) {
            self.change(Unsaved::Undone, |records| {
                records.give_every_vault_to(vaults, "test-admin");
                Ok(Vec::new())
            })
            .expect("own the Vaults");
        }

        /// What the admin of [`Self::for_tests`] reaches, who proved just now
        /// that it is them.
        pub(crate) fn test_admin_proves(&self) -> VaultAccess {
            let now = written_time(self.inner.clock.now());
            self.change(Unsaved::Undone, |records| {
                records.sign_ins[0].proved_at = Some(now);
                Ok(Vec::new())
            })
            .expect("prove");
            let actor = self.actor(&["test-sign-in"], false).expect("signed in");
            self.asked_by(
                vault_access::Who::Known(Doer::Person(actor)),
                CameFrom::default(),
            )
        }

        /// Give the admin of [`Self::for_tests`] an agent key that `secret`
        /// opens, for every Vault they read.
        pub(crate) fn test_agent_key(&self, secret: &str, level: impl Into<KeyLevel>) {
            let level = level.into();
            self.change(Unsaved::Undone, |records| {
                records.keys.push(agent_keys::KeyOnFile {
                    id: format!("key-{secret}"),
                    person_id: Some("test-admin".to_string()),
                    name: secret.to_string(),
                    opened_by: agent_keys::OpenedBy::Secret {
                        fingerprint: fingerprint::of_code(secret),
                    },
                    level,
                    vaults: KeyVaults::Every,
                    made_at: "2027-01-15T08:00:00Z".to_string(),
                    made_by: None,
                    ends_at: None,
                    last_used_at: None,
                });
                Ok(Vec::new())
            })
            .expect("make the key");
        }

        /// End every key [`Self::test_agent_key`] made.
        pub(crate) fn test_no_agent_keys(&self) {
            self.change(Unsaved::Undone, |records| {
                records.keys.clear();
                Ok(Vec::new())
            })
            .expect("end the keys");
        }

        /// One admin, already signed in with [`TEST_COOKIE`], in memory.
        pub(crate) fn for_tests() -> Self {
            let now = "2027-01-15T08:00:00Z".to_string();
            let person = Person {
                admin: true,
                ..Person::new(
                    "test-admin".to_string(),
                    "tester".to_string(),
                    read_time(&now).expect("time"),
                )
            };
            let sign_in = SignIn {
                fingerprint: fingerprint::of_code("test-sign-in"),
                person_id: person.id.clone(),
                keep: true,
                // Later than any test runs, so it never ends.
                made_at: "2999-01-01T00:00:00Z".to_string(),
                last_used_at: now,
                way_in: PASSWORD.to_string(),
                through: None,
                second_step: true,
                device_fingerprint: None,
                proved_at: None,
                from: CameFrom::default(),
            };
            Self::holding(
                None,
                None,
                None,
                Clock::default(),
                Some(Records {
                    people: vec![person],
                    groups: Vec::new(),
                    sign_ins: vec![sign_in],
                    vaults: Vec::new(),
                    keys: Vec::new(),
                    rules: SignInRules::default(),
                    service: None,
                    old_web_token: None,
                    demo_person: None,
                    demo_person_on_server: None,
                }),
            )
        }
    }
}
#[cfg(test)]
pub(crate) use authenticator::code_shown;
#[cfg(test)]
pub(crate) use for_tests::TEST_COOKIE;

#[cfg(test)]
mod tests;
