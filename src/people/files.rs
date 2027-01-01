//! The people files: `people.json`, `sign-ins.json`, `vault-access.json` and
//! `agent-keys.json` in the state folder (ADR-61). Each is replaced whole in one
//! step. Damage is never repaired here: a file that cannot be read lets nobody
//! in and stays as it is.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::agent_keys::{KeyOnFile, NoticedKey};
use super::authenticator::Authenticator;
use super::getting_back_in::AdminLink;
use super::groups::GroupOnFile;
use super::invite::Invite;
use super::rules::SignInRules;
use super::sign_in_service::SignInService;
use super::tie::{Through, Tie};
use super::vault_access::VaultOnFile;
use super::was_public::PublicTime;

pub const PEOPLE_FILE: &str = "people.json";
pub const SIGN_INS_FILE: &str = "sign-ins.json";
/// Who owns each Vault and whom it is shared with. Not in the Vault list, which
/// 2.x has to go on reading.
pub const VAULT_ACCESS_FILE: &str = "vault-access.json";
/// Apart from the people, because the moment of a key's last use is saved in it
/// up to once a minute.
pub const AGENT_KEYS_FILE: &str = "agent-keys.json";

/// The outside sign-in service an admin connected, with its secret (ADR-61
/// decision 3). There is none while nobody connected one here.
pub const SERVICE_FILE: &str = "sign-in-service.json";

/// The on-disk shape this build writes and understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Everyone who ever joined, or still can. A removed person stays, because
/// their name is never given to someone else (ADR-60 decision 4). Only one
/// removed before they ever signed in is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub sign_in_name: String,
    /// What they were called before they were renamed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_names: Vec<String>,
    /// What their home folder is called: the name they were added under, for
    /// good. It is spelled as on disk once the folder is there. Someone from
    /// before home folders gets it at the next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_folder: Option<String>,
    pub admin: bool,
    pub added_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<String>,
    /// The link they can join with. It stays, run out or not, until they do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<Invite>,
    /// The unused link with which an admin helps them back in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_link: Option<AdminLink>,
    /// The fingerprint of the last link the command on the server made for
    /// them that was used, replaced or cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent_server_link: Option<String>,
    /// None at all for a person who was added and never signed in.
    pub ways_in: Vec<WayIn>,
    /// The second step. It opens nothing without a way in, and it holds the
    /// one secret here that is no fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authenticator: Option<Authenticator>,
    /// The browsers and scripts this person signed in from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<KnownDevice>,
    /// What they still have to be told, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<Notice>,
    /// When this admin last opened the Security page. What happened after it is
    /// new to them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saw_security_at: Option<String>,
    /// The last time this instance was a public demo, until this admin opened
    /// the page about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demo_to_look_at: Option<PublicTime>,
}

/// A browser or script by the mark it keeps after a sign-in ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownDevice {
    /// Of the mark in its cookie.
    pub fingerprint: String,
    /// The person's first, or one they said was theirs on another of these. It
    /// answers a notice for all their devices, any other for itself alone.
    pub vouched_for: bool,
    pub last_signed_in_at: String,
}

/// Something that happened to how a person or their agents get in, for "Since you were last
/// here".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub id: String,
    pub what: NoticeOf,
    pub at: String,
    /// The admin behind it, by the name of that day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The key of the person's own agent that did it, by its name of then. `by`
    /// is then the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_agent: Option<String>,
    /// The device it happened on, as [`SignIn::known_as`] names it. Whoever
    /// sits there is not asked about it. Empty for what an admin or an agent
    /// did.
    pub on: String,
    /// Devices nobody vouched for that answered it, for themselves alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answered_on: Vec<String>,
    /// The agent key it is about, as it was then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<NoticedKey>,
    /// The outside sign-in service it is about, by its name of then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// When this instance was a public demo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_demo: Option<PublicTime>,
    #[serde(flatten)]
    pub from: CameFrom,
}

