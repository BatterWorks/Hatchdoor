//! The outside sign-in service an admin connects (ADR-58 decisions 13, 14 and
//! 17): its settings, where they come from, and what a change of them does.
//!
//! There is one at most. The environment names it, or an admin does on the
//! Security page, and then it is on file in the state folder with its secret,
//! readable by Hatchdoor's own account alone (ADR-61 decision 3). The people on
//! file carry it ([`Records::service`]), so that a change of it is one step
//! with what it does to them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::activity::SignedOut;
use super::service_exchange::{Fault, Provider, is_allowed};
use super::*;

const URL: &str = "HATCHDOOR_SIGN_IN_SERVICE_URL";
const CLIENT_ID: &str = "HATCHDOOR_SIGN_IN_SERVICE_CLIENT_ID";
const CLIENT_SECRET: &str = "HATCHDOOR_SIGN_IN_SERVICE_CLIENT_SECRET";
const NAME: &str = "HATCHDOOR_SIGN_IN_SERVICE_NAME";
const STRONG_WORDS: &str = "HATCHDOOR_SIGN_IN_SERVICE_STRONG_WORDS";
const DIRECT: &str = "HATCHDOOR_SIGN_IN_SERVICE_DIRECT";

/// The words for a sign-in that needs no code from Hatchdoor on top: a passkey,
/// or a password with a second step. Each was read in the project's own
/// documentation, and in its source where that says nothing.
///
/// - `phr` and `phrh`: a login that cannot be phished, and one with a key in
///   hardware. OpenID Connect Extended Authentication Profile (EAP) ACR
///   Values 1.0, <https://openid.net/specs/openid-connect-eap-acr-values-1_0.html>.
///   Pocket ID gives `phr` for a passkey, and `otp` for a code it emailed,
///   which stays weak: `backend/internal/service/jwt_service.go`.
/// - `mfa`: more than one step. RFC 8176,
///   <https://www.rfc-editor.org/rfc/rfc8176>.
///   - Authelia: "User used multiple factors to login",
///     <https://www.authelia.com/reference/guides/authentication-method-references/>.
///     Every other word on that page names one step or the way it was asked.
///   - Keycloak gives no word by itself. Its Server Administration Guide,
///     "Adding an authenticator reference value", lets an admin put one on a
///     step of the sign-in, and our manual says to put `mfa` on the second.
///     <https://www.keycloak.org/docs/latest/server_admin/>
///   - authentik does not list its words in its documentation. Its source gives
///     `mfa` for a login with a device: `authentik/providers/oauth2/id_token.py`
///     and `authentik/common/oauth/constants.py`. Its `user`, for a passkey on
///     the first screen, is not here: in RFC 8176 that only says that somebody
///     was there.
pub const SHIPPED_STRONG_WORDS: [&str; 3] = ["phr", "phrh", "mfa"];

/// The longest name, client ID or word taken.
const SHORT_MAX_CHARS: usize = 200;
/// The longest address or secret.
const LONG_MAX_CHARS: usize = 2000;
const WORDS_MAX: usize = 50;

/// A secret that has to stay readable. Nothing shows it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Secret(hidden)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInService {
    /// On the button.
    pub name: String,
    /// Without a slash at the end. Another address is another service, and an
    /// account means nothing without the service that gave it (OpenID Connect
    /// Core, section 5.7).
    pub address: String,
    pub client_id: String,
    pub client_secret: Secret,
    pub strong_words: Vec<String>,
    /// The web app skips its own sign-in page and goes straight to the service.
    #[serde(default)]
    pub direct: bool,
    /// The environment names it, so nobody changes it here and it is in no
    /// file.
    #[serde(skip)]
    pub set_on_server: bool,
}

/// What an admin fills in to connect one.
pub struct NewService {
    pub name: String,
    pub address: String,
    pub client_id: String,
    pub client_secret: String,
    /// `None` for the shipped ones.
    pub strong_words: Option<Vec<String>>,
}

/// One of the values that can be wrong.
#[derive(Clone, Copy)]
enum Field {
    Address,
    ClientId,
    ClientSecret,
    StrongWords,
}

impl Field {
    fn on_the_form(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::ClientId => "client_id",
            Self::ClientSecret => "client_secret",
            Self::StrongWords => "strong_words",
        }
    }

    fn variable(self) -> &'static str {
        match self {
            Self::Address => URL,
            Self::ClientId => CLIENT_ID,
            Self::ClientSecret => CLIENT_SECRET,
            Self::StrongWords => STRONG_WORDS,
        }
    }
}

