//! Who a request acts as (ADR-58 decision 2).

/// Whoever a request acts as. Only the people and access module makes one,
/// which the private field enforces: a handler that holds an `Actor` holds
/// proof that a credential was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    person: PersonRef,
    comes: Comes,
}

/// What let the request in.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Comes {
    SignedIn {
        /// The fingerprint of the sign-in the request came with.
        sign_in: String,
        /// How that sign-in was made, for the activity record.
        way_in: &'static str,
    },
    /// Anyone, on a demo that shows the app as this person sees it (ADR-63
    /// decision 2). They have no sign-in, so nothing that asks for one lets
    /// them through.
    Visiting,
}

/// The person behind an actor, as the web app shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonRef {
    pub id: String,
    pub sign_in_name: String,
    pub admin: bool,
}

impl Actor {
    pub(super) fn person_signed_in(
        person: PersonRef,
        sign_in: String,
        way_in: &'static str,
    ) -> Self {
        Self {
            person,
            comes: Comes::SignedIn { sign_in, way_in },
        }
    }

    pub(super) fn visiting_as(person: PersonRef) -> Self {
        Self {
            person,
            comes: Comes::Visiting,
        }
    }

    pub(super) fn is_a_visitor(&self) -> bool {
        self.comes == Comes::Visiting
    }

    /// A visitor does nothing that has an entry.
    pub(super) fn way_in(&self) -> &'static str {
        match self.comes {
            Comes::SignedIn { way_in, .. } => way_in,
            Comes::Visiting => "demo",
        }
    }

    /// Empty for a visitor, which is the fingerprint of nothing.
    pub(super) fn sign_in(&self) -> &str {
        match &self.comes {
            Comes::SignedIn { sign_in, .. } => sign_in,
            Comes::Visiting => "",
        }
    }

    pub fn person(&self) -> &PersonRef {
        &self.person
    }
}
