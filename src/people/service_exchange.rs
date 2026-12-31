//! What Hatchdoor and the outside sign-in service say to each other: the code
//! flow of OpenID Connect Core 1.0, with PKCE (RFC 7636).
//!
//! The browser carries a one-time code from the service and nothing else. The
//! server changes that code for a signed statement of whose account it is, and
//! checks the statement itself. `ring` and `ureq` are here for other work
//! already. The usual library cannot read the service's sign-out message, so a
//! check of our own is needed for that anyway.
//!
//! Everything here waits for the network, so it runs off the async threads.

use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::digest;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::fingerprint;
use super::sign_in_service::SignInService;

/// Someone is looking at a page that waits for this.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Far above any of these answers.
const ANSWER_LIMIT_BYTES: u64 = 1024 * 1024;
/// How far the clocks of the two servers may be apart.
const CLOCKS_APART: Duration = Duration::from_secs(60);
/// The most an account's permanent identifier may have (OpenID Connect Core,
/// section 2).
const ACCOUNT_MAX_BYTES: usize = 255;
/// The longest account name shown.
const LABEL_MAX_CHARS: usize = 100;

/// What is asked of the service. `profile` is there for the account name; the
/// rest it brings is not read.
const SCOPE: &str = "openid profile";

/// Why the service gave nothing to go by. The text is for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing answered.
    NoAnswer(String),
    /// Something did, and not the way such a service does.
    NoService(String),
    /// It says that its address is this other one.
    AnswersAs(String),
    /// It answered, with something that does not hold.
    Untrusted(String),
    /// It no longer takes the one-time code the browser came back with.
    DeadCode(String),
}

/// Whether Hatchdoor talks to `address`: over HTTPS alone, because the
/// connection secret goes there. The stand-in of the tests has no certificate.
pub fn is_allowed(address: &str) -> bool {
    let scheme = address.get(..8).unwrap_or_default();
    scheme.eq_ignore_ascii_case("https://")
        || (cfg!(test) && address.starts_with("http://127.0.0.1:"))
}

/// What the service publishes about itself.
#[derive(Clone, Debug, Deserialize)]
pub struct Provider {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    prompt_values_supported: Vec<String>,
}

/// One trip of a browser to the service and back. The browser keeps it in a
/// cookie that no script reads, so the server remembers nothing about somebody
/// who left to sign in and never came back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trip {
    /// Random. The three values that hold the trip together come from it.
    seed: String,
    /// Where the service sends the browser back to. It has to be told the same
    /// address twice.
    callback: String,
    pub purpose: Purpose,
}

/// What a trip is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    SignIn {
        /// "Keep me signed in on this device".
        keep: bool,
    },
    /// What the server remembers for as long as the trip lasts.
    Errand,
}

impl Trip {
    pub fn new(callback: String, purpose: Purpose) -> Result<Self, String> {
        Ok(Self {
            seed: fingerprint::new_code()?,
            callback,
            purpose,
        })
    }

    /// What the server knows the trip by. It opens nothing.
    pub fn mark(&self) -> String {
        self.part("mark")
    }

    fn part(&self, what: &str) -> String {
        fingerprint::of_code(&format!("{what} {}", self.seed))
    }

    /// Whether `state` came back from this trip.
    pub fn has_state(&self, state: &str) -> bool {
        state == self.part("state")
    }

    pub fn is_over_plain_http(&self) -> bool {
        self.callback.starts_with("http://")
    }

    pub fn as_cookie(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default())
    }

    pub fn from_cookie(value: &str) -> Option<Self> {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(value).ok()?).ok()
    }
}

/// Whose account it is, as the service states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The permanent identifier.
    pub id: String,
    /// The account name, or `None` when it is hidden there.
    pub label: Option<String>,
    /// How the person signed in, in the words of the service.
    pub words: Vec<String>,
    /// The service's code for this sign-in, which its sign-out message names.
    pub session: Option<String>,
    /// When the service made its statement, in seconds by its own clock, or 0.
    pub issued_at: u64,
    /// When the person last gave their passkey or password there, as far as the
    /// service says.
    signed_in_at: Option<SystemTime>,
}

