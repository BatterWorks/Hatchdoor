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

/// The page of the web app a link opens.
const PAGE: &str = "/invite";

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
    pub fn is_live(&self, now: SystemTime) -> bool {
        one_time_link::is_live(&self.ends_at, now)
    }
}

/// An invite made for `admin`, as it goes on file and as they see it.
pub(super) fn fresh(admin: &PersonRef, now: SystemTime) -> Result<(Invite, OneTimeLink), Refused> {
    let link = OneTimeLink::fresh(PAGE, LIFETIME, now).map_err(Refused::Failed)?;
    let invite = Invite {
        fingerprint: link.fingerprint(),
        ends_at: link.ends_at.clone(),
        made_by: admin.id.clone(),
    };
    Ok((invite, link))
}

/// Whom a link that works is for, and who sent it.
#[derive(Debug, Serialize)]
pub struct Invited {
    pub sign_in_name: String,
    pub invited_by: String,
    /// An admin excused them from a code. They may choose a longer password
    /// instead.
    pub code_optional: bool,
    /// The outside service they can choose in place of a password.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_service: Option<String>,
}

/// What someone sends to join.
pub struct Joining {
    /// What the page they joined on called them, when they say so. An admin
    /// can have given them another name since they opened it.
    pub sign_in_name: Option<String>,
    pub password: String,
    pub authenticator_code: Option<String>,
    pub authenticator_key: Option<String>,
    /// Someone who may do without a code wants one all the same.
    pub with_a_code: bool,
    pub keep: bool,
}

impl Joining {
    pub(super) fn wants_a_code(&self) -> bool {
        self.with_a_code || self.authenticator_key.is_some()
    }
}

impl PeopleAccess {
    /// Whom the invite link with this `code` is for. It works as before after
    /// that.
    pub fn check_invite(&self, code: &str, address: Option<IpAddr>) -> Result<Invited, Refused> {
        self.counting_dead_links(self.invited(code), code, address)
    }

    fn invited(&self, code: &str) -> Result<Invited, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let person = records.invited_with(code, self.inner.clock.now())?;
        let maker = person.invite.as_ref().map(|invite| &invite.made_by);
        Ok(Invited {
            sign_in_name: person.sign_in_name.clone(),
            code_optional: records.may_do_without_code(person),
            sign_in_service: records.service.as_ref().map(|service| service.name.clone()),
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
        self.with_a_password_turn(move |people| {
            let answer = people.finish_invite(&code, given, &caller);
            people.counting_dead_links(answer, &code, caller.address)
        })
        .await
    }

    fn finish_invite(
        &self,
        code: &str,
        given: Joining,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let (person, may_do_without) = self.invited_person(code)?;
        let with_a_code = !may_do_without || given.wants_a_code();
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
        let way_in = self.first_way_in(&chosen, with_a_code)?;
        self.let_in(code, &person, way_in, caller)
    }

    /// Whom the link with this `code` is for, and whether they may do without a
    /// code.
    pub(super) fn invited_person(&self, code: &str) -> Result<(Person, bool), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        let person = records.invited_with(code, self.inner.clock.now())?;
        Ok((person.clone(), records.may_do_without_code(person)))
    }

    /// Give `person`, whom the link with this `code` is for, `way_in` and sign
    /// them in.
    pub(super) fn let_in(
        &self,
        code: &str,
        person: &Person,
        way_in: FirstWayIn,
        caller: &Caller,
    ) -> Result<NewSignIn, Refused> {
        let (keep, through) = (way_in.keep, way_in.through.clone());
        let vouched_for = through.as_ref().is_some_and(|through| through.strong);
        self.sign_in_person(person, keep, through, caller, |records, act| {
            // Asked again now that nobody else can change the answer: the
            // link can have been used, replaced or taken away meanwhile.
            let here = records.invited_with(code, act.now)?;
            let has_a_second_step = vouched_for || way_in.authenticator.is_some();
            if !has_a_second_step && !records.may_do_without_code(here) {
                let offered = NewAuthenticator::for_person(&here.sign_in_name)?;
                return Err(Refused::AuthenticatorNeeded(Box::new(offered)));
            }
            way_in.check(records)?;
            let along = way_in.entry(act, Action::InviteUsed);
            let id = here.id.clone();
            let here = records.person_mut(&id).ok_or(Refused::DeadInvite)?;
            if here.sign_in_name != person.sign_in_name {
                return Err(Refused::Renamed(here.sign_in_name.clone()));
            }
            here.invite = None;
            way_in.give_to(here);
            Ok(along)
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
