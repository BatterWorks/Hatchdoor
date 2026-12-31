//! The outside sign-in service says that someone signed out there, or may no
//! longer sign in (OpenID Connect Back-Channel Logout 1.0, ADR-58 decision 13).
//!
//! Its message ends sign-ins that were made through it, and nothing else: no
//! password, no agent key, no sign-in made with a password. Anyone can send one,
//! so it counts only with the signature of the service. One event there brings
//! several messages, in any order and sometimes twice.

use std::time::{Duration, SystemTime};

use super::service_exchange::{Keys, Provider, SignOutThere};
use super::sign_in_service::SignInService;
use super::tie::faulty;
use super::*;

/// The public keys of the service are asked for again after this long.
const KEYS_KEPT: Duration = Duration::from_secs(5 * 60);
/// And this long after the last time, for a message they do not fit: the
/// service can have a new key. Made-up messages ask it nothing more, and a real
/// one comes again.
const ASKED_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// The same when it did not answer. Pocket ID sends a message four times within
/// ten seconds and then gives up, so a longer rest would lose it.
const ASKED_AGAIN_AFTER_A_FAILURE: Duration = Duration::from_secs(1);
/// How many messages are remembered. The oldest go first.
const MESSAGES_KEPT: usize = 1000;

/// What the service was asked for the messages, for the next one.
#[derive(Default)]
pub(super) struct Heard {
    /// The address of the service asked last, when it had answered or not, and
    /// for how long it is left alone since.
    asked: Option<(String, SystemTime, Duration)>,
    published: Option<Published>,
    /// What to record of the sign-ins that ended and could not be saved. The
    /// next message saves both.
    unsaved: Vec<Entry>,
}

/// The keys of the service at `address`, as they were at `at`.
struct Published {
    address: String,
    at: SystemTime,
    provider: Provider,
    keys: Keys,
}

/// A message this server went by, until it runs out, with the address of the
/// service. A second copy does nothing, and a sign-in that was still being made
/// meanwhile is refused.
pub(super) type SignedOutThere = (String, SignOutThere);

impl PeopleAccess {
    /// End the sign-ins `message` is about. One about a sign-in that ended
    /// already is taken too. The refusal is for a message that does not hold, or
    /// for one that cannot be looked at now ([`Refused::ServiceDown`]).
    pub async fn hear_a_sign_out(&self, message: String) -> Result<(), Refused> {
        let turns = &self.inner.sign_out_messages;
        self.with_a_turn(turns, move |people| {
            let service = people.connected_service()?;
            let there = people.read_sign_out(&service, &message)?;
            let now = people.inner.clock.now();
            {
                let mut taken = people.signed_out_there();
                taken.retain(|(_, each)| each.ends_at > now);
                let mut taken_here = taken.iter().filter(|(at, _)| *at == service.address);
                if !taken_here.any(|(_, each)| each.id == there.id) {
                    // Before it ends anything, for a sign-in being made right now.
                    taken.push((service.address.clone(), there.clone()));
                    keep_newest(&mut taken, MESSAGES_KEPT);
                } else if people.heard().unsaved.is_empty() {
                    return Ok(());
                }
            }
            people.end_what_it_names(&service, &there, now)
        })
        .await
    }