impl Account {
    /// Whether the person signed in there between `left_at`, when their trip
    /// began, and `now`. Somebody who changed the address their browser went to
    /// can come back without, and so can one whose service did not listen.
    pub fn is_signed_in_since(&self, left_at: SystemTime, now: SystemTime) -> bool {
        self.signed_in_at
            .is_some_and(|at| at + CLOCKS_APART >= left_at && at <= now + CLOCKS_APART)
    }
}

/// Whom a sign-out message of the service is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignOutThere {
    /// Of the message.
    pub id: String,
    /// When the message runs out.
    pub ends_at: SystemTime,
    /// When the service made it, as in [`Account::issued_at`].
    issued_at: u64,
    account: Option<String>,
    session: Option<String>,
}

impl SignOutThere {
    /// Whether it is about the sign-in as `account` that the service knows as
    /// `session` and vouched for at `issued_at`. One that names no sign-in is
    /// about all that the account had until then. One that names a sign-in is
    /// about no sign-in without a code: Pocket ID gives none to somebody who
    /// does not stay signed in there, and signing out somewhere else is not
    /// about them.
    pub fn names(&self, account: &str, session: Option<&str>, issued_at: u64) -> bool {
        match &self.session {
            Some(ended) => session == Some(ended),
            None => self.account.as_deref() == Some(account) && issued_at <= self.issued_at,
        }
    }
}

/// What the service is asked to do beside signing somebody in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asking {
    Nothing,
    /// To let the person pick another account than the one they are signed in
    /// to there.
    AnotherAccount,
    /// To have them sign in again although they are signed in, and to say when
    /// that was (OpenID Connect Core, 3.1.2.1).
    FreshSignIn,
}

impl Provider {
    /// Ask the service at `address` about itself.
    pub fn discover(address: &str) -> Result<Self, Fault> {
        let base = address.trim_end_matches('/');
        let url = format!("{base}/.well-known/openid-configuration");
        let provider: Self = read_json(&url, agent().get(&url).call())?;
        if provider.issuer.trim_end_matches('/') != base {
            return Err(Fault::AnswersAs(shown(&provider.issuer)));
        }
        let endpoints = [
            &provider.authorization_endpoint,
            &provider.token_endpoint,
            &provider.jwks_uri,
        ];
        let endpoints = endpoints.into_iter().chain(&provider.userinfo_endpoint);
        for endpoint in endpoints {
            if !is_allowed(endpoint) {
                return Err(Fault::Untrusted(format!(
                    "it names an address that does not start with https://: {}",
                    shown(endpoint)
                )));
            }
        }
        Ok(provider)
    }

