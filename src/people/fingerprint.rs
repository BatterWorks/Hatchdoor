//! One-way fingerprints (ADR-61 decision 2): a copy of the state folder signs
//! nobody in.
//!
//! A password gets a slow, salted one, because people choose passwords that
//! can be guessed. A code Hatchdoor made itself has 256 random bits, so a fast
//! one is enough.

use std::sync::LazyLock;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use unicode_normalization::UnicodeNormalization;

/// The fewest characters a password has.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// The same letters typed on two keyboards can arrive in two encodings.
fn normalized(password: &str) -> String {
    password.nfc().collect()
}

/// Characters as a person counts them, near enough: one per code point once
/// accents are joined to their letter.
pub fn password_length(password: &str) -> usize {
    normalized(password).chars().count()
}

/// Argon2id with the library's defaults, which are OWASP's recommended ones
/// (19 MiB, two passes). Slow: call it off the async threads.
pub fn of_password(password: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(normalized(password).as_bytes())
        .map(|hash: PasswordHash| hash.to_string())
        .map_err(|error| format!("could not make a password's fingerprint: {error}"))
}

/// Whether `password` is the one behind `fingerprint`. With no fingerprint,
/// as for a name nobody has, it does the same work and answers no, so the
/// time an answer takes does not tell the two apart.
pub fn password_matches(password: &str, fingerprint: Option<&str>) -> bool {
    static NOBODY: LazyLock<String> = LazyLock::new(|| {
        of_password("the password of nobody").expect("a fingerprint to compare with")
    });
    let known = fingerprint.unwrap_or(&NOBODY);
    let matches = PasswordHash::new(known).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(normalized(password).as_bytes(), &hash)
            .is_ok()
    });
    matches && fingerprint.is_some()
}

/// The fingerprint of a code Hatchdoor made: a sign-in.
pub fn of_code(code: &str) -> String {
    blake3::hash(code.as_bytes()).to_hex().to_string()
}

/// A code nobody can guess: 256 random bits, safe in an address and a cookie.
pub fn new_code() -> Result<String, String> {
    crate::auth::generate_bearer_token()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_matches_its_own_fingerprint_only() {
        let fingerprint = of_password("three brown foxes").expect("fingerprint");
        assert!(fingerprint.starts_with("$argon2id$"), "{fingerprint}");
        assert!(!fingerprint.contains("brown"));
        assert!(password_matches("three brown foxes", Some(&fingerprint)));
        assert!(!password_matches("three brown fox", Some(&fingerprint)));
        assert!(!password_matches("three brown foxes", None));
        assert!(!password_matches("the password of nobody", None));
        assert!(!password_matches("three brown foxes", Some("not one")));
        assert_ne!(
            fingerprint,
            of_password("three brown foxes").expect("another"),
            "each fingerprint has its own salt"
        );
    }

    #[test]
    fn an_accent_typed_two_ways_is_one_password() {
        let fingerprint = of_password("caf\u{e9} noir").expect("fingerprint");
        assert!(password_matches("cafe\u{301} noir", Some(&fingerprint)));
        assert_eq!(password_length("cafe\u{301}"), 4);
    }
}
