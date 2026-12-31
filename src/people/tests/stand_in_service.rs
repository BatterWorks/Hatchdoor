//! A stand-in for an outside sign-in service that speaks OpenID Connect, on a
//! loopback port of this machine. It checks what Hatchdoor sends as strictly as
//! a real one and signs its own tokens.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, mpsc};
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::sign::Signer;
use serde_json::{Value, json};
use tokio::sync::oneshot;

pub(in crate::people) const CLIENT_ID: &str = "hatchdoor";
/// With characters that mean something in a header and in a form.
pub(in crate::people) const CLIENT_SECRET: &str = "s3cret: 100%+one";

/// Making one takes a while in a debug build, so the tests share them.
static KEY: LazyLock<PKey<Private>> = LazyLock::new(fresh_key);
static ANOTHER_KEY: LazyLock<PKey<Private>> = LazyLock::new(fresh_key);

fn fresh_key() -> PKey<Private> {
    PKey::from_rsa(Rsa::generate(2048).expect("a key")).expect("a key")
}

fn part(value: &Value) -> String {
    URL_SAFE_NO_PAD.encode(value.to_string())
}

/// `claims` in a token signed with the key of the stand-in, or with one it
/// never published.
pub(in crate::people) fn token(claims: &Value, with_its_own: bool) -> String {
    let key = if with_its_own { &*KEY } else { &*ANOTHER_KEY };
    let signed = format!(
        "{}.{}",
        part(&json!({"alg": "RS256", "typ": "JWT", "kid": "one"})),
        part(claims)
    );
    let mut signer = Signer::new(MessageDigest::sha256(), key).expect("signer");
    signer.update(signed.as_bytes()).expect("sign");
    let seal = URL_SAFE_NO_PAD.encode(signer.sign_to_vec().expect("sign"));
    format!("{signed}.{seal}")
}

/// What the stand-in publishes as its keys, with one no reader knows.
pub(in crate::people) fn published_keys() -> Value {
    published(&KEY)
}

fn published(key: &PKey<Private>) -> Value {
    let rsa = key.rsa().expect("rsa");
    json!({"keys": [
        {"kty": "something-new", "kid": "zero", "x": 5},
        {
            "kty": "RSA", "use": "sig", "kid": "one", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(rsa.n().to_vec()),
            "e": URL_SAFE_NO_PAD.encode(rsa.e().to_vec()),
        },
    ]})
}

/// An account there, and how its owner signs in.
#[derive(Clone)]
pub(super) struct AccountThere {
    pub id: &'static str,
    /// `None` when the account hides it.
    pub name: Option<&'static str>,
    /// As the ID token has it: a list, or nothing.
    pub words: Value,
    /// When its owner last signed in there. `None` for a service that does not
    /// say.
    pub signed_in_at: Option<SystemTime>,
    /// The service's code for the sign-in. One of the account when `None`.
    pub session: Option<&'static str>,
}

impl AccountThere {
    pub fn new(id: &'static str, name: &'static str, word: &str) -> Self {
        Self {
            id,
            name: Some(name),
            words: json!([word]),
            signed_in_at: None,
            session: None,
        }
    }

    pub fn in_session(&self, session: &'static str) -> Self {
        Self {
            session: Some(session),
            ..self.clone()
        }
    }

    pub fn signed_in_at(&self, at: SystemTime) -> Self {
        Self {
            signed_in_at: Some(at),
            ..self.clone()
        }
    }

    pub fn with(&self, words: Value) -> Self {
        Self {
            words,
            ..self.clone()
        }
    }
}

/// How the stand-in differs from an ordinary service.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Quirk {
    #[default]
    None,
    /// The account name is not in the ID token, as with Authelia.
    NameApart,
    /// Its tokens are signed with a key it does not publish.
    WrongKey,
    /// It takes the secret in the form alone.
    SecretInForm,
}

#[derive(Default)]
struct Inside {
    quirk: Quirk,
    /// It signs with [`ANOTHER_KEY`] now, and publishes that one alone.
    has_a_new_key: bool,
    /// The one-time codes given out, with what the browser asked and as whom.
    codes: HashMap<String, (HashMap<String, String>, Value)>,
    given: usize,
    asked: Vec<String>,
    /// What its clock says, in seconds, or [`BEGINS_AT`].
    now: Option<u64>,
    is_down: bool,
    /// It says that a question came, and answers after the word to go on.
    held: Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>,
}