    /// Where the browser goes to sign in.
    pub fn sign_in_address(&self, client_id: &str, trip: &Trip, asking: Asking) -> String {
        let verifier = trip.part("verifier");
        let challenge = digest::digest(&digest::SHA256, verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(challenge);
        let (state, nonce) = (trip.part("state"), trip.part("nonce"));
        let mut asked = vec![
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", &trip.callback),
            ("scope", SCOPE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        match asking {
            Asking::Nothing => {}
            Asking::AnotherAccount => {
                let mut known = self.prompt_values_supported.iter();
                let picks = known.any(|value| value == "select_account");
                asked.push(("prompt", if picks { "select_account" } else { "login" }));
            }
            // The second is what makes a service tell the time of it.
            Asking::FreshSignIn => asked.extend([("prompt", "login"), ("max_age", "0")]),
        }
        let asked: Vec<String> = asked
            .into_iter()
            .map(|(name, value)| format!("{name}={}", encoded(value)))
            .collect();
        let endpoint = &self.authorization_endpoint;
        let joint = if endpoint.contains('?') { '&' } else { '?' };
        format!("{endpoint}{joint}{}", asked.join("&"))
    }

    /// Change the one-time `code` a browser came back with for whose account it
    /// is.
    pub fn account_behind(
        &self,
        code: &str,
        service: &SignInService,
        trip: &Trip,
        now: SystemTime,
    ) -> Result<Account, Fault> {
        #[derive(Deserialize)]
        struct Tokens {
            id_token: String,
            #[serde(default)]
            access_token: Option<String>,
        }
        let verifier = trip.part("verifier");
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &trip.callback),
            ("code_verifier", &verifier),
        ];
        let mut request = agent().post(&self.token_endpoint);
        let methods = self.token_endpoint_auth_methods_supported.as_ref();
        let in_header =
            methods.is_none_or(|each| each.iter().any(|one| one == "client_secret_basic"));
        if in_header {
            let pair = format!(
                "{}:{}",
                encoded(&service.client_id),
                encoded(service.client_secret.as_str())
            );
            let header = format!("Basic {}", STANDARD.encode(pair));
            request = request.header("Authorization", header);
        } else {
            form.push(("client_id", &service.client_id));
            form.push(("client_secret", service.client_secret.as_str()));
        }
        let tokens: Tokens =
            read_json(&self.token_endpoint, request.send_form(form)).map_err(|fault| {
                // Used, too old or made up (RFC 6749, 5.2).
                match fault {
                    Fault::NoService(said) if said.contains(" invalid_grant") => {
                        Fault::DeadCode(said)
                    }
                    fault => fault,
                }
            })?;
        let keys = self.keys()?;
        let claims: Claims = signed_by(&keys, &tokens.id_token).map_err(Fault::Untrusted)?;
        claims
            .hold(&self.issuer, &service.client_id, &trip.part("nonce"), now)
            .map_err(Fault::Untrusted)?;
        let name = match &claims.preferred_username {
            Some(name) => Some(name.clone()),
            // Some services give it only here, Authelia among them.
            None => self.account_name(tokens.access_token.as_deref(), &claims.sub),
        };
        let clean = |name: String| crate::instance_state::clean_line(&name, LABEL_MAX_CHARS);
        Ok(Account {
            words: claims.words(),
            signed_in_at: claims.signed_in_at(),
            id: claims.sub,
            label: name.and_then(clean),
            session: claims.sid,
            issued_at: claims.iat as u64,
        })
    }

    /// The keys the service signs with.
    pub fn keys(&self) -> Result<Keys, Fault> {
        read_json(&self.jwks_uri, agent().get(&self.jwks_uri).call())
    }

    /// Whom the sign-out message `text` is about, once it holds: signed with one
    /// of `keys`, by this service, for this Hatchdoor and still good
    /// (OpenID Connect Back-Channel Logout, 2.6). The error says what is wrong.
    pub fn sign_out_in(
        &self,
        text: &str,
        keys: &Keys,
        client_id: &str,
        now: SystemTime,
    ) -> Result<SignOutThere, String> {
        let claims: SignOutClaims = signed_by(keys, text)?;
        claims.hold(&self.issuer, client_id, now)
    }

    /// Only a label, so a failure costs nothing but that.
    fn account_name(&self, access_token: Option<&str>, account: &str) -> Option<String> {
        #[derive(Deserialize)]
        struct UserInfo {
            sub: String,
            #[serde(default)]
            preferred_username: Option<String>,
        }
        let url = self.userinfo_endpoint.as_ref()?;
        let bearer = format!("Bearer {}", access_token?);
        let answer = agent().get(url).header("Authorization", bearer).call();
        let info: UserInfo = read_json(url, answer)
            .inspect_err(|fault| {
                tracing::warn!(?fault, "The sign-in service gave no account name");
            })
            .ok()?;
        // Said of somebody else, it is no answer (OpenID Connect Core, 5.3.4).
        (info.sub == account).then_some(info.preferred_username?)
    }
}

/// Ask the address for what a service publishes, for the test of every client
/// of the outside world.
#[cfg(test)]
pub(crate) fn reach_a_sign_in_service(address: &str) -> Result<(), String> {
    let asked = Provider::discover(address);
    asked.map(|_| ()).map_err(|fault| format!("{fault:?}"))
}

/// What a service wrote, for a line of the log or a message.
fn shown(text: &str) -> String {
    crate::instance_state::clean_line(text, 300).unwrap_or_default()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        // A redirect could lead the secret somewhere else.
        .max_redirects(0)
        .user_agent(concat!("Hatchdoor/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn read_json<T: DeserializeOwned>(
    url: &str,
    answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T, Fault> {
    // The service publishes most of these addresses itself.
    let url = shown(url);
    let mut answer = answer.map_err(|error| Fault::NoAnswer(format!("{url}: {error}")))?;
    let status = answer.status().as_u16();
    let body = answer
        .body_mut()
        .with_config()
        .limit(ANSWER_LIMIT_BYTES)
        .read_to_vec()
        .map_err(|error| Fault::NoAnswer(format!("{url}: {error}")))?;
    if status != 200 {
        // The two fields of an OAuth refusal say what to repair, and hold no
        // secret (RFC 6749, 5.2). Nothing else of the answer goes to the log.
        let said: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let said = ["error", "error_description"].map(|key| said[key].as_str().unwrap_or(""));
        return Err(Fault::NoService(format!(
            "{url} answered HTTP {status} {}",
            shown(&said.join(" "))
        )));
    }
    // Its place alone: a token can be in the text.
    serde_json::from_slice(&body).map_err(|error| {
        Fault::NoService(format!(
            "{url} answered something else than expected, at line {}, column {}",
            error.line(),
            error.column()
        ))
    })
}

/// Everything outside the unreserved set of RFC 3986, for an address and for
/// the header with the secret.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(String),
    More(Vec<String>),
}

impl OneOrMore {
    fn has(&self, wanted: &str) -> bool {
        match self {
            Self::One(one) => one == wanted,
            Self::More(more) => more.iter().any(|one| one == wanted),
        }
    }
}

/// What an ID token says (OpenID Connect Core, section 2). An email address or
/// a picture that comes along all the same is not even read.
#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: OneOrMore,
    #[serde(default)]
    iat: f64,
    exp: f64,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    /// In any shape: what is no list of words is no word.
    #[serde(default)]
    amr: serde_json::Value,
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    preferred_username: Option<String>,
    /// In any shape: what is no number is no moment.
    #[serde(default)]
    auth_time: serde_json::Value,
}

impl Claims {
    fn signed_in_at(&self) -> Option<SystemTime> {
        let since = Duration::try_from_secs_f64(self.auth_time.as_f64()?).ok()?;
        SystemTime::UNIX_EPOCH.checked_add(since)
    }

    fn words(&self) -> Vec<String> {
        let list = self.amr.as_array().map(Vec::as_slice);
        let list = list.unwrap_or(std::slice::from_ref(&self.amr));
        list.iter()
            .filter_map(|word| word.as_str().map(str::to_string))
            .collect()
    }

    /// Whether the statement is by this service, for this Hatchdoor, about this
    /// trip and still good (OpenID Connect Core, 3.1.3.7).
    fn hold(
        &self,
        issuer: &str,
        client_id: &str,
        nonce: &str,
        now: SystemTime,
    ) -> Result<(), String> {
        let wrong = if self.iss != issuer {
            "it is from another service"
        } else if !self.aud.has(client_id) || self.azp.as_ref().is_some_and(|azp| azp != client_id)
        {
            "it is for another app"
        } else if self.nonce.as_deref() != Some(nonce) {
            "it is about another sign-in"
        } else if good_until(self.exp).is_none_or(|end| now >= end) {
            RUN_OUT
        } else if self.sub.is_empty() || self.sub.len() > ACCOUNT_MAX_BYTES {
            "it names no account"
        } else {
            return Ok(());
        };
        Err(wrong.to_string())
    }
}

const RUN_OUT: &str = "it has run out; are the clocks of both servers right?";

/// The end of a token whose `exp` is this.
fn good_until(exp: f64) -> Option<SystemTime> {
    let since = Duration::try_from_secs_f64(exp).ok()?;
    SystemTime::UNIX_EPOCH
        .checked_add(since)?
        .checked_add(CLOCKS_APART)
}

/// What a token has under `events` when it is a sign-out message.
const SIGN_OUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// What a sign-out message says (OpenID Connect Back-Channel Logout, 2.4).
#[derive(Deserialize)]
struct SignOutClaims {
    iss: String,
    aud: OneOrMore,
    iat: f64,
    exp: f64,
    jti: String,
    #[serde(default)]
    events: serde_json::Value,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    sid: Option<String>,
    /// Only the statement at the end of a sign-in has one.
    #[serde(default)]
    nonce: Option<serde_json::Value>,
}

impl SignOutClaims {
    fn hold(self, issuer: &str, client_id: &str, now: SystemTime) -> Result<SignOutThere, String> {
        let named = |name: Option<String>| name.filter(|name| !name.is_empty());
        let (account, session) = (named(self.sub), named(self.sid));
        let ends_at = good_until(self.exp).filter(|end| now < *end);
        let wrong = if self.iss != issuer {
            "it is from another service"
        } else if !self.aud.has(client_id) {
            "it is for another app"
        } else if !self.events[SIGN_OUT_EVENT].is_object() || self.nonce.is_some() {
            "it is no sign-out message"
        } else if account.is_none() && session.is_none() {
            "it names nobody"
        } else if let Some(ends_at) = ends_at {
            return Ok(SignOutThere {
                id: self.jti,
                ends_at,
                issued_at: self.iat as u64,
                account,
                session,
            });
        } else {
            RUN_OUT
        };
        Err(wrong.to_string())
    }
}

/// The public keys of the service (RFC 7517).
#[derive(Deserialize)]
pub struct Keys {
    keys: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct PublicKey {
    kty: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default, rename = "use")]
    used_for: Option<String>,
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
}

/// What the token `text` says, once one of `keys` proves that the service
/// signed it (RFC 7515).
fn signed_by<T: DeserializeOwned>(keys: &Keys, text: &str) -> Result<T, String> {
    #[derive(Deserialize)]
    struct Header {
        alg: String,
        #[serde(default)]
        kid: Option<String>,
        /// Something the reader has to understand, and this one does not.
        #[serde(default)]
        crit: Option<serde_json::Value>,
    }
    let no_token = || "it is no signed token".to_string();
    let (signed, seal) = text.rsplit_once('.').ok_or_else(no_token)?;
    let (header, claims) = signed.split_once('.').ok_or_else(no_token)?;
    let decoded = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| no_token());
    let header: Header = serde_json::from_slice(&decoded(header)?).map_err(|_| no_token())?;
    if header.crit.is_some() {
        return Err("its signature needs something Hatchdoor does not know".to_string());
    }
    let seal = decoded(seal)?;
    let fits = |key: &PublicKey| {
        key.used_for.as_deref() != Some("enc")
            && (header.kid.is_none() || key.kid.is_none() || key.kid == header.kid)
            && key.sealed(&header.alg, signed.as_bytes(), &seal)
    };
    // One of a kind this does not read is no reason to refuse the others.
    let mut readable = keys
        .keys
        .iter()
        .filter_map(|key| PublicKey::deserialize(key).ok());
    if !readable.any(|key| fits(&key)) {
        let alg = crate::instance_state::clean_line(&header.alg, 20).unwrap_or_default();
        return Err(format!(
            "none of the service's public keys made its signature ({alg})"
        ));
    }
    serde_json::from_slice(&decoded(claims)?)
        .map_err(|error| format!("a part of it is missing or no text: {error}"))
}