impl Notice {
    /// Notices of one kind push out no other: neither the times this was a
    /// public demo nor what somebody else, an agent above all, did to the keys
    /// takes the place of word about a sign-in.
    pub(super) fn counts_as(&self) -> NoticeKind {
        match self.what {
            NoticeOf::PublicDemo => NoticeKind::PublicDemo,
            NoticeOf::KeyMade | NoticeOf::KeyChanged | NoticeOf::KeyCancelled
                if self.by.is_some() =>
            {
                NoticeKind::KeysByOthers
            }
            _ => NoticeKind::SignIn,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoticeKind {
    PublicDemo,
    KeysByOthers,
    SignIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeOf {
    NewDevice,
    PasswordChanged,
    PasswordAdded,
    PasswordRemoved,
    /// Someone who had no authenticator app on file added one.
    AuthenticatorAdded,
    AuthenticatorReplaced,
    /// An admin took their authenticator app off file.
    AuthenticatorRemoved,
    /// They stopped using a code themselves, and chose a longer password.
    CodeGivenUp,
    /// They, or someone with their link, chose a new password with a reset
    /// link an admin made.
    PasswordReset,
    /// The same with a link the command on the server made.
    PasswordResetFromServer,
    KeyMade,
    KeyChanged,
    KeyCancelled,
    /// Their agents still have the one token of 2.x, which ends.
    #[serde(rename = "key_from_2x")]
    KeyFrom2x,
    /// An account at the outside sign-in service lets them in from then on.
    TieMade,
    TieRemoved,
    /// Anyone could look around in this instance. For its admins.
    PublicDemo,
}

/// Where a request came from and how it described itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// It came with a header only a proxy adds, so the address is the
    /// proxy's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_proxy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

impl Person {
    /// Someone with nothing but a name yet.
    pub fn new(id: String, sign_in_name: String, now: SystemTime) -> Self {
        Self {
            id,
            home_folder: Some(sign_in_name.clone()),
            sign_in_name,
            earlier_names: Vec::new(),
            admin: false,
            added_at: super::written_time(now),
            removed_at: None,
            invite: None,
            reset_link: None,
            spent_server_link: None,
            ways_in: Vec::new(),
            authenticator: None,
            devices: Vec::new(),
            notices: Vec::new(),
            saw_security_at: None,
            demo_to_look_at: None,
        }
    }

    pub fn is_here(&self) -> bool {
        self.removed_at.is_none()
    }

    /// Whether they ever signed in.
    pub fn has_joined(&self) -> bool {
        self.invite.is_none()
    }

    pub fn password_fingerprint(&self) -> Option<&str> {
        self.ways_in.iter().find_map(|way| match way {
            WayIn::Password { fingerprint, .. } => Some(fingerprint.as_str()),
            WayIn::Tie(_) => None,
        })
    }
}

/// One way a person proves who they are. More kinds can join, such as
/// passkeys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WayIn {
    Password {
        fingerprint: String,
        /// `None` for the one the person began with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        changed_at: Option<String>,
    },
    /// Their account at the outside sign-in service. One at most.
    Tie(Tie),
}

/// One signed-in browser or script.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// Of the code in the cookie.
    pub fingerprint: String,
    pub person_id: String,
    /// "Keep me signed in on this device".
    pub keep: bool,
    pub made_at: String,
    pub last_used_at: String,
    pub way_in: String,
    /// The outside sign-in service it was made through, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Through>,
    /// Whether the second step was given too. It was not by someone an admin
    /// excused from it. One from before there was one says nothing, which
    /// counts as no.
    #[serde(default)]
    pub second_step: bool,
    /// Which of the person's devices it is on. One from before devices were
    /// told apart says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_fingerprint: Option<String>,
    /// When the person last proved here that it is really them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proved_at: Option<String>,
    #[serde(flatten)]
    pub from: CameFrom,
}

impl SignIn {
    /// What tells its device from the person's others.
    pub fn known_as(&self) -> &str {
        self.device_fingerprint
            .as_deref()
            .unwrap_or(&self.fingerprint)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Records {
    pub people: Vec<Person>,
    pub groups: Vec<GroupOnFile>,
    pub sign_ins: Vec<SignIn>,
    pub(super) vaults: Vec<VaultOnFile>,
    pub keys: Vec<KeyOnFile>,
    /// Not in these files: the settings have them, and
    /// [`PeopleAccess::follow_settings`](super::PeopleAccess) puts them here.
    pub rules: SignInRules,
    /// The service that is connected. From its own file, or from the
    /// environment, which wins.
    pub service: Option<SignInService>,
    /// The fingerprint of the web token of 2.x, from the update until somebody
    /// finished the setup.
    pub old_web_token: Option<String>,
    /// The ID of the person an admin picked for a public demo.
    pub demo_person: Option<String>,
    /// The name the environment gives for the same, which wins. Written nowhere.
    pub demo_person_on_server: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PeopleFile {
    schema_version: u32,
    people: Vec<Person>,
    /// Beside the people, so that removing somebody and taking them out of
    /// their groups is one write.
    #[serde(default)]
    groups: Vec<GroupOnFile>,
    /// Here, so that the first person and its end are one write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old_web_token: Option<String>,
    /// Here, so that removing them and taking them off this is one write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    demo_person: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SignInsFile {
    schema_version: u32,
    sign_ins: Vec<SignIn>,
}

#[derive(Serialize, Deserialize)]
struct VaultAccessFile {
    schema_version: u32,
    vaults: Vec<VaultOnFile>,
}

#[derive(Serialize, Deserialize)]
struct AgentKeysFile {
    schema_version: u32,
    keys: Vec<KeyOnFile>,
}

#[derive(Serialize, Deserialize)]
struct ServiceFile {
    schema_version: u32,
    service: SignInService,
}

/// What the state folder holds about people.
#[derive(Debug, PartialEq, Eq)]
pub enum Loaded {
    /// Neither file exists.
    Missing,
    Usable(Box<Records>),
    /// The sentence names the file and what is wrong with it.
    Damaged(String),
}

pub fn load(state_dir: &Path) -> Loaded {
    let people = read::<PeopleFile>(&state_dir.join(PEOPLE_FILE));
    let sign_ins = read::<SignInsFile>(&state_dir.join(SIGN_INS_FILE));
    // Whether one that is missing should be there is [`PeopleAccess::open`]'s
    // to know. Without it nobody reaches a Vault, so nothing opens by it.
    let vaults = match read::<VaultAccessFile>(&state_dir.join(VAULT_ACCESS_FILE)) {
        Ok(file) => file.map(|file| file.vaults).unwrap_or_default(),
        Err(damage) => return Loaded::Damaged(damage),
    };
    let keys = match read::<AgentKeysFile>(&state_dir.join(AGENT_KEYS_FILE)) {
        Ok(file) => file.map(|file| file.keys).unwrap_or_default(),
        Err(damage) => return Loaded::Damaged(damage),
    };
    let service = match read::<ServiceFile>(&state_dir.join(SERVICE_FILE)) {
        Ok(file) => file.map(|file| file.service),
        Err(damage) => return Loaded::Damaged(damage),
    };
    match (people, sign_ins) {
        (Ok(None), Ok(None)) => Loaded::Missing,
        (Ok(Some(people)), Ok(Some(sign_ins))) => Loaded::Usable(Box::new(Records {
            people: people.people,
            groups: people.groups,
            sign_ins: sign_ins.sign_ins,
            vaults,
            keys,
            rules: SignInRules::default(),
            service,
            old_web_token: people.old_web_token,
            demo_person: people.demo_person,
            demo_person_on_server: None,
        })),
        (Err(damage), _) | (_, Err(damage)) => Loaded::Damaged(damage),
        // Nobody is on file, so there is no sign-in to miss: a first start that
        // was cut between its two writes.
        (Ok(Some(people)), Ok(None)) if people.people.is_empty() => {
            Loaded::Usable(Box::new(Records {
                old_web_token: people.old_web_token,
                keys,
                ..Records::default()
            }))
        }
        (Ok(None), Ok(Some(_))) => Loaded::Damaged(missing(&state_dir.join(PEOPLE_FILE))),
        (Ok(Some(_)), Ok(None)) => Loaded::Damaged(missing(&state_dir.join(SIGN_INS_FILE))),
    }
}

/// The sentence for a file that has to be there and is not.
pub fn missing(path: &Path) -> String {
    format!("the people file '{}' is missing", path.display())
}

/// `None` when there is no such file.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    #[derive(Deserialize)]
    struct Probe {
        schema_version: u64,
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "the people file '{}' cannot be read: {error}",
                path.display()
            ));
        }
    };
    // The place of the fault, never the text around it: these files hold
    // fingerprints, and this sentence goes to the log.
    let damaged = |error: serde_json::Error| {
        format!(
            "the people file '{}' is damaged at line {}, column {}",
            path.display(),
            error.line(),
            error.column()
        )
    };
    let probe: Probe = serde_json::from_slice(&bytes).map_err(damaged)?;
    if probe.schema_version != u64::from(SCHEMA_VERSION) {
        return Err(format!(
            "the people file '{}' has format {}, and this Hatchdoor reads format {SCHEMA_VERSION}",
            path.display(),
            probe.schema_version
        ));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(damaged)
}

pub fn write_people(state_dir: &Path, records: &Records) -> Result<(), String> {
    write_json(
        &state_dir.join(PEOPLE_FILE),
        &PeopleFile {
            schema_version: SCHEMA_VERSION,
            people: records.people.clone(),
            groups: records.groups.clone(),
            old_web_token: records.old_web_token.clone(),
            demo_person: records.demo_person.clone(),
        },
        None,
    )
}

pub fn write_sign_ins(state_dir: &Path, sign_ins: &[SignIn]) -> Result<(), String> {
    write_json(
        &state_dir.join(SIGN_INS_FILE),
        &SignInsFile {
            schema_version: SCHEMA_VERSION,
            sign_ins: sign_ins.to_vec(),
        },
        None,
    )
}

pub(super) fn write_vaults(state_dir: &Path, vaults: &[VaultOnFile]) -> Result<(), String> {
    write_json(
        &state_dir.join(VAULT_ACCESS_FILE),
        &VaultAccessFile {
            schema_version: SCHEMA_VERSION,
            vaults: vaults.to_vec(),
        },
        None,
    )
}

pub fn write_keys(state_dir: &Path, keys: &[KeyOnFile]) -> Result<(), String> {
    write_json(
        &state_dir.join(AGENT_KEYS_FILE),
        &AgentKeysFile {
            schema_version: SCHEMA_VERSION,
            keys: keys.to_vec(),
        },
        None,
    )
}

pub fn write_service(state_dir: &Path, service: Option<&SignInService>) -> Result<(), String> {
    let path = state_dir.join(SERVICE_FILE);
    let Some(service) = service else {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("could not delete '{}': {error}", path.display()))
            }
            _ => Ok(()),
        };
    };
    let file = ServiceFile {
        schema_version: SCHEMA_VERSION,
        service: service.clone(),
    };
    write_json(&path, &file, None)
}

