//! What an invite link and a reset link have in common: a random code behind
//! the `#` of an address, kept on file as a fingerprint, with an end.

use std::time::{Duration, SystemTime};

use super::*;

/// A link just made. The code exists nowhere else.
pub struct OneTimeLink {
    page: &'static str,
    pub code: String,
    pub ends_at: String,
}

impl OneTimeLink {
    /// One that opens `page` of the web app for as long as `lifetime`.
    pub(super) fn fresh(
        page: &'static str,
        lifetime: Duration,
        now: SystemTime,
    ) -> Result<Self, String> {
        Ok(Self {
            page,
            code: fingerprint::new_code()?,
            ends_at: written_time(now + lifetime),
        })
    }

    /// The link itself, on an instance people open at `address`. The code
    /// stays in the browser there, as in `setup_link`.
    pub fn at(&self, address: &str) -> String {
        format!("{address}{}#{}", self.page, self.code)
    }

    pub(super) fn fingerprint(&self) -> String {
        fingerprint::of_code(&self.code)
    }
}

/// Whether a link that ends at `ends_at` still works at `now`. One whose date
/// cannot be read has run out.
pub(super) fn is_live(ends_at: &str, now: SystemTime) -> bool {
    read_time(ends_at).is_some_and(|ends| now < ends)
}
