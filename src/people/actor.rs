//! Who a request acts as (ADR-58 decision 2).

/// Whoever a request acts as. Only the people and access module makes one,
/// which the private field enforces: a handler that holds an `Actor` holds
/// proof that a credential was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    person: PersonRef,
}

/// The person behind an actor, as the web app shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonRef {
    pub id: String,
    pub sign_in_name: String,
    pub admin: bool,
}

impl Actor {
    pub(super) fn person_signed_in(person: PersonRef) -> Self {
        Self { person }
    }

    pub fn person(&self) -> &PersonRef {
        &self.person
    }
}
