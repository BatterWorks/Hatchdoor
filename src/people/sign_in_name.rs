//! What a sign-in name may hold, and when two names are the same one.

use unicode_normalization::UnicodeNormalization;

/// The longest sign-in name, in characters. It is shown beside every change
/// its person makes.
const MAX_CHARS: usize = 40;

/// Why a sign-in name was refused. The words are the ones the setup page
/// shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInNameError {
    Empty,
    Spaces,
    TooLong,
    /// It cannot name a home folder (ADR-60 decision 3), or it holds a
    /// character that would let it forge a line of a commit (ADR-62
    /// decision 3).
    Characters,
}

impl SignInNameError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Pick a sign-in name first.",
            Self::Spaces => "A sign-in name has no spaces.",
            Self::TooLong => "A sign-in name has at most 40 characters.",
            Self::Characters => {
                "A sign-in name cannot start with a dot or hold a quote, comma, colon, slash or invisible character."
            }
        }
    }
}

/// `raw` as it is kept: without the spaces around it, its accents in one
/// encoding.
pub fn accept(raw: &str) -> Result<String, SignInNameError> {
    let name: String = raw.trim().nfc().collect();
    if name.is_empty() {
        return Err(SignInNameError::Empty);
    }
    if name.chars().any(char::is_whitespace) {
        return Err(SignInNameError::Spaces);
    }
    if name.chars().count() > MAX_CHARS {
        return Err(SignInNameError::TooLong);
    }
    if !crate::folder_listing::is_plain_name(&name)
        || name.chars().any(|character| {
            matches!(character, '"' | ',' | ':')
                || crate::instance_state::is_invisible_format(character)
        })
    {
        return Err(SignInNameError::Characters);
    }
    Ok(name)
}

/// What two spellings of one name share: names that differ only in capitals,
/// or only in how an accent is encoded, are the same name (ADR-60 decision 3).
pub fn key(name: &str) -> String {
    name.trim()
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_as_typed_without_the_spaces_around_it() {
        assert_eq!(accept(" Nora "), Ok("Nora".to_string()));
        assert_eq!(accept("zoë-1.b_c"), Ok("zoë-1.b_c".to_string()));
        assert_eq!(accept("村上"), Ok("村上".to_string()));
    }

    #[test]
    fn a_name_that_could_forge_a_line_or_a_folder_is_refused() {
        for (name, reason) in [
            ("", SignInNameError::Empty),
            ("   ", SignInNameError::Empty),
            ("nora lee", SignInNameError::Spaces),
            ("nora\u{a0}lee", SignInNameError::Spaces),
            ("no\"ra", SignInNameError::Characters),
            ("nora,key", SignInNameError::Characters),
            ("nora:", SignInNameError::Characters),
            ("../nora", SignInNameError::Characters),
            (".nora", SignInNameError::Characters),
            ("no\\ra", SignInNameError::Characters),
            ("no\u{7}ra", SignInNameError::Characters),
            ("no\u{202e}ra", SignInNameError::Characters),
            ("no\u{200b}ra", SignInNameError::Characters),
        ] {
            assert_eq!(accept(name), Err(reason), "{name:?}");
        }
        assert_eq!(accept(&"n".repeat(40)).map(|name| name.len()), Ok(40));
        assert_eq!(accept(&"n".repeat(41)), Err(SignInNameError::TooLong));
    }

    #[test]
    fn capitals_and_the_encoding_of_an_accent_make_no_other_name() {
        assert_eq!(key("ZOË"), key("zoe\u{308}"));
        assert_ne!(key("zoe"), key("zoë"));
    }
}
