//! The web token of 2.x after an update (ADR-59 decision 10). It opens the
//! setup page until somebody finished the setup, and nothing else. The people
//! files hold a fingerprint of it for that long. A slow one: operators chose
//! these tokens themselves.

use super::*;

/// The fingerprint to keep of what the environment had for the token at the
/// update. 2.x cut the spaces around it and took an empty one for none.
pub(super) fn fingerprint_of(token: Option<&str>) -> Result<Option<String>, String> {
    token
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(fingerprint::of_password)
        .transpose()
}

impl PeopleAccess {
    /// Whether the token this instance had on 2.x still opens the setup page.
    pub fn takes_the_old_web_token(&self) -> bool {
        self.fingerprint_of_the_old_token().is_ok()
    }

    /// The code of a setup link that works, for whoever knows the old token.
    /// From there on the setup is the one every instance has.
    pub async fn setup_code_for_the_old_token(
        &self,
        token: String,
        address: Option<IpAddr>,
    ) -> Result<String, Refused> {
        self.fingerprint_of_the_old_token()?;
        let attempt = self.inner.wrong_guesses.begin(address, None, None)?;
        self.with_a_password_turn(move |people| {
            let known = people.fingerprint_of_the_old_token()?;
            if !fingerprint::password_matches(token.trim(), Some(&known)) {
                attempt.was(Wrong::Link, None);
                return Err(Refused::WrongOldToken);
            }
            people.working_setup_code()
        })
        .await
    }

    fn fingerprint_of_the_old_token(&self) -> Result<String, Refused> {
        let on_file = self.on_file();
        let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
        // It is gone from the files once somebody is on them.
        records.old_web_token.clone().ok_or(Refused::DeadOldToken)
    }

    /// The server can have been up for longer than its link works.
    fn working_setup_code(&self) -> Result<String, Refused> {
        let state_dir = self.inner.state_dir.as_ref().ok_or(Refused::DeadOldToken)?;
        // One at a time, so that two requests do not end each other's link.
        let _changing = self.changing();
        // Somebody can have finished the setup since it was asked.
        self.fingerprint_of_the_old_token()?;
        let now = self.inner.clock.now();
        if let Some(code) = setup_link::live_code(state_dir, now) {
            return Ok(code);
        }
        let address = self.inner.setup_address.get();
        let address = address.map_or("", String::as_str);
        setup_link::write(state_dir, setup_link::FIRST_FILE, address, now)
            .map_err(Refused::Failed)?;
        setup_link::live_code(state_dir, now)
            .ok_or_else(|| Refused::Failed("the new setup link does not work".to_string()))
    }
}
