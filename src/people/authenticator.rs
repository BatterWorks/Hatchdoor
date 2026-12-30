//! The six digits an authenticator app shows (ADR-58 decision 4).
//!
//! The app and Hatchdoor hold one key and work out the same digits from it
//! and the time (RFC 6238, with the choices every app takes: SHA-1, six
//! digits, 30 seconds). The key has to stay readable for that, which makes it
//! the one lasting secret about a person that is not a fingerprint
//! (ADR-61 decision 3).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use qrcodegen::{QrCode, QrCodeEcc};
use ring::hmac;
use serde::{Deserialize, Serialize};

/// How long one code is shown, in seconds.
const STEP_SECONDS: u64 = 30;
/// A phone's clock can be a little off, and typing takes a moment: the code
/// before the current one counts, and so does the one after it.
const STEPS_OFF: u64 = 1;
const DIGITS: usize = 6;

/// The length of a key Hatchdoor makes, the one RFC 4226 recommends.
const KEY_BYTES: usize = 20;
/// The shortest one it takes from a script, the least RFC 4226 allows.
const MIN_KEY_BYTES: usize = 16;
const MAX_KEY_BYTES: usize = 64;

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The secret an authenticator app and Hatchdoor share. It is written as
/// base32, the form every app takes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Key(Vec<u8>);

/// It never shows in a log or a failed assertion.
impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Key(hidden)")
    }
}

impl From<Key> for String {
    fn from(key: Key) -> Self {
        key.text()
    }
}

impl TryFrom<String> for Key {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::read(&text).ok_or("not an authenticator key")
    }
}

impl Key {
    pub fn fresh() -> Result<Self, String> {
        let mut bytes = vec![0_u8; KEY_BYTES];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("could not make an authenticator key: {error}"))?;
        Ok(Self(bytes))
    }

    /// A key as a person or a script writes it: base32 in any capitals, with
    /// or without spaces and padding.
    pub fn read(text: &str) -> Option<Self> {
        let mut bytes = Vec::new();
        let (mut held, mut bits) = (0_u32, 0);
        for character in text.trim_end_matches('=').bytes() {
            if character == b' ' {
                continue;
            }
            let value = BASE32
                .iter()
                .position(|letter| *letter == character.to_ascii_uppercase())?;
            held = (held << 5) | u32::try_from(value).ok()?;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                bytes.push((held >> bits) as u8);
                held &= (1 << bits) - 1;
            }
            if bytes.len() > MAX_KEY_BYTES {
                return None;
            }
        }
        (bytes.len() >= MIN_KEY_BYTES).then_some(Self(bytes))
    }

    pub fn text(&self) -> String {
        let mut text = String::new();
        for group in self.0.chunks(5) {
            let mut bytes = [0_u8; 8];
            bytes[3..3 + group.len()].copy_from_slice(group);
            let bits = u64::from_be_bytes(bytes);
            for letter in 0..(group.len() * 8).div_ceil(5) {
                let value = (bits >> (35 - 5 * letter)) & 31;
                text.push(char::from(BASE32[value as usize]));
            }
        }
        text
    }

    /// The address that hands the key to an authenticator app, as a button on
    /// the phone opens it and as the code to scan carries it.
    pub fn address(&self, sign_in_name: &str) -> String {
        let mut name = String::new();
        for byte in sign_in_name.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                name.push(char::from(byte));
            } else {
                name.push_str(&format!("%{byte:02X}"));
            }
        }
        format!(
            "otpauth://totp/Hatchdoor:{name}?secret={}&issuer=Hatchdoor",
            self.text()
        )
    }

    /// The address as a code to scan: one string per row, `1` for a dark
    /// square and `0` for a light one, without the empty edge around it.
    pub fn scan(&self, sign_in_name: &str) -> Result<Vec<String>, String> {
        let drawn = QrCode::encode_text(&self.address(sign_in_name), QrCodeEcc::Medium)
            .map_err(|error| format!("could not draw an authenticator key: {error}"))?;
        let places = 0..drawn.size();
        Ok(places
            .clone()
            .map(|y| {
                places
                    .clone()
                    .map(|x| if drawn.get_module(x, y) { '1' } else { '0' })
                    .collect()
            })
            .collect())
    }

    fn digits_at(&self, step: u64) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &self.0);
        let tag = hmac::sign(&key, &step.to_be_bytes());
        let tag = tag.as_ref();
        let start = usize::from(tag[tag.len() - 1] & 15);
        let taken = [tag[start], tag[start + 1], tag[start + 2], tag[start + 3]];
        let number = u32::from_be_bytes(taken) & 0x7fff_ffff;
        format!("{:0DIGITS$}", number % 10_u32.pow(DIGITS as u32))
    }

    /// The code an app holding this key shows at `now`.
    #[cfg(test)]
    fn code_at(&self, now: SystemTime) -> String {
        self.digits_at(step_at(now))
    }
}

/// The code a test's app shows at `now` for the key it was given as text.
#[cfg(test)]
pub(crate) fn code_shown(key: &str, now: SystemTime) -> String {
    Key::read(key).expect("a key").code_at(now)
}

/// What someone typed is not the code their app shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrongCode {
    NotSixDigits,
    /// Wrong, or no longer shown.
    Wrong,
    /// Right, and used before.
    Used,
}

impl WrongCode {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotSixDigits => "Type the six digits your app shows.",
            Self::Wrong => {
                "That code isn't right, or it just changed. Type the one your app shows now."
            }
            Self::Used => "That code was used already. Wait for the next one your app shows.",
        }
    }
}

/// A person's authenticator app, as it is on file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authenticator {
    key: Key,
    /// The last 30 seconds a code was used from, counted from 1970. A code
    /// counts once, so neither that one nor an older one is taken again.
    last_step: u64,
    /// `None` for one added before the date was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added_at: Option<String>,
}