impl From<(Field, &'static str)> for Refused {
    fn from((field, message): (Field, &'static str)) -> Self {
        Self::Unusable {
            field: field.on_the_form(),
            message,
        }
    }
}

/// `typed` the way addresses of services are compared and kept.
fn plain_address(typed: &str) -> &str {
    typed.trim().trim_end_matches('/')
}

/// What an admin says of the service they change or disconnect.
pub struct OldService {
    /// Its address, as they saw it. Another admin can have moved it since.
    pub address: Option<String>,
    /// Whether the sign-ins made through it end when it goes.
    pub sign_out: bool,
}

/// Whether a sign-in was made through another service than the one at `here`.
fn came_through_another(sign_in: &SignIn, here: Option<&str>) -> bool {
    let through = sign_in.through.as_ref();
    through.is_some_and(|through| Some(&*through.service) != here)
}

/// The service as an admin reads it, without its secret.
#[derive(Debug, Serialize)]
pub struct ServiceReport {
    pub name: String,
    pub address: String,
    pub client_id: String,
    pub strong_words: Vec<String>,
    pub direct: bool,
    pub set_on_server: bool,
    /// How many people connected their account.
    pub people: usize,
    /// Who can sign in through it and has no password.
    pub only_way_in: Vec<String>,
}

/// What the service was at the last start or change, to notice another one. The
/// secret is there as a slow fingerprint: one from the environment is written
/// nowhere, and a short one could be guessed from a fast fingerprint.
#[derive(Serialize, Deserialize)]
struct LastRun {
    name: String,
    address: String,
    client_id: String,
    secret_fingerprint: String,
    strong_words: Vec<String>,
    #[serde(default)]
    direct: bool,
}

/// The section of the instance's bookkeeping file with [`LastRun`], or with
/// nothing when there was no service.
const SECTION: &str = "sign_in_service";

impl SignInService {
    /// The service the environment names, if any. The error names the variable
    /// and never repeats a value.
    pub fn from_environment(
        environment: &BTreeMap<String, String>,
    ) -> Result<Option<Self>, String> {
        let set = |key: &str| {
            let value = environment.get(key).map(|value| value.trim());
            value.filter(|value| !value.is_empty())
        };
        let (address, client_id, client_secret) = match (
            set(URL),
            set(CLIENT_ID),
            set(CLIENT_SECRET),
        ) {
            (Some(address), Some(client_id), Some(secret)) => (address, client_id, secret),
            (None, None, None) => {
                let alone = [NAME, STRONG_WORDS, DIRECT]
                    .into_iter()
                    .find(|key| set(key).is_some());
                return match alone {
                    Some(key) => Err(format!(
                        "{key} is set, but the service it is about is not: set {URL}, {CLIENT_ID} \
                         and {CLIENT_SECRET} too, or remove it"
                    )),
                    None => Ok(None),
                };
            }
            _ => {
                return Err(format!(
                    "{URL}, {CLIENT_ID} and {CLIENT_SECRET} have to be set together or not at all"
                ));
            }
        };
        let direct = match set(DIRECT) {
            None => false,
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            Some(_) => return Err(format!("{DIRECT} has to be true or false")),
        };
        let added = set(STRONG_WORDS).unwrap_or_default().split(',');
        let shipped = SHIPPED_STRONG_WORDS.into_iter();
        let given = NewService {
            name: set(NAME).unwrap_or_default().to_string(),
            address: address.to_string(),
            client_id: client_id.to_string(),
            client_secret: client_secret.to_string(),
            strong_words: Some(shipped.chain(added).map(str::to_string).collect()),
        };
        let service = Self::accept(given)
            .map_err(|(field, message)| format!("{} will not do. {message}", field.variable()))?;
        Ok(Some(Self {
            direct,
            set_on_server: true,
            ..service
        }))
    }

    /// Check what was filled in. The error is the field and what is wrong with
    /// it.
    fn accept(given: NewService) -> Result<Self, (Field, &'static str)> {
        let address = plain_address(&given.address);
        if address.is_empty() {
            return Err((Field::Address, "Type the address of the service."));
        }
        if !is_allowed(address) {
            return Err((Field::Address, "The address starts with https://."));
        }
        let uri: Option<axum::http::Uri> = address.parse().ok();
        let host = uri.as_ref().and_then(axum::http::Uri::host);
        let is_plain = !address.contains(['?', '#', '@']) && address.len() <= LONG_MAX_CHARS;
        let Some(host) = host.filter(|host| !host.is_empty() && is_plain) else {
            return Err((Field::Address, "That is no address of a service."));
        };
        // With nothing typed, its host name says which it is.
        let name = crate::instance_state::clean_line(&given.name, SHORT_MAX_CHARS)
            .unwrap_or_else(|| host.to_string());
        let client_id = given.client_id.trim();
        if client_id.is_empty() || client_id.chars().count() > SHORT_MAX_CHARS {
            return Err((
                Field::ClientId,
                "Type the client ID the service shows for Hatchdoor.",
            ));
        }
        let client_secret = given.client_secret.trim();
        if client_secret.is_empty() || client_secret.len() > LONG_MAX_CHARS {
            return Err((
                Field::ClientSecret,
                "Type the client secret the service shows for Hatchdoor.",
            ));
        }
        let words = given
            .strong_words
            .unwrap_or_else(|| SHIPPED_STRONG_WORDS.map(str::to_string).to_vec());
        let mut strong_words: Vec<String> = Vec::new();
        for word in words.iter().map(|word| word.trim()) {
            if word.is_empty() || strong_words.iter().any(|kept| kept == word) {
                continue;
            }
            if word.len() > SHORT_MAX_CHARS || word.contains(char::is_whitespace) {
                return Err((Field::StrongWords, "A word has no spaces in it."));
            }
            strong_words.push(word.to_string());
        }
        if strong_words.len() > WORDS_MAX {
            return Err((
                Field::StrongWords,
                "That is more words than any service has.",
            ));
        }
        Ok(Self {
            name,
            address: address.to_string(),
            client_id: client_id.to_string(),
            client_secret: Secret(client_secret.to_string()),
            strong_words,
            direct: false,
            set_on_server: false,
        })
    }

    /// What the service at this address publishes, before it becomes the one
    /// people sign in through. Waits for the network.
    fn found(&self) -> Result<Provider, Refused> {
        Provider::discover(&self.address).map_err(|fault| {
            let address = self.address.clone();
            let (reason, refused) = match fault {
                Fault::AnswersAs(other) => return Refused::ServiceIsElsewhere(other),
                Fault::NoAnswer(reason) => (reason, Refused::NothingThere(address)),
                Fault::NoService(reason) | Fault::Untrusted(reason) | Fault::DeadCode(reason) => {
                    (reason, Refused::NoServiceThere(address))
                }
            };
            tracing::warn!("No sign-in service was connected: {reason}");
            refused
        })
    }

    /// Whether one of `words` says that the person used a passkey, or a
    /// password and a second step. One nobody listed says nothing (ASVS 6.8.4).
    pub(super) fn is_strong(&self, words: &[String]) -> bool {
        words.iter().any(|word| self.strong_words.contains(word))
    }

    fn is_only_way_in_of(&self, person: &Person) -> bool {
        person.tie_with(Some(self)).is_some() && person.password_fingerprint().is_none()
    }

    fn as_last_run(&self) -> Result<LastRun, String> {
        Ok(LastRun {
            name: self.name.clone(),
            address: self.address.clone(),
            client_id: self.client_id.clone(),
            secret_fingerprint: fingerprint::of_password(self.client_secret.as_str())?,
            strong_words: self.strong_words.clone(),
            direct: self.direct,
        })
    }

    fn is_same_as(&self, last: &LastRun) -> bool {
        self.name == last.name
            && self.address == last.address
            && self.client_id == last.client_id
            && self.strong_words == last.strong_words
            && self.direct == last.direct
            && fingerprint::password_matches(
                self.client_secret.as_str(),
                Some(&last.secret_fingerprint),
            )
    }
}

impl PeopleAccess {
    /// The name on the "Sign in with ..." button, and whether the web app goes
    /// there without showing it.
    pub fn offered_service(&self) -> Option<(String, bool)> {
        let on_file = self.on_file();
        let service = on_file.records.as_ref()?.service.as_ref()?;
        Some((service.name.clone(), service.direct))
    }

    /// Send people `straight` to the service, or show them the sign-in page
    /// first. An admin does it in the web app and no agent does. `proof` is as
    /// in [`Self::prove`].
    pub async fn go_straight(
        &self,
        actor: &Actor,
        straight: bool,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        {
            let mut on_file = self.on_file();
            let records = on_file.records.as_mut().ok_or(Refused::Damaged)?;
            records.admin_behind(&by, self.inner.clock.now())?;
            records.has_a_service_to_change()?;
        }
        self.prove(actor, proof, caller.address).await?;
        let from = caller.came_from();
        self.off_the_async_threads(move |people| {
            people.change(Unsaved::Undone, |records| {
                let now = people.inner.clock.now();
                records.admin_behind(&by, now)?;
                records.proved_by(&by, now)?;
                let service = records.has_a_service_to_change()?;
                if service.direct == straight {
                    return Ok(Vec::new());
                }
                service.direct = straight;
                let name = Some(service.name.clone());
                Ok(vec![Entry {
                    service: name,
                    ..by.entry(Action::ServiceChanged, &from, now)
                }])
            })?;
            people.remember_service();
            Ok(())
        })
        .await?
    }

    /// Connect a service. An admin does it in the web app and no agent does.
    /// `proof` is as in [`Self::prove`].
    pub async fn connect_service(
        &self,
        actor: &Actor,
        given: NewService,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        {
            let on_file = self.on_file();
            let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
            records.admin_behind(&by, self.inner.clock.now())?;
            records.takes_a_service()?;
        }
        let service = SignInService::accept(given).map_err(Refused::from)?;
        // Before this server asks any address anything.
        self.prove(actor, proof, caller.address).await?;
        let from = caller.came_from();
        self.off_the_async_threads(move |people| {
            let provider = service.found()?;
            people.change(Unsaved::Undone, |records| {
                let now = people.inner.clock.now();
                records.admin_behind(&by, now)?;
                records.proved_by(&by, now)?;
                records.takes_a_service()?;
                let entry = Entry {
                    service: Some(service.name.clone()),
                    ..by.entry(Action::ServiceConnected, &from, now)
                };
                records.service = Some(service.clone());
                Ok(vec![entry])
            })?;
            people.keep_provider(&service.address, provider);
            people.remember_service();
            Ok(())
        })
        .await?
    }

    /// Change the service to what `given` says, with the secret it has when that
    /// is empty and the address stays. Another address is another service: its
    /// ties wait, and the sign-ins made through the one before end when `old`
    /// says so, but for the one the admin works in. An admin does it in the web app
    /// and no agent does. `proof` is as in [`Self::prove`].
    pub async fn change_service(
        &self,
        actor: &Actor,
        mut given: NewService,
        old: OldService,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let before = self.service_to_change(actor, &old, Some(&given.address))?;
        let stays = plain_address(&given.address) == before.address;
        if stays && given.client_secret.trim().is_empty() {
            given.client_secret = before.client_secret.as_str().to_string();
        }
        let service = SignInService::accept(given).map_err(Refused::from)?;
        if !stays {
            self.can_let_go_of(actor)?;
        }
        self.prove(actor, proof, caller.address).await?;
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let provider = if stays { None } else { Some(service.found()?) };
            let address = service.address.clone();
            people.replace_service(&actor, &before, Some(service), old.sign_out, &caller)?;
            if let Some(provider) = provider {
                people.keep_provider(&address, provider);
            }
            Ok(())
        })
        .await?
    }

    /// Go without a service. Its ties wait in case it comes back. `old` and the
    /// rest are as in [`Self::change_service`].
    pub async fn disconnect_service(
        &self,
        actor: &Actor,
        old: OldService,
        proof: Option<String>,
        caller: Caller,
    ) -> Result<(), Refused> {
        let before = self.service_to_change(actor, &old, None)?;
        self.can_let_go_of(actor)?;
        self.prove(actor, proof, caller.address).await?;
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            people.replace_service(&actor, &before, None, old.sign_out, &caller)
        })
        .await?
    }

    /// The service of now, before anything is asked of an admin who may not
    /// change it, or who saw another one. One that is at the `next` address
    /// already is fine: the answer of a first try can get lost. The change
    /// itself asks again.
    fn service_to_change(
        &self,
        actor: &Actor,
        old: &OldService,
        next: Option<&str>,
    ) -> Result<SignInService, Refused> {
        let mut on_file = self.on_file();
        let records = on_file.records.as_mut().ok_or(Refused::Damaged)?;
        records.admin_behind(&actor.into(), self.inner.clock.now())?;
        let service = records.has_a_service_to_change()?.clone();
        let is_there = |address: &str| plain_address(address) == service.address;
        let seen = old.address.as_deref();
        if seen.is_none_or(is_there) || next.is_some_and(is_there) {
            Ok(service)
        } else {
            Err(Refused::ServiceChangedMeanwhile)
        }
    }

    /// The same for one who would lose their own last way in.
    fn can_let_go_of(&self, actor: &Actor) -> Result<(), Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        records.lets_go_of_the_service(actor)
    }

    /// Put `new` in the place of the service, which was `seen` when the admin
    /// asked, with what that does to the sign-ins.
    fn replace_service(
        &self,
        actor: &Actor,
        seen: &SignInService,
        new: Option<SignInService>,
        sign_out: bool,
        caller: &Caller,
    ) -> Result<(), Refused> {
        let by = Doer::from(actor);
        self.change(Unsaved::Undone, |records| {
            let now = self.inner.clock.now();
            let from = caller.came_from();
            let act = Act {
                by: &by,
                from: &from,
                now,
            };
            records.admin_behind(&by, now)?;
            records.proved_by(&by, now)?;
            let before = records.has_a_service_to_change()?.clone();
            if before != *seen {
                return Err(Refused::ServiceChangedMeanwhile);
            }
            let address = new.as_ref().map(|new| new.address.clone());
            let moves = address.as_ref() != Some(&before.address);
            // Whether people go straight there is asked for each service.
            let new = new.map(|new| SignInService {
                direct: before.direct && !moves,
                ..new
            });
            if new.as_ref() == Some(&before) {
                return Ok(Vec::new());
            }
            let (action, name) = match &new {
                Some(new) => (Action::ServiceChanged, new.name.clone()),
                None => (Action::ServiceDisconnected, before.name),
            };
            if moves {
                records.lets_go_of_the_service(actor)?;
            }
            records.service = new;
            let mut entries = vec![Entry {
                service: Some(name),
                ..act.own_entry(action)
            }];
            if moves && sign_out {
                let ended = records.end_those(|each| {
                    each.fingerprint != actor.sign_in()
                        && came_through_another(each, address.as_deref())
                });
                entries.extend(ended.into_iter().map(|(person, signed_out)| {
                    let own = person.person_id == actor.person().id;
                    let entry = act.own_entry(if own {
                        Action::SignInsEnded
                    } else {
                        Action::PersonSignedOut
                    });
                    Entry {
                        person: (!own).then_some(person),
                        signed_out,
                        ..entry
                    }
                }));
            }
            Ok(entries)
        })?;
        self.remember_service();
        Ok(())
    }

    /// Go by the service in the environment, or else by the one on file, and do
    /// what a change in the web app would when it is another than at the last
    /// start (ADR-58 decision 17).
    pub fn begin_with_service(&self, in_the_environment: Option<SignInService>) {
        let Some(store) = &self.inner.instance_state else {
            return;
        };
        let (service, nobody) = {
            let on_file = self.on_file();
            let Some(records) = &on_file.records else {
                return;
            };
            let service = in_the_environment.or_else(|| records.service.clone());
            (service, records.people.is_empty())
        };
        // `None` when no start looked before.
        let last = store.section::<Option<LastRun>>(SECTION);
        let same = match (&last, &service) {
            (Some(Some(last)), Some(service)) => service.is_same_as(last),
            (Some(None), None) => true,
            // Nobody can have come in through another.
            (None, _) => nobody,
            _ => false,
        };
        let changed = self.change(Unsaved::Kept, |records| {
            records.service.clone_from(&service);
            if same {
                return Ok(Vec::new());
            }
            let now = self.inner.clock.now();
            Ok(records.meet_another_service(last.as_ref().map(Option::as_ref), now))
        });
        if let Err(refused) = changed {
            // The next start finds the same change and tries again.
            tracing::error!(?refused, "Could not record a change of the sign-in service");
            return;
        }
        if !same || last.is_none() {
            self.remember_service();
        }
    }

    /// Keep the service of now for the next start to compare with.
    fn remember_service(&self) {
        let Some(store) = &self.inner.instance_state else {
            return;
        };
        // Two changes at once are remembered in the order they were made.
        let _changing = self.changing();
        let on_file = self.on_file();
        let service = (on_file.records.as_ref()).and_then(|records| records.service.clone());
        drop(on_file);
        let written = service
            .as_ref()
            .map(SignInService::as_last_run)
            .transpose()
            .and_then(|last| store.write_section(SECTION, &last));
        if let Err(error) = written {
            tracing::warn!("Could not remember the sign-in service: {error}");
        }
    }
}

