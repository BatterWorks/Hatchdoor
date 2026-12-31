//! The activity record (ADR-62): who did what, other than editing notes.
//!
//! `activity.jsonl` in the state folder, one JSON object per line, only ever
//! added to. Every entry is also a log line. Wrong guesses are not in it.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::Serialize;

use super::actor::PersonRef;

pub const ACTIVITY_FILE: &str = "activity.jsonl";

/// One action. The names in it are the ones of that day.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub at: String,
    pub action: Action,
    /// Who did it.
    pub actor: EntryActor,
    /// Whom an admin did it to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person: Option<EntryPerson>,
    /// What that person is called from then on, at a rename.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    pub way_in: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The devices that this signed out: the actor's other ones, or those of
    /// the person it was done to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub signed_out: Vec<SignedOut>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SignedOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// The first admin was made, and signed in by it.
    SetupFinished,
    SignedIn,
    /// Someone who had no authenticator app on file added one.
    AuthenticatorAdded,
    AuthenticatorReplaced,
    PasswordChanged,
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
    /// An admin made a link for someone who forgot their password.
    ResetLinkMade,
    ResetLinkCancelled,
    /// Someone chose a new password with a reset link, and was signed in by it.
    /// The actor is the server when the command there made the link.
    ResetLinkUsed,
    /// An admin took the authenticator app of someone else off file.
    AuthenticatorRemoved,
}

/// Who did something: a person, or whoever ran a command on the server.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum EntryActor {
    Person(EntryPerson),
    Server { server: bool },
}

impl EntryActor {
    pub const SERVER: Self = Self::Server { server: true };

    fn name(&self) -> &str {
        match self {
            Self::Person(person) => &person.sign_in_name,
            Self::Server { .. } => "(the server)",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EntryPerson {
    pub person_id: String,
    pub sign_in_name: String,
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

/// The same entry in the log.
pub fn log(entry: &Entry) {
    let what = match entry.action {
        Action::SetupFinished => "setup finished",
        Action::SignedIn => "signed in",
        Action::AuthenticatorAdded => "added an authenticator app",
        Action::AuthenticatorReplaced => "moved to another authenticator app",
        Action::PasswordChanged => "changed the password",
        Action::SignInsEnded => "signed out other devices",
        Action::PersonAdded => "added a person",
        Action::InviteMadeAgain => "made a new invite link",
        Action::InviteUsed => "joined with an invite link",
        Action::PersonRenamed => "renamed a person",
        Action::AdminMade => "made a person an admin",
        Action::AdminUnmade => "took the admin role away",
        Action::PersonRemoved => "removed a person",
        Action::ResetLinkMade => "made a reset link",
        Action::ResetLinkCancelled => "cancelled a reset link",
        Action::ResetLinkUsed => "chose a new password with a reset link",
        Action::AuthenticatorRemoved => "removed the authenticator app of a person",
    };
    tracing::info!(
        person = %entry.actor.name(),
        done_to = entry.person.as_ref().map(|person| person.sign_in_name.as_str()),
        new_name = entry.new_name.as_deref(),
        way_in = entry.way_in,
        address = entry.address.as_deref().unwrap_or("unknown"),
        device = entry.device.as_deref().unwrap_or("unknown"),
        signed_out = entry.signed_out.len(),
        "Activity: {what}"
    );
}
