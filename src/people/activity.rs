//! The activity record (ADR-62): who did what, other than editing notes.
//!
//! `activity.jsonl` in the state folder, one JSON object per line, only ever
//! added to. Every entry is also a log line. Wrong guesses are not in it.

use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::actor::PersonRef;
use super::agent_keys::{KeyLevel, KeyVaults};

pub const ACTIVITY_FILE: &str = "activity.jsonl";

/// One action. The names in it are the ones of that day.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub at: String,
    pub action: Action,
    /// Who did it.
    pub actor: EntryActor,
    /// Whom an admin did it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<EntryPerson>,
    /// Which Vault it was about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<EntryVault>,
    /// Which group it was about, or was done through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<EntryGroup>,
    /// Which agent key it was about, by the name it had before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<EntryKey>,
    /// Which outside sign-in service it was about, by its name of then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// What the person or group can do with that Vault from then on, or the
    /// most the key can do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<KeyLevel>,
    /// What that was before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier_level: Option<KeyLevel>,
    /// What that person, Vault, group or key is called from then on, at a rename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// Which settings of the instance or of the Vault got another value,
    /// without the value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<String>,
    pub way_in: Cow<'static, str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The devices that this signed out: the actor's other ones, or those of
    /// the person it was done to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signed_out: Vec<SignedOut>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignedOut {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// The first admin was made, and signed in by it.
    SetupFinished,
    SignedIn,
    /// Someone who had no authenticator app on file added one.
    AuthenticatorAdded,
    AuthenticatorReplaced,
    /// Someone an admin excused from a code took their own app off file, and
    /// chose a longer password with it.
    CodeGivenUp,
    PasswordChanged,
    /// Someone who signs in through the outside service chose a password beside
    /// it, or removed theirs.
    PasswordAdded,
    PasswordRemoved,
    /// Someone ended sign-ins of their own on other devices.
    SignInsEnded,
    /// An admin added someone and made their invite link.
    PersonAdded,
    InviteMadeAgain,
    /// Whoever was invited joined, and was signed in by it.
    InviteUsed,
    PersonRenamed,
    AdminMade,
    AdminUnmade,
    PersonRemoved,
    /// An admin added a group. Each person in it has an entry of their own.
    GroupAdded,
    GroupRenamed,
    GroupRemoved,
    PersonPutInGroup,
    /// An admin took someone out of a group, or removed the person.
    PersonTakenOutOfGroup,
    /// An admin made a link for someone who forgot their password.
    ResetLinkMade,
    ResetLinkCancelled,
    /// Someone chose a new password with a reset link, and was signed in by it.
    /// The actor is the server when the command there made the link.
    ResetLinkUsed,
    /// An admin took the authenticator app of someone else off file.
    AuthenticatorRemoved,
    /// Every sign-in of someone else ended, or the ones that were older than a
    /// sign-in may be from then on.
    PersonSignedOut,
    VaultAdded,
    VaultRenamed,
    /// Its source, Git settings, exclusions, archive folder or commit identity.
    VaultSettingsChanged,
    VaultTurnedOn,
    VaultTurnedOff,
    /// A recovery branch was asked for. The Vault says how that went.
    RecoveryBranchAsked,
    /// It went for everyone, and its files stayed.
    VaultRemoved,
    VaultBroughtBack,
    VaultFilesDeleted,
    /// Its folder was gone, and it went off the list of removed Vaults.
    VaultForgotten,
    /// Another person owns it from then on.
    VaultGivenAway,
    /// Someone, or a group, was let into a Vault. An admin can have done it for
    /// themselves.
    VaultShared,
    VaultAccessChanged,
    /// Someone or a group was taken out of a Vault, or the Vault, the person or
    /// the group went.
    VaultSharingStopped,
    /// Someone gave up their own access to a Vault.
    VaultLeft,
    /// Someone made a key for an agent of their own, or an admin for one of
    /// somebody else.
    KeyMade,
    KeyChanged,
    /// It stopped before any end date, also because its person was removed.
    KeyCancelled,
    /// It had ended by itself, and went off the list.
    KeyCleared,
    InstanceSettingsChanged,
    /// People who are no admin may do without a code from then on.
    SecondStepLifted,
    /// Someone connected their account at the outside sign-in service.
    TieMade,
    TieRemoved,
    /// Which service people can sign in through, or how Hatchdoor deals with
    /// it.
    ServiceConnected,
    ServiceChanged,
    ServiceDisconnected,
    /// An admin picked whom visitors look around as while this instance is a
    /// public demo.
    DemoPersonPicked,
    /// Nobody is picked any more, also because the person was removed.
    DemoPersonUnpicked,
}