impl Records {
    /// Whether an admin can connect a service here.
    fn takes_a_service(&self) -> Result<(), Refused> {
        match &self.service {
            None => Ok(()),
            Some(service) if service.set_on_server => Err(Refused::ServiceSetOnServer),
            Some(service) => Err(Refused::HasAService(service.name.clone())),
        }
    }

    /// The service, where the web app can change it.
    fn has_a_service_to_change(&mut self) -> Result<&mut SignInService, Refused> {
        match &mut self.service {
            None => Err(Refused::NoService),
            Some(service) if service.set_on_server => Err(Refused::ServiceSetOnServer),
            Some(service) => Ok(service),
        }
    }

    /// Nobody takes their own last way in away (ADR-58 decision 14), also not
    /// with the service it goes through.
    fn lets_go_of_the_service(&self, actor: &Actor) -> Result<(), Refused> {
        let person = self.person(&actor.person().id);
        match (&self.service, person) {
            (Some(service), Some(person)) if service.is_only_way_in_of(person) => {
                Err(Refused::ServiceIsOnlyWayIn(service.name.clone()))
            }
            _ => Ok(()),
        }
    }

    /// The entries of a start that found [`Records::service`] changed since
    /// `last`. Another address is another service: the sign-ins made through the
    /// one before end, and its ties wait. Without a `last`, as after a trip back
    /// to 2.x, a service somebody here is tied to is not a new one.
    fn meet_another_service(
        &mut self,
        last: Option<Option<&LastRun>>,
        now: SystemTime,
    ) -> Vec<Entry> {
        let entry = |action| {
            Entry::new(
                action,
                EntryActor::SERVER,
                ON_THE_SERVER,
                &CameFrom::default(),
                now,
            )
        };
        let change = match (&self.service, last) {
            // The one on file was recorded when an admin connected it.
            (Some(service), None) if !service.set_on_server || self.is_tied_to(service) => None,
            (Some(service), None | Some(None)) => Some((Action::ServiceConnected, &service.name)),
            (Some(service), Some(Some(_))) => Some((Action::ServiceChanged, &service.name)),
            (None, Some(Some(last))) => Some((Action::ServiceDisconnected, &last.name)),
            (None, None) => None,
            (None, Some(None)) => return Vec::new(),
        };
        let mut entries: Vec<Entry> = change
            .map(|(action, name)| Entry {
                service: Some(name.clone()),
                ..entry(action)
            })
            .into_iter()
            .collect();
        let here = self.service.as_ref().map(|service| service.address.clone());
        let ended = self.end_those(|each| came_through_another(each, here.as_deref()));
        for (person, signed_out) in ended {
            entries.push(Entry {
                person: Some(person),
                signed_out,
                ..entry(Action::PersonSignedOut)
            });
        }
        entries
    }

