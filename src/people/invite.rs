//! The one-time invite link (ADR-58 decision 1): how everyone but the first
//! admin joins.
//!
//! The link is on the record of the person it is for, as a fingerprint, so
//! the link itself is seen once, by the admin who made it. It is spent when
//! the person has finished and not when it is opened. A new one takes its
//! place, and removing the person takes it away. All of these, and one that
//! ran out, get one answer.

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::*;

const LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The page of the web app a link opens, with the code behind the `#` as in
/// `setup_link`.
const PAGE: &str = "/invite#";

/// An invite nobody has joined with yet, as `people.json` holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    /// Of the code in the link.
    fingerprint: String,
    pub ends_at: String,
    /// The ID of the admin whom the link names.
    made_by: String,
}

impl Invite {
    /// One whose date cannot be read has run out.
    pub fn is_live(&self, now: SystemTime) -> bool {
        read_time(&self.ends_at).is_some_and(|ends| now < ends)
    }
}

/// A link just made. The code exists nowhere else.
pub struct InviteLink {
    pub code: String,
    pub ends_at: String,
}

impl InviteLink {
    /// The link itself, on an instance people open at `address`.
    pub fn at(&self, address: &str) -> String {
        format!("{address}{PAGE}{}", self.code)
    }
}

/// An invite made by `actor`, as it goes on file and as the admin sees it.
pub(super) fn fresh(actor: &Actor, now: SystemTime) -> Result<(Invite, InviteLink), Refused> {
    let code = fingerprint::new_code().map_err(Refused::Failed)?;
    let ends_at = written_time(now + LIFETIME);
    let invite = Invite {
        fingerprint: fingerprint::of_code(&code),
        ends_at: ends_at.clone(),
        made_by: actor.person().id.clone(),
    };
    Ok((invite, InviteLink { code, ends_at }))
}

/// Whom a link that works is for, and who sent it.
#[derive(Debug, Serialize)]
pub struct Invited {
    pub sign_in_name: String,
    pub invited_by: String,
}

/// What someone sends to join.
pub struct Joining {
    /// What the page they joined on called them, when they say so. An admin
    /// can have given them another name since they opened it.
    pub sign_in_name: Option<String>,
    pub password: String,
    pub authenticator_code: Option<String>,
    pub authenticator_key: Option<String>,
    pub keep: bool,
}

impl PeopleAccess {
    /// Whom the invite link with this `code` is for. It works as before after
    /// that.
    pub fn check_invite(&self, code: &str) -> Result<Invited, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let person = records.invited_with(code, self.inner.clock.now())?;
        let maker = person.invite.as_ref().map(|invite| &invite.made_by);
        Ok(Invited {
            sign_in_name: person.sign_in_name.clone(),
            invited_by: records
                .people
                .iter()
                .find(|other| Some(&other.id) == maker)
                .map(|maker| maker.sign_in_name.clone())
                .unwrap_or_default(),
        })
    }

    /// Give the person an invite link is for their way in, and sign them in.
    /// Only that spends the link.
    pub async fn join(
        &self,
        code: String,
        given: Joining,
        caller: Caller,
    ) -> Result<NewSignIn, Refused> {
        self.with_a_password_turn(move |people| people.finish_invite(&code, given, &caller))
            .await
    }

    fn finish_invite(
        &self,
        code: &str,
        given: Joining,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let now = self.inner.clock.now();
        let person = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.invited_with(code, now)?.clone()
        };
        if given
            .sign_in_name
            .is_some_and(|name| name != person.sign_in_name)
        {
            return Err(Refused::Renamed(person.sign_in_name));
        }
        let chosen = Credentials {
            sign_in_name: person.sign_in_name.clone(),
            password: given.password,
            authenticator_code: given.authenticator_code,
            authenticator_key: given.authenticator_key,
            keep: given.keep,
        };
        let (way_in, authenticator) = self.first_way_in(&chosen)?;
        self.sign_in_person(&person, chosen.keep, caller, |records| {
            // Asked again now that nobody else can change the answer: the
            // link can have been used, replaced or taken away meanwhile.
            let id = records.invited_with(code, now)?.id.clone();
            let here = records.person_mut(&id).ok_or(Refused::DeadInvite)?;
            if here.sign_in_name != person.sign_in_name {
                return Err(Refused::Renamed(here.sign_in_name.clone()));
            }
            here.invite = None;
            here.ways_in = vec![way_in];
            here.authenticator = Some(authenticator);
            Ok(vec![Action::InviteUsed])
        })
    }
}

impl Records {
    fn invited_with(&self, code: &str, now: SystemTime) -> Result<&Person, Refused> {
        let fingerprint = fingerprint::of_code(code);
        self.people
            .iter()
            .find(|person| {
                person.is_here()
                    && person.invite.as_ref().is_some_and(|invite| {
                        invite.fingerprint == fingerprint && invite.is_live(now)
                    })
            })
            .ok_or(Refused::DeadInvite)
    }
}