/// Who did something: a person, one of their agents, an agent with the token of
/// 2.x, or whoever ran a command on the server. An entry is read back as the
/// first of these that it fits.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EntryActor {
    Agent {
        #[serde(flatten)]
        person: EntryPerson,
        key: EntryKey,
    },
    Person(EntryPerson),
    /// An agent nobody can say the person of: the token of 2.x was everybody's.
    KeyAlone {
        key: EntryKey,
    },
    Server {
        server: bool,
    },
}

impl EntryActor {
    pub const SERVER: Self = Self::Server { server: true };

    fn name(&self) -> &str {
        match self {
            Self::Person(person) | Self::Agent { person, .. } => &person.sign_in_name,
            Self::KeyAlone { .. } => "(not known)",
            Self::Server { .. } => "(the server)",
        }
    }

    fn key(&self) -> Option<&str> {
        match self {
            Self::Agent { key, .. } | Self::KeyAlone { key } => Some(&key.name),
            Self::Person(_) | Self::Server { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryPerson {
    pub person_id: String,
    pub sign_in_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryVault {
    pub vault_id: String,
    /// Missing when the Vault list could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryGroup {
    pub group_id: String,
    pub name: String,
}

/// An agent key, and what it reaches when the entry is about the key itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryKey {
    pub key_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vaults: Option<KeyVaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
}

impl From<&PersonRef> for EntryPerson {
    fn from(person: &PersonRef) -> Self {
        Self {
            person_id: person.id.clone(),
            sign_in_name: person.sign_in_name.clone(),
        }
    }
}

/// Add `entries`, all from one change, to the record in `state_dir`.
pub fn append(state_dir: &Path, entries: &[Entry]) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let path = state_dir.join(ACTIVITY_FILE);
    let mut lines = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut lines, entry)
            .map_err(|error| format!("could not encode an activity record entry: {error}"))?;
        lines.push(b'\n');
    }
    (|| {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        // A crash can leave half a line at the end. Closing it keeps this
        // entry on a line of its own.
        if file.seek(SeekFrom::End(0))? > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                lines.insert(0, b'\n');
            }
        }
        file.write_all(&lines)?;
        file.sync_data()
    })()
    .map_err(|error: std::io::Error| {
        format!(
            "could not add to the activity record '{}': {error}",
            path.display()
        )
    })
}

/// The record in `state_dir`, oldest entry first. An entry is taken as it was
/// written, whichever version wrote it. A line that is no entry is the half one
/// a crash left behind.
pub fn read(state_dir: &Path) -> Result<Vec<serde_json::Value>, String> {
    let path = state_dir.join(ACTIVITY_FILE);
    let written = match std::fs::read(&path) {
        Ok(written) => written,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "could not read the activity record '{}': {error}",
                path.display()
            ));
        }
    };
    let lines = written.split(|byte| *byte == b'\n');
    Ok(lines
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}