    fn is_tied_to(&self, service: &SignInService) -> bool {
        let mut here = self.people.iter().filter(|person| person.is_here());
        here.any(|person| person.tie_with(Some(service)).is_some())
    }

    /// End the sign-ins `ends` picks, and say whose they were.
    pub(super) fn end_those(
        &mut self,
        ends: impl Fn(&SignIn) -> bool,
    ) -> Vec<(EntryPerson, Vec<SignedOut>)> {
        let everyone: Vec<PersonRef> = self.people.iter().map(person_ref).collect();
        let ended = everyone.into_iter().map(|person| {
            let devices = self.sign_out(&person.id, &ends);
            ((&person).into(), devices)
        });
        ended.filter(|(_, devices)| !devices.is_empty()).collect()
    }

    /// The service for the Security page.
    pub(super) fn service_report(&self) -> Option<ServiceReport> {
        let service = self.service.as_ref()?;
        let tied = |person: &&Person| person.is_here() && person.tie_with(Some(service)).is_some();
        let locked_out = |person: &&Person| person.is_here() && service.is_only_way_in_of(person);
        Some(ServiceReport {
            name: service.name.clone(),
            address: service.address.clone(),
            client_id: service.client_id.clone(),
            strong_words: service.strong_words.clone(),
            direct: service.direct,
            set_on_server: service.set_on_server,
            people: self.people.iter().filter(tied).count(),
            only_way_in: (self.people.iter())
                .filter(locked_out)
                .map(|person| person.sign_in_name.clone())
                .collect(),
        })
    }
}