const BEGINS_AT: u64 = 1_800_000_000;

pub(super) struct StandIn {
    pub url: String,
    inside: Arc<Mutex<Inside>>,
}

fn lock(inside: &Mutex<Inside>) -> MutexGuard<'_, Inside> {
    inside
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Two accounts there, both signed in with a passkey.
pub(super) fn robin() -> AccountThere {
    AccountThere::new("account-1", "robin.k", "phr")
}

pub(super) fn lotte() -> AccountThere {
    AccountThere::new("account-2", "lotte", "phr")
}

/// The pairs of a query or a form.
pub(super) fn pairs(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (decoded(name), decoded(value)))
        .collect()
}

fn decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let digits = [rest.next().expect("digit"), rest.next().expect("digit")];
                let digits = std::str::from_utf8(&digits).expect("digits").to_string();
                u8::from_str_radix(&digits, 16).expect("two digits")
            }
            other => other,
        });
    }
    String::from_utf8(bytes).expect("text")
}

impl StandIn {
    pub fn start() -> Self {
        Self::with(Quirk::None)
    }

    pub fn with(quirk: Quirk) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let inside = Arc::new(Mutex::new(Inside {
            quirk,
            ..Inside::default()
        }));
        let (its_url, its_inside) = (url.clone(), inside.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().expect("stream"));
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (mut length, mut authorization) = (0, String::new());
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).expect("header");
                    let Some((name, value)) = header.trim_end().split_once(':') else {
                        break;
                    };
                    match name.to_ascii_lowercase().as_str() {
                        "content-length" => length = value.trim().parse().expect("length"),
                        "authorization" => authorization = value.trim().to_string(),
                        _ => {}
                    }
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).expect("body");
                let sent = String::from_utf8(sent).expect("text");
                let held = lock(&its_inside).held.take();
                if let Some((came, go_on)) = held {
                    let _ = came.send(());
                    let _ = go_on.recv();
                }
                let (status, answer) =
                    lock(&its_inside).answer(&its_url, &path, &authorization, &pairs(&sent));
                let answer = answer.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        Self { url, inside }
    }

    /// Sign in there as `account` at the address Hatchdoor sent the browser to,
    /// and get what the browser brings back.
    pub fn visit(&self, address: &str, account: &AccountThere) -> Value {
        let (endpoint, query) = address.split_once('?').expect("a query");
        assert_eq!(endpoint, format!("{}/authorize", self.url));
        let asked = pairs(query);
        assert_eq!(asked["response_type"], "code");
        assert_eq!(asked["client_id"], CLIENT_ID);
        assert_eq!(asked["code_challenge_method"], "S256");
        let mut claims = json!({
            "iss": self.url,
            "sub": account.id,
            "aud": [CLIENT_ID],
            "iat": lock(&self.inside).now.unwrap_or(BEGINS_AT),
            "exp": 1_900_000_000,
            "nonce": asked["nonce"],
            "sid": account.session.map_or(format!("sid-of-{}", account.id), str::to_string),
            // Sent although nobody asked, and the same for everyone.
            "email": "home@example.org",
            "picture": "https://example.org/me.png",
            "groups": ["admins"],
        });
        if let Some(name) = account.name {
            claims["preferred_username"] = json!(name);
        }
        if !account.words.is_null() {
            claims["amr"] = account.words.clone();
        }
        if let Some(at) = account.signed_in_at {
            let since = at.duration_since(SystemTime::UNIX_EPOCH).expect("after");
            claims["auth_time"] = json!(since.as_secs());
        }
        let state = asked["state"].clone();
        let mut inside = lock(&self.inside);
        inside.given += 1;
        let code = format!("code-{}", inside.given);
        inside.codes.insert(code.clone(), (asked, claims));
        json!({ "code": code, "state": state })
    }

    /// The sign-out message about `named` that it sends at `now`: the claims a
    /// real one has, to be signed with [`token`].
    pub fn message(&self, now: SystemTime, named: Value) -> Value {
        let mut inside = lock(&self.inside);
        inside.given += 1;
        let since = now.duration_since(SystemTime::UNIX_EPOCH).expect("after");
        let mut claims = json!({
            "iss": self.url,
            "aud": [CLIENT_ID],
            "iat": since.as_secs(),
            "exp": since.as_secs() + 120,
            "jti": format!("message-{}", inside.given),
            "events": {"http://schemas.openid.net/event/backchannel-logout": {}},
        });
        for (name, value) in named.as_object().expect("claims") {
            claims[name] = value.clone();
        }
        claims
    }

    /// From now on it signs with another key.
    pub fn changes_its_key(&self) {
        lock(&self.inside).has_a_new_key = true;
    }

    /// Its clock says `now`.
    pub fn is_at(&self, now: SystemTime) {
        let since = now.duration_since(SystemTime::UNIX_EPOCH).expect("after");
        lock(&self.inside).now = Some(since.as_secs());
    }

    /// From now on it answers every question with an error, or no longer.
    pub fn is_down(&self, is_down: bool) {
        lock(&self.inside).is_down = is_down;
    }

    /// Its next answer waits. The first half says when it was asked, and the
    /// answer comes once something is sent into the second.
    pub fn holds_its_next_answer(&self) -> (oneshot::Receiver<()>, mpsc::Sender<()>) {
        let (came, comes) = oneshot::channel();
        let (go_on, going_on) = mpsc::channel();
        lock(&self.inside).held = Some((came, going_on));
        (comes, go_on)
    }

    /// The paths asked for so far.
    pub fn asked(&self) -> Vec<String> {
        lock(&self.inside).asked.clone()
    }
}