/// `owned_like` is as in [`replace`].
pub fn write_json<T: Serialize>(
    path: &Path,
    value: &T,
    owned_like: Option<&Path>,
) -> Result<(), String> {
    let encoded = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("could not encode '{}': {error}", path.display()))?;
    replace(path, &encoded, owned_like)
}

/// Put `contents` in place of `path` in one step, readable by Hatchdoor's own
/// account only. Written beside it and renamed over it, so a reader, a backup
/// or the next start after a crash sees the old file or the new one, never
/// half of one. The file belongs to the account `owned_like` belongs to, when
/// that is given.
pub fn replace(path: &Path, contents: &[u8], owned_like: Option<&Path>) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let failed = |error: std::io::Error| format!("could not write '{}': {error}", path.display());
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(failed)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary: PathBuf = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        // One left by a crash. It is removed and never written through: the
        // name can be guessed, and `root` runs this too.
        if let Err(error) = std::fs::remove_file(&temporary)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error);
        }
        let mut file = options.open(&temporary)?;
        #[cfg(unix)]
        if let Some(like) = owned_like {
            use std::os::unix::fs::MetadataExt;
            let (wanted, now) = (std::fs::metadata(like)?, file.metadata()?);
            if wanted.uid() != now.uid() {
                std::os::unix::fs::fchown(&file, Some(wanted.uid()), Some(wanted.gid()))?;
            }
        }
        #[cfg(not(unix))]
        let _ = owned_like;
        file.write_all(contents)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        // The new name is on the disk once its folder is. Windows has no such
        // step.
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.map_err(failed)
}

pub fn written_time(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(at).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn read_time(value: &str) -> Option<SystemTime> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(SystemTime::from)
}