    /// What `message` says, once the service proves to have signed it. Waits
    /// for the network now and then.
    fn read_sign_out(
        &self,
        service: &SignInService,
        message: &str,
    ) -> Result<SignOutThere, Refused> {
        let is_within = |at: SystemTime, limit: Duration| {
            let passed = self.inner.clock.now().duration_since(at);
            passed.is_ok_and(|passed| passed < limit)
        };
        let read = |published: &Published| {
            let now = self.inner.clock.now();
            (published.provider).sign_out_in(message, &published.keys, &service.client_id, now)
        };
        // One message at a time gets here, so nobody waits for this lock.
        let mut heard = self.heard();
        if let Some(published) = &heard.published
            && published.address == service.address
            && is_within(published.at, KEYS_KEPT)
            && let Ok(there) = read(published)
        {
            return Ok(there);
        }
        let asked = heard.asked.as_ref();
        if asked
            .is_some_and(|(address, at, rest)| *address == service.address && is_within(*at, *rest))
        {
            // Not in the log: anyone can send one of these after the other.
            return Err(Refused::ServiceDown(service.name.clone()));
        }
        let found = Provider::discover(&service.address)
            .and_then(|provider| Ok((provider.keys()?, provider)));
        let at = self.inner.clock.now();
        let rest = match &found {
            Ok(_) => ASKED_AGAIN_AFTER,
            Err(_) => ASKED_AGAIN_AFTER_A_FAILURE,
        };
        heard.asked = Some((service.address.clone(), at, rest));
        let (keys, provider) = found.map_err(|fault| {
            faulty(service, fault);
            Refused::ServiceDown(service.name.clone())
        })?;
        self.keep_provider(&service.address, provider.clone());
        let there = read(heard.published.insert(Published {
            address: service.address.clone(),
            at,
            provider,
            keys,
        }));
        there.map_err(|reason| {
            tracing::warn!(
                "A sign-out message for the sign-in service '{}' was refused: {reason}",
                service.name
            );
            Refused::ServiceNotTrusted(service.name.clone())
        })
    }

    fn end_what_it_names(
        &self,
        service: &SignInService,
        there: &SignOutThere,
        now: SystemTime,
    ) -> Result<(), Refused> {
        self.end_half_way(|address, account| {
            address == service.address
                && there.names(&account.id, account.session.as_deref(), account.issued_at)
        });
        let ends = |sign_in: &SignIn| {
            (sign_in.through.as_ref()).is_some_and(|through| {
                through.service == service.address
                    && there.names(
                        &through.account,
                        through.session.as_deref(),
                        through.issued_at,
                    )
            })
        };
        let any = {
            // A change under way may be making one of them.
            let _changing = self.changing();
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.sign_ins.iter().any(ends)
        };
        let mut entries = std::mem::take(&mut self.heard().unsaved);
        if !any && entries.is_empty() {
            return Ok(());
        }
        let ended = self.change(Unsaved::Kept, |records| {
            let ended = records.end_those(ends).into_iter();
            entries.extend(ended.map(|(person, signed_out)| Entry {
                person: Some(person),
                service: Some(service.name.clone()),
                signed_out,
                ..Entry::new(
                    Action::PersonSignedOut,
                    EntryActor::SERVER,
                    SERVICE,
                    &CameFrom::default(),
                    now,
                )
            }));
            Ok(entries.clone())
        });
        if let Err(Refused::Failed(error)) = &ended {
            self.heard().unsaved = entries;
            tracing::error!(
                "The sign-in service ended a sign-in, but it could not be saved, so a restart \
                 before the next saved change brings it back: {error}"
            );
        }
        ended
    }

    /// Whether the service at `service` said that this sign-in as `account`
    /// ended there, while it was still being made here.
    pub(super) fn is_signed_out_there(
        &self,
        service: &str,
        account: &str,
        session: Option<&str>,
        issued_at: u64,
    ) -> bool {
        self.signed_out_there()
            .iter()
            .any(|(address, there)| address == service && there.names(account, session, issued_at))
    }

    /// The refusal of a change that makes a sign-in which the service ended
    /// meanwhile.
    pub(super) fn no_sign_in_that_ended_there(
        &self,
        before: &Records,
        after: &Records,
    ) -> Result<(), Refused> {
        let is_new = |sign_in: &&SignIn| {
            let mut known = before.sign_ins.iter();
            !known.any(|each| each.fingerprint == sign_in.fingerprint)
        };
        let ended = after.sign_ins.iter().filter(is_new).any(|sign_in| {
            (sign_in.through.as_ref()).is_some_and(|through| {
                self.is_signed_out_there(
                    &through.service,
                    &through.account,
                    through.session.as_deref(),
                    through.issued_at,
                )
            })
        });
        match &after.service {
            Some(service) if ended => Err(Refused::ServiceRefused(service.name.clone())),
            _ => Ok(()),
        }
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        let heard = self.inner.heard.lock();
        heard.unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn signed_out_there(&self) -> MutexGuard<'_, Vec<SignedOutThere>> {
        let taken = self.inner.signed_out_there.lock();
        taken.unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