impl PublicKey {
    /// Whether this key made `seal` under `signed`. No for an algorithm with a
    /// shared secret, and for one with none.
    fn sealed(&self, alg: &str, signed: &[u8], seal: &[u8]) -> bool {
        let number = |part: &Option<String>| URL_SAFE_NO_PAD.decode(part.as_deref()?).ok();
        let on = |curve: &str| self.crv.as_deref() == Some(curve);
        let rsa: Option<&signature::RsaParameters> = match alg {
            "RS256" => Some(&signature::RSA_PKCS1_2048_8192_SHA256),
            "RS384" => Some(&signature::RSA_PKCS1_2048_8192_SHA384),
            "RS512" => Some(&signature::RSA_PKCS1_2048_8192_SHA512),
            "PS256" => Some(&signature::RSA_PSS_2048_8192_SHA256),
            "PS384" => Some(&signature::RSA_PSS_2048_8192_SHA384),
            "PS512" => Some(&signature::RSA_PSS_2048_8192_SHA512),
            _ => None,
        };
        if let Some(parameters) = rsa {
            let (Some(n), Some(e)) = (number(&self.n), number(&self.e)) else {
                return false;
            };
            // `ring` wants the number alone, and some services pad it.
            let n: Vec<u8> = n.into_iter().skip_while(|byte| *byte == 0).collect();
            let key = RsaPublicKeyComponents { n, e };
            return self.kty == "RSA" && key.verify(parameters, signed, seal).is_ok();
        }
        let (algorithm, point): (&dyn signature::VerificationAlgorithm, _) = match alg {
            "ES256" if self.kty == "EC" && on("P-256") => {
                (&signature::ECDSA_P256_SHA256_FIXED, self.point(32))
            }
            "ES384" if self.kty == "EC" && on("P-384") => {
                (&signature::ECDSA_P384_SHA384_FIXED, self.point(48))
            }
            "EdDSA" if self.kty == "OKP" && on("Ed25519") => (&signature::ED25519, number(&self.x)),
            _ => return false,
        };
        point.is_some_and(|point| {
            let key = UnparsedPublicKey::new(algorithm, point);
            key.verify(signed, seal).is_ok()
        })
    }

