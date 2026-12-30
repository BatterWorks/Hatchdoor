//! What a new password has to be (ADR-58 decision 4), in one place for every
//! page and route where someone chooses one.
//!
//! Only the length and a list of common passwords count. No mix of characters
//! is asked for, and nothing is too long short of the size of a request.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::fingerprint::normalized;

/// The fewest characters for someone who also types a code from their
/// authenticator app.
const MIN_CHARS: usize = 8;
/// The fewest for someone whose password stands alone.
const MIN_CHARS_ALONE: usize = 15;

/// One password per line, in small letters. Most are from the SecLists
/// collection (`THIRD_PARTY_NOTICES.md`): the 10,000 most used ones that are
/// long enough for the first limit, then the 3,000 most used for the second.
/// The first lines are this app's own name.
static COMMON: LazyLock<HashSet<&str>> =
    LazyLock::new(|| include_str!("common_passwords.txt").lines().collect());

/// Whether `password` will do. The error says what to change, in the words the
/// page shows.
pub fn check(password: &str, with_a_code: bool) -> Result<(), &'static str> {
    let password = normalized(password);
    // Characters as a person counts them, near enough: one per code point once
    // accents are joined to their letter.
    let length = password.chars().count();
    if with_a_code && length < MIN_CHARS {
        return Err("Use at least 8 characters.");
    }
    if !with_a_code && length < MIN_CHARS_ALONE {
        return Err("Use at least 15 characters.");
    }
    if COMMON.contains(password.to_lowercase().as_str()) {
        return Err(
            "That password is on the list of common ones, so it is easy to guess. Choose another.",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn a_password_needs_8_characters_beside_a_code_and_15_alone() {
        assert_eq!(
            check("seven 7", true),
            Err("Use at least 8 characters."),
            "seven"
        );
        assert_eq!(check("eight 88", true), Ok(()));
        assert_eq!(
            check("fourteen chars", false),
            Err("Use at least 15 characters.")
        );
        assert_eq!(check("fifteen  chars!", false), Ok(()));
        // An accent typed as a mark of its own is no character more.
        assert!(check("cafe\u{301}s 7", true).is_err());
        assert_eq!(check("cafe\u{301}s 77", true), Ok(()));
    }

    #[test]
    fn no_mix_is_asked_for_and_a_long_one_is_taken() {
        for password in ["zebras drink tea", "48151623420815", "ωμέγα και άλφα"] {
            assert_eq!(check(password, true), Ok(()), "{password}");
        }
        assert_eq!(check(&"long and ".repeat(100), false), Ok(()));
    }

    #[test]
    fn a_common_password_is_refused_in_any_capitals() {
        for password in ["password", "Football", "1QAZ2wsx", "Hatchdoor"] {
            let refused = check(password, true).expect_err(password);
            assert!(refused.contains("list of common ones"), "{refused}");
        }
        let refused = check("12345678900987654321", false).expect_err("a long one");
        assert!(refused.contains("list of common ones"), "{refused}");
    }
}