impl Authenticator {
    /// The app that holds `key`, proved by the `code` it shows.
    pub fn proved(key: Key, code: &str, now: SystemTime) -> Result<Self, WrongCode> {
        let mut added = Self {
            key,
            last_step: 0,
            added_at: Some(super::files::written_time(now)),
        };
        added.take(code, now)?;
        Ok(added)
    }

    pub fn added_at(&self) -> Option<&str> {
        self.added_at.as_deref()
    }

    /// Accept `code` if the app shows it at `now` and it was not used yet.
    pub fn take(&mut self, code: &str, now: SystemTime) -> Result<(), WrongCode> {
        // Apps show the digits in two groups.
        let code: String = code.chars().filter(|each| !each.is_whitespace()).collect();
        if code.len() != DIGITS || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(WrongCode::NotSixDigits);
        }
        let current = step_at(now);
        let matching = (current.saturating_sub(STEPS_OFF)..=current + STEPS_OFF)
            .filter(|step| {
                crate::auth::constant_time_eq(self.key.digits_at(*step).as_bytes(), code.as_bytes())
            })
            .max()
            .ok_or(WrongCode::Wrong)?;
        // One from later than now was used while the clock was ahead. Holding
        // on to it would refuse every code until that moment comes.
        let last_step = Some(self.last_step).filter(|last| *last <= current + STEPS_OFF);
        if last_step.is_some_and(|last| matching <= last) {
            return Err(WrongCode::Used);
        }
        self.last_step = matching;
        Ok(())
    }
}

fn step_at(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / STEP_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    /// The key of RFC 6238's own examples.
    fn rfc_key() -> Key {
        Key(b"12345678901234567890".to_vec())
    }

    /// RFC 6238, appendix B: the last six digits of its SHA-1 column.
    #[test]
    fn the_codes_are_the_ones_every_app_shows() {
        for (seconds, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(rfc_key().code_at(at(seconds)), code);
        }
    }

    /// The base32 text is that of RFC 4648 for the same bytes.
    #[test]
    fn a_key_reads_back_however_it_was_typed() {
        let text = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        assert_eq!(rfc_key().text(), text);
        for typed in [
            text,
            "gezd gnbv gy3t qojq gezd gnbv gy3t qojq",
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ====",
        ] {
            assert_eq!(Key::read(typed), Some(rfc_key()), "{typed}");
        }
        for wrong in ["", "GEZDGNBV", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ1"] {
            assert_eq!(Key::read(wrong), None, "{wrong}");
        }
        assert_eq!(Key::read(&"A".repeat(200)), None);
        let fresh = Key::fresh().expect("key");
        assert_eq!(fresh.text().len(), 32);
        assert_eq!(Key::read(&fresh.text()), Some(fresh.clone()));
        assert_ne!(Key::fresh().expect("another"), fresh);
        assert!(!format!("{fresh:?}").contains(&fresh.text()));
    }

    #[test]
    fn a_code_counts_for_its_own_30_seconds_and_those_on_either_side_once() {
        let key = rfc_key();
        let code = key.code_at(at(3_000));
        for (moment, taken) in [
            (2_969, false),
            (2_970, true),
            (3_029, true),
            (3_059, true),
            (3_060, false),
        ] {
            let proved = Authenticator::proved(key.clone(), &code, at(moment));
            assert_eq!(proved.is_ok(), taken, "at {moment}");
        }
        let mut app = Authenticator::proved(key.clone(), &code, at(3_000)).expect("proved");
        assert_eq!(app.take(&code, at(3_010)), Err(WrongCode::Used));
        let older = key.code_at(at(2_970));
        assert_eq!(app.take(&older, at(3_010)), Err(WrongCode::Used));
        let next = key.code_at(at(3_030));
        let grouped = format!(" {} {} ", &next[..3], &next[3..]);
        assert_eq!(app.take(&grouped, at(3_010)), Ok(()));
        for typed in ["", "12345", "1234567", "12a456"] {
            assert_eq!(app.take(typed, at(3_010)), Err(WrongCode::NotSixDigits));
        }
    }

    #[test]
    fn a_clock_that_was_ahead_does_not_lock_anybody_out() {
        let key = rfc_key();
        let ahead = at(3_000 + 24 * 60 * 60);
        let mut app =
            Authenticator::proved(key.clone(), &key.code_at(ahead), ahead).expect("proved");
        let code = key.code_at(at(3_000));
        assert_eq!(app.take(&code, at(3_000)), Ok(()));
        assert_eq!(app.take(&code, at(3_000)), Err(WrongCode::Used));
    }

    /// Read back the way a phone does, by a reader that knows nothing of how
    /// it was drawn.
    #[test]
    fn the_code_to_scan_carries_the_same_address_and_key() {
        let key = rfc_key();
        let name = "Zoë";
        let address = key.address(name);
        assert_eq!(
            address,
            "otpauth://totp/Hatchdoor:Zo%C3%AB?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Hatchdoor"
        );
        let rows = key.scan(name).expect("drawn");
        const EDGE: usize = 4;
        const ZOOM: usize = 4;
        let side = (rows.len() + 2 * EDGE) * ZOOM;
        let mut picture = rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| {
            let dark = |x: usize, y: usize| {
                let row = rows.get(y.checked_sub(EDGE)?)?.as_bytes();
                row.get(x.checked_sub(EDGE)?).map(|each| *each == b'1')
            };
            if dark(x / ZOOM, y / ZOOM) == Some(true) {
                0
            } else {
                255
            }
        });
        let found = picture.detect_grids();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].decode().expect("readable").1, address);
    }
}