/// The same entry in the log.
pub fn log(entry: &Entry) {
    let what = match entry.action {
        Action::SetupFinished => "setup finished",
        Action::SignedIn => "signed in",
        Action::AuthenticatorAdded => "added an authenticator app",
        Action::AuthenticatorReplaced => "moved to another authenticator app",
        Action::CodeGivenUp => "stopped using an authenticator app",
        Action::PasswordChanged => "changed the password",
        Action::PasswordAdded => "chose a first password",
        Action::PasswordRemoved => "removed the password",
        Action::SignInsEnded => "signed out other devices",
        Action::PersonAdded => "added a person",
        Action::InviteMadeAgain => "made a new invite link",
        Action::InviteUsed => "joined with an invite link",
        Action::PersonRenamed => "renamed a person",
        Action::AdminMade => "made a person an admin",
        Action::AdminUnmade => "took the admin role away",
        Action::PersonRemoved => "removed a person",
        Action::GroupAdded => "added a group",
        Action::GroupRenamed => "renamed a group",
        Action::GroupRemoved => "removed a group",
        Action::PersonPutInGroup => "put a person in a group",
        Action::PersonTakenOutOfGroup => "took a person out of a group",
        Action::ResetLinkMade => "made a reset link",
        Action::ResetLinkCancelled => "cancelled a reset link",
        Action::ResetLinkUsed => "chose a new password with a reset link",
        Action::AuthenticatorRemoved => "removed the authenticator app of a person",
        Action::PersonSignedOut => "signed a person out",
        Action::VaultAdded => "added a Vault",
        Action::VaultRenamed => "renamed a Vault",
        Action::VaultSettingsChanged => "changed the settings of a Vault",
        Action::VaultTurnedOn => "turned a Vault on",
        Action::VaultTurnedOff => "turned a Vault off",
        Action::RecoveryBranchAsked => "asked for a recovery branch",
        Action::VaultRemoved => "removed a Vault",
        Action::VaultBroughtBack => "brought a removed Vault back",
        Action::VaultFilesDeleted => "deleted the files of a removed Vault",
        Action::VaultForgotten => "took a removed Vault without a folder off the list",
        Action::VaultGivenAway => "gave a Vault to",
        Action::VaultShared => "shared a Vault",
        Action::VaultAccessChanged => "changed what a person or group can do with a Vault",
        Action::VaultSharingStopped => "stopped sharing a Vault",
        Action::VaultLeft => "left a Vault",
        Action::KeyMade => "made an agent key",
        Action::KeyChanged => "changed an agent key",
        Action::KeyCancelled => "cancelled an agent key",
        Action::KeyCleared => "took an ended agent key off the list",
        Action::InstanceSettingsChanged => "changed the settings of this Hatchdoor",
        Action::SecondStepLifted => "let people who are no admin do without a code",
        Action::TieMade => "connected their account at the outside sign-in service",
        Action::TieRemoved => "removed an account at the outside sign-in service",
        Action::ServiceConnected => "connected an outside sign-in service",
        Action::ServiceChanged => "changed the outside sign-in service",
        Action::ServiceDisconnected => "disconnected the outside sign-in service",
        Action::DemoPersonPicked => "picked a person for a public demo",
        Action::DemoPersonUnpicked => "left a public demo with nobody picked",
    };
    tracing::info!(
        person = %entry.actor.name(),
        by_key = entry.actor.key(),
        done_to = entry.person.as_ref().map(|person| person.sign_in_name.as_str()),
        group = entry.group.as_ref().map(|group| group.name.as_str()),
        new_name = entry.new_name.as_deref(),
        vault = entry.vault.as_ref().map(|vault| vault.name.as_deref().unwrap_or(&vault.vault_id)),
        key = entry.key.as_ref().map(|key| key.name.as_str()),
        service = entry.service.as_deref(),
        level = entry.level.map(tracing::field::debug),
        settings = (!entry.settings.is_empty()).then(|| entry.settings.join(", ")),
        way_in = &*entry.way_in,
        address = entry.address.as_deref().unwrap_or("unknown"),
        device = entry.device.as_deref().unwrap_or("unknown"),
        signed_out = entry.signed_out.len(),
        "Activity: {what}"
    );
}
