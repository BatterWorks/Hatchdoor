//! Who a request acts as (ADR-58 decision 2).

/// Whoever a request acts as. Only the people and access module makes one,
/// which the private field enforces: a handler that holds an `Actor` holds
/// proof that a credential was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    person: PersonRef,
    /// The fingerprint of the sign-in the request came with.
    sign_in: String,
}

/// The person behind an actor, as the web app shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonRef {
    pub id: String,
    pub sign_in_name: String,
    pub admin: bool,
}

impl Actor {
    pub(super) fn person_signed_in(person: PersonRef, sign_in: String) -> Self {
        Self { person, sign_in }
    }

    pub(super) fn sign_in(&self) -> &str {
        &self.sign_in
    }

    pub fn person(&self) -> &PersonRef {
        &self.person
    }
}