    /// Both halves of a point, each `size` long, the way `ring` reads one.
    fn point(&self, size: usize) -> Option<Vec<u8>> {
        let mut point = vec![4];
        for half in [&self.x, &self.y] {
            let half = URL_SAFE_NO_PAD.decode(half.as_deref()?).ok()?;
            if half.len() != size {
                return None;
            }
            point.extend(half);
        }
        Some(point)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::stand_in_service::{published_keys, token};
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair};
    use serde_json::{Value, json};
    use std::time::Duration;

    const NOW: Duration = Duration::from_secs(1_800_000_000);

    /// The service names its own addresses, and the log has one line for each
    /// thing that went wrong.
    #[test]
    fn an_address_of_the_service_writes_no_line_of_its_own() {
        let answer = Err(ureq::Error::ConnectionFailed);
        let fault = read_json::<Value>("https://id.example.org/\nINFO forged", answer);
        let Err(Fault::NoAnswer(said)) = fault else {
            panic!("{fault:?}");
        };
        assert!(!said.contains('\n'), "{said}");
        assert!(said.contains("id.example.org"), "{said}");
    }

    fn claims() -> Value {
        json!({
            "iss": "https://id.example.org", "sub": "account-1", "aud": "hatchdoor",
            "exp": NOW.as_secs() + 60, "nonce": "this trip",
        })
    }