impl Inside {
    fn answer(
        &mut self,
        url: &str,
        path: &str,
        authorization: &str,
        form: &HashMap<String, String>,
    ) -> (u16, Value) {
        self.asked.push(path.to_string());
        let no = |error: &str| (400, json!({ "error": error }));
        if self.is_down {
            return (502, json!({}));
        }
        match path {
            "/.well-known/openid-configuration" => {
                let method = match self.quirk {
                    Quirk::SecretInForm => "client_secret_post",
                    _ => "client_secret_basic",
                };
                let about = json!({
                    "issuer": url,
                    "authorization_endpoint": format!("{url}/authorize"),
                    "token_endpoint": format!("{url}/token"),
                    "jwks_uri": format!("{url}/keys"),
                    "userinfo_endpoint": format!("{url}/userinfo"),
                    "token_endpoint_auth_methods_supported": [method],
                });
                (200, about)
            }
            "/keys" if self.has_a_new_key => (200, published(&ANOTHER_KEY)),
            "/keys" => (200, published_keys()),
            "/token" => {
                let in_header = authorization.strip_prefix("Basic ").map(|pair| {
                    let pair = STANDARD.decode(pair).expect("base64");
                    let pair = String::from_utf8(pair).expect("text");
                    let (id, secret) = pair.split_once(':').expect("a pair");
                    (decoded(id), decoded(secret))
                });
                let in_form = form
                    .get("client_id")
                    .cloned()
                    .zip(form.get("client_secret").cloned());
                let given = match self.quirk {
                    Quirk::SecretInForm => in_form,
                    _ => in_header,
                };
                if given != Some((CLIENT_ID.to_string(), CLIENT_SECRET.to_string())) {
                    return (401, json!({ "error": "invalid_client" }));
                }
                // Good once.
                let Some((asked, mut claims)) = self.codes.remove(&form["code"]) else {
                    return no("invalid_grant");
                };
                let verifier = form["code_verifier"].as_bytes();
                let challenge = ring::digest::digest(&ring::digest::SHA256, verifier);
                if form["grant_type"] != "authorization_code"
                    || form["redirect_uri"] != asked["redirect_uri"]
                    || URL_SAFE_NO_PAD.encode(challenge) != asked["code_challenge"]
                {
                    return no("invalid_grant");
                }
                let access = part(&claims);
                if self.quirk == Quirk::NameApart {
                    let claims = claims.as_object_mut().expect("claims");
                    claims.remove("preferred_username");
                }
                let signed = token(&claims, self.quirk != Quirk::WrongKey);
                (
                    200,
                    json!({ "id_token": signed, "access_token": access, "token_type": "Bearer" }),
                )
            }
            "/userinfo" => {
                let access = authorization.strip_prefix("Bearer ").expect("a token");
                let claims = URL_SAFE_NO_PAD.decode(access).expect("claims");
                (200, serde_json::from_slice(&claims).expect("claims"))
            }
            _ => (404, json!({})),
        }
    }
}