    fn with(key: &str, value: Value) -> Value {
        let mut claims = claims();
        claims[key] = value;
        claims
    }

    fn keys(published: Value) -> Keys {
        serde_json::from_value(published).expect("keys")
    }

    /// What reading `text` comes to, with the keys of the stand-in.
    fn read(text: &str) -> Result<String, String> {
        read_with(&keys(published_keys()), text)
    }

    fn read_with(keys: &Keys, text: &str) -> Result<String, String> {
        let claims: Claims = signed_by(keys, text)?;
        let now = SystemTime::UNIX_EPOCH + NOW;
        claims.hold("https://id.example.org", "hatchdoor", "this trip", now)?;
        Ok(claims.sub)
    }

    #[test]
    fn a_token_holds_only_from_this_service_for_this_app_and_trip_and_in_time() {
        assert_eq!(read(&token(&claims(), true)), Ok("account-1".to_string()));
        let two = with("aud", json!(["other", "hatchdoor"]));
        assert!(read(&token(&two, true)).is_ok());
        // Two clocks are never quite the same.
        let just_out = with("exp", json!(NOW.as_secs() - 30));
        assert!(read(&token(&just_out, true)).is_ok());

        for (changed, told) in [
            (
                with("iss", json!("https://id.example.com")),
                "another service",
            ),
            (with("aud", json!("other")), "another app"),
            (with("aud", json!([])), "another app"),
            (with("azp", json!("other")), "another app"),
            (with("nonce", json!("another trip")), "another sign-in"),
            (with("nonce", Value::Null), "another sign-in"),
            (with("exp", json!(NOW.as_secs() - 3600)), "run out"),
            (with("sub", json!("")), "no account"),
        ] {
            let wrong = read(&token(&changed, true)).expect_err(told);
            assert!(wrong.contains(told), "{wrong}");
        }
        let mut endless = claims();
        endless.as_object_mut().expect("claims").remove("exp");
        assert!(read(&token(&endless, true)).is_err());
    }

    #[test]
    fn a_sign_out_message_holds_only_from_this_service_for_this_app_and_in_time() {
        let event = "http://schemas.openid.net/event/backchannel-logout";
        let message = json!({
            "iss": "https://id.example.org", "aud": ["hatchdoor"], "jti": "one",
            "iat": NOW.as_secs(), "exp": NOW.as_secs() + 120,
            "sub": "account-1", "sid": "phone", "events": {event: {}},
        });
        let with = |key: &str, value: Value| {
            let mut message = message.clone();
            message[key] = value;
            message
        };
        let without = |key: &str| {
            let mut message = message.clone();
            message.as_object_mut().expect("claims").remove(key);
            message
        };
        let read = |claims: &Value| {
            let claims: SignOutClaims = signed_by(&keys(published_keys()), &token(claims, true))?;
            let now = SystemTime::UNIX_EPOCH + NOW;
            claims.hold("https://id.example.org", "hatchdoor", now)
        };
        let there = read(&message).expect("it holds");
        let at = NOW.as_secs();
        assert!(there.names("account-1", Some("phone"), at));
        for other in [Some("tablet"), None] {
            assert!(!there.names("account-1", other, at));
        }
        // The statement of a sign-in that is over there can be the later one.
        assert!(there.names("account-1", Some("phone"), at + 1));
        for person_alone in [without("sid"), with("sid", json!(""))] {
            let there = read(&person_alone).expect("it holds");
            for session in [Some("tablet"), None] {
                assert!(there.names("account-1", session, at));
                // Made after the message.
                assert!(!there.names("account-1", session, at + 1));
            }
            assert!(!there.names("account-2", Some("phone"), at));
        }
        let mut more = message.clone();
        more["events"]["http://example.org/revoke"] = json!(true);
        for fine in [without("sub"), more, with("exp", json!(NOW.as_secs() - 30))] {
            assert!(read(&fine).is_ok(), "{fine}");
        }
        let nobody = json!({
            "iss": "https://id.example.org", "aud": "hatchdoor", "jti": "one",
            "iat": NOW.as_secs(), "exp": NOW.as_secs() + 120, "events": {event: {}},
        });

        for (changed, told) in [
            (
                with("iss", json!("https://id.example.com")),
                "another service",
            ),
            (with("aud", json!("other")), "another app"),
            (without("events"), "no sign-out"),
            (with("events", json!([event])), "no sign-out"),
            (with("events", json!({event: true})), "no sign-out"),
            (
                with("events", json!({"http://example.org/other": {}})),
                "no sign-out",
            ),
            (with("nonce", json!("this trip")), "no sign-out"),
            (nobody, "names nobody"),
            (with("exp", json!(NOW.as_secs() - 3600)), "run out"),
            (with("exp", json!(-1)), "run out"),
            (without("exp"), "missing"),
            (without("iat"), "missing"),
            (without("jti"), "missing"),
        ] {
            let wrong = read(&changed).expect_err(told);
            assert!(wrong.contains(told), "{wrong}");
        }
        // The statement at the end of a sign-in is none.
        assert!(read(&claims()).is_err());
    }

    #[test]
    fn a_token_holds_only_with_a_seal_of_a_published_key() {
        assert!(read(&token(&claims(), false)).is_err(), "another key");
        let good = token(&claims(), true);
        let parts: Vec<&str> = good.split('.').collect();
        let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let other = part(&with("sub", json!("account-2")));
        assert!(read(&format!("{}.{other}.{}", parts[0], parts[2])).is_err());
        // The ways in that a careless reader leaves open: no seal at all, and
        // the public key used as a shared secret.
        for alg in ["none", "None", "HS256", "RS1", ""] {
            let header = part(&json!({"alg": alg, "kid": "one"}));
            for seal in ["", parts[2]] {
                assert!(
                    read(&format!("{header}.{}.{seal}", parts[1])).is_err(),
                    "{alg}"
                );
            }
        }
        for text in ["", "a", "a.b", "a.b.c", ".."] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_seal_of_each_kind_of_key_is_read() {
        let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let random = SystemRandom::new();
        let algorithm = &ECDSA_P256_SHA256_FIXED_SIGNING;
        let made = EcdsaKeyPair::generate_pkcs8(algorithm, &random).expect("key");
        let curve = EcdsaKeyPair::from_pkcs8(algorithm, made.as_ref(), &random).expect("key");
        let edwards = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).expect("key");
        let point = curve.public_key().as_ref();
        let encoded = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        let published = keys(json!({"keys": [
            {
                "kty": "EC", "crv": "P-256", "kid": "ec",
                "x": encoded(&point[1..33]), "y": encoded(&point[33..]),
            },
            {"kty": "OKP", "crv": "Ed25519", "x": encoded(edwards.public_key().as_ref())},
        ]}));
        let signed = |header: Value| format!("{}.{}", part(&header), part(&claims()));

        let text = signed(json!({"alg": "ES256", "kid": "ec"}));
        let seal = curve.sign(&random, text.as_bytes()).expect("seal");
        let seal = encoded(seal.as_ref());
        assert!(read_with(&published, &format!("{text}.{seal}")).is_ok());
        let text = signed(json!({"alg": "ES256", "kid": "another"}));
        assert!(read_with(&published, &format!("{text}.{seal}")).is_err());

        let text = signed(json!({"alg": "EdDSA"}));
        let seal = encoded(edwards.sign(text.as_bytes()).as_ref());
        assert!(read_with(&published, &format!("{text}.{seal}")).is_ok());
        let crit = signed(json!({"alg": "EdDSA", "crit": ["b64"]}));
        let seal = encoded(edwards.sign(crit.as_bytes()).as_ref());
        assert!(read_with(&published, &format!("{crit}.{seal}")).is_err());
    }
}
