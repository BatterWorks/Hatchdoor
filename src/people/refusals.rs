//! The words of every refusal, the same at each door. A door adds only what its
//! own transport needs, such as a status code.

use super::vault_access::key_stops_short;
use super::*;

/// What a visitor to a demo is told of any change, at every door.
pub const DEMO_CHANGES_NOTHING: &str = "This is a demo. Nothing can be changed here.";

/// A refusal as a program and a person read it.
pub struct Told {
    pub code: &'static str,
    pub message: String,
    /// Which field of what was sent it is about.
    pub field: Option<&'static str>,
}

/// A moment as an agent can say it to its person, such as "14 February 2027
/// (08:00 UTC)".
pub(super) fn spelled_day(at: SystemTime) -> String {
    let at = chrono::DateTime::<chrono::Utc>::from(at);
    at.format("%-d %B %Y (%H:%M UTC)").to_string()
}

impl Refused {
    /// The reason a change failed on the server goes to its log here, and is
    /// not told.
    pub fn told(&self) -> Told {
        let (code, message, field) = match self {
            Refused::AuthenticatorNeeded(_) => (
                "authenticator_setup_needed",
                "Add this key to an authenticator app, then send it as authenticator_key with \
                 the six digits the app shows as authenticator_code."
                    .to_string(),
                Some("authenticator_key"),
            ),
            Refused::WrongNameOrPassword => (
                "wrong_name_or_password",
                "That sign-in name and password don't go together. Check both, then try again.".to_string(),
                None,
            ),
            Refused::CodeNeeded => (
                "authenticator_code_needed",
                "Send the six digits your authenticator app shows for Hatchdoor as authenticator_code.".to_string(),
                Some("authenticator_code"),
            ),
            Refused::WrongCode(wrong) => (
                "wrong_authenticator_code",
                wrong.message().to_string(),
                Some("authenticator_code"),
            ),
            Refused::NotSetUp => (
                "not_set_up",
                "This Hatchdoor isn't set up yet. The person who runs the server goes first, with a setup link.".to_string(),
                None,
            ),
            Refused::DeadSetupLink => (
                "setup_link_dead",
                "This setup link no longer works. It was used already, or it is more than 24 hours old.".to_string(),
                None,
            ),
            Refused::WrongOldToken => (
                "wrong_old_token",
                "That isn't the access token this Hatchdoor had before the update. Check it, then try again.".to_string(),
                Some("token"),
            ),
            Refused::DeadOldToken => (
                "old_token_dead",
                "The old access token no longer opens anything here. Sign in, or use the setup link if nobody has set up this Hatchdoor yet.".to_string(),
                None,
            ),
            Refused::Unusable { field, message } => (
                "unusable",
                message.to_string(),
                Some(*field),
            ),
            Refused::SignInEnded => (
                "sign_in_ended",
                "Your sign-in has ended. Sign in again.".to_string(),
                None,
            ),
            Refused::ProofNeeded => (
                "proof_needed",
                "Send the six digits your authenticator app shows for Hatchdoor as proof.".to_string(),
                Some("proof"),
            ),
            Refused::PasswordProofNeeded => (
                "proof_needed",
                "Send your password as proof.".to_string(),
                Some("proof"),
            ),
            Refused::ServiceProofNeeded(name) => (
                "proof_needed",
                format!("Sign in at {name} once more, so that Hatchdoor knows it's you."),
                Some("proof"),
            ),
            Refused::NoProofPossible => (
                "no_proof_possible",
                "The service you sign in with is no longer connected here, so Hatchdoor can't check that it's you. Ask an admin for a reset link, or run the command on the server that prints one.".to_string(),
                None,
            ),
            Refused::AnotherAccount(name) => (
                "another_account",
                format!("That isn't the {name} account you sign in with here, so it doesn't show that it's you."),
                None,
            ),
            Refused::NotFresh(name) => (
                "sign_in_not_fresh",
                format!("{name} didn't say that you signed in just now, so it doesn't show that it's you. Try again."),
                None,
            ),
            Refused::WeakProof(name) => (
                "proof_too_weak",
                format!("{name} didn't say that you used a passkey, or a password and a code, so it doesn't show that it's you. Sign in there with one of those."),
                None,
            ),
            Refused::NoPassword => (
                "no_password",
                "You have no password.".to_string(),
                None,
            ),
            Refused::HasAPassword => (
                "has_a_password",
                "You have a password already. Change that one.".to_string(),
                None,
            ),
            Refused::WrongPasswordProof => (
                "wrong_proof",
                "That isn't your password.".to_string(),
                Some("proof"),
            ),
            Refused::CodeStays => (
                "code_needed_here",
                "You can't stop using a code. Only someone who has one and whom an admin excused from it can, and never an admin.".to_string(),
                None,
            ),
            Refused::WrongProof(wrong) => (
                "wrong_proof",
                wrong.message().to_string(),
                Some("proof"),
            ),
            Refused::WrongCurrentPassword => (
                "wrong_current_password",
                "That isn't your current password.".to_string(),
                Some("current_password"),
            ),
            Refused::WrongNewCode(wrong) => (
                "wrong_authenticator_code",
                wrong.message().to_string(),
                Some("authenticator_code"),
            ),
            Refused::LastWayIn => (
                "last_way_in",
                "It is your only way in, so it can't be removed.".to_string(),
                None,
            ),
            Refused::ServiceIsOnlyWayIn(name) => (
                "service_is_only_way_in",
                format!("{name} is your own only way in. Choose a password first, on your own page."),
                None,
            ),
            Refused::ServiceChangedMeanwhile => (
                "service_changed_meanwhile",
                "Somebody else changed the sign-in service just now. Look at it again first."
                    .to_string(),
                None,
            ),
            Refused::NoSuchSignIn => (
                "sign_in_not_found",
                "That device is signed out already.".to_string(),
                None,
            ),
            Refused::NoSuchKey => (
                "agent_key_not_found",
                "That agent key is gone already.".to_string(),
                None,
            ),
            Refused::KeyEnded => (
                "agent_key_ended",
                "That agent key has ended. Make a new one.".to_string(),
                None,
            ),
            Refused::TokenFrom2xEnded(at) => (
                "agent_key_ended",
                format!("The shared token from Hatchdoor 2.x stopped working on {}. This Hatchdoor gives each agent a key of its own now. Ask the person you work for to make one for you, on their own page in the Hatchdoor web app.", spelled_day(*at)),
                None,
            ),
            Refused::TokenFrom2xIsLimited => (
                "vault_access_too_low",
                "This agent key is the shared token from Hatchdoor 2.x, and somebody limited it to some Vaults. So it can't add a Vault, or give one another folder or repository.".to_string(),
                None,
            ),
            Refused::DeadInvite => (
                "invite_link_dead",
                "This invite no longer works. It was used already, it is more than 7 days old, or an admin made a newer one or cancelled it.".to_string(),
                None,
            ),
            Refused::DeadReset => (
                "reset_link_dead",
                "This reset link no longer works. It was used already, it is more than 24 hours old, or an admin cancelled it or made a newer one.".to_string(),
                None,
            ),
            Refused::PhoneProofNeeded => (
                "reset_proof_needed",
                "Send the six digits your authenticator app shows for Hatchdoor to /api/v1/reset/prove first, then the proof it gives with the new password, within 15 minutes.".to_string(),
                Some("proof"),
            ),
            Refused::Renamed(name) => (
                "sign_in_name_changed",
                format!(
                    "An admin changed your sign-in name to {name}. That is what you sign in with \
                     from now on."
                ),
                Some("sign_in_name"),
            ),
            Refused::NotAnAdmin => (
                "not_an_admin",
                "Only an admin can do that.".to_string(),
                None,
            ),
            Refused::NotYourself => (
                "not_yourself",
                "You can't do that for yourself. Change your own password and authenticator app on your own page, or ask another admin.".to_string(),
                None,
            ),
            Refused::LastAdmin => (
                "last_admin",
                "A server always needs an admin who can sign in, and this is the only one. Make someone else an admin first.".to_string(),
                None,
            ),
            Refused::NoSuchPerson => (
                "person_not_found",
                "That person is not on this server any more.".to_string(),
                None,
            ),
            Refused::NotJoined => (
                "not_joined",
                "They have not joined yet. This can wait until they have.".to_string(),
                None,
            ),
            Refused::AlreadyJoined => (
                "already_joined",
                "They joined already, so they need no invite link.".to_string(),
                None,
            ),
            Refused::NameTaken(name) => (
                "sign_in_name_taken",
                format!("{name} is already on this server."),
                Some("sign_in_name"),
            ),
            Refused::NameUsedBefore(name) => (
                "sign_in_name_used",
                format!(
                    "{name} was used on this server before, so it can't be given to someone new. \
                     Pick another name."
                ),
                Some("sign_in_name"),
            ),
            Refused::NoVaultAccess(denied @ Denied::Unreachable) => (
                "vault_not_found",
                denied.to_string(),
                None,
            ),
            Refused::NoVaultAccess(denied) => (
                "vault_access_too_low",
                denied.to_string(),
                None,
            ),
            Refused::OwnsTheVault => (
                "owns_the_vault",
                "They own this Vault, so they always have access to it.".to_string(),
                None,
            ),
            Refused::NoSuchGroup => (
                "group_not_found",
                "That group is not on this server any more.".to_string(),
                None,
            ),
            Refused::GroupNameTaken(name) => (
                "group_name_taken",
                format!("There is already a group called {name}."),
                Some("name"),
            ),
            Refused::NoSuchGrant => (
                "vault_not_shared",
                "This Vault is not shared with them any more.".to_string(),
                None,
            ),
            Refused::NoService => (
                "no_sign_in_service",
                "No outside sign-in service is connected to this Hatchdoor. Sign in with your password.".to_string(),
                None,
            ),
            Refused::ServiceSetOnServer => (
                "set_on_the_server",
                "The sign-in service comes from the server's settings file, which always wins. To change it, edit that file and restart Hatchdoor.".to_string(),
                None,
            ),
            Refused::HasAService(name) => (
                "sign_in_service_there",
                format!("{name} is connected already."),
                None,
            ),
            Refused::NothingThere(address) => (
                "no_sign_in_service_there",
                format!("Nothing answered at {address}. Check the address, and that this server can reach it."),
                Some("address"),
            ),
            Refused::NoServiceThere(address) => (
                "no_sign_in_service_there",
                format!("Something answered at {address}, but not as a sign-in service. Check the address. The server's log says more."),
                Some("address"),
            ),
            Refused::ServiceIsElsewhere(other) => (
                "sign_in_service_elsewhere",
                format!("The service there says that its address is {other}. Type that one."),
                Some("address"),
            ),
            Refused::ServiceDown(name) => (
                "sign_in_service_down",
                format!("Hatchdoor can't reach {name} right now. If you have a password, you can use it here."),
                None,
            ),
            Refused::ServiceNotTrusted(name) => (
                "sign_in_service_answer",
                format!("{name} gave an answer Hatchdoor can't use. Ask an admin to look at the server's log. If you have a password, you can use it here."),
                None,
            ),
            Refused::ServiceRefusesAddress(name) => (
                "sign_in_service_refuses_address",
                format!("{name} doesn't accept sign-ins from this Hatchdoor's address yet. An admin has to allow it at {name}. If you have a password, you can use it here."),
                None,
            ),
            Refused::ServiceRefused(name) => (
                "sign_in_service_refused",
                format!("{name} didn't sign you in. Try again. If you have a password, you can use it here."),
                None,
            ),
            Refused::DeadTrip => (
                "sign_in_trip_ended",
                "That took too long, or it began in another window. Try again.".to_string(),
                None,
            ),
            Refused::AccountTaken(name) => (
                "account_taken",
                format!("That {name} account already belongs to someone here. Sign in there with your own account."),
                None,
            ),
            Refused::AccountTakenOnALink(name) => (
                "account_taken",
                format!("That {name} account already belongs to someone here. Sign in there with your own account, or choose a password."),
                None,
            ),
            Refused::TiedAlready(name) => (
                "tied_already",
                format!("You connected an account at {name} already. Remove that one first."),
                None,
            ),
            Refused::NoTie => (
                "no_tie",
                "Your account there is removed already.".to_string(),
                None,
            ),
            Refused::TooManyTries(_) => (
                "too_many_tries",
                "Too many wrong tries. Wait a moment, then try again. Nobody gets locked out.".to_string(),
                None,
            ),
            Refused::Damaged => (
                "people_files_damaged",
                "Nobody can sign in right now. Ask the person who runs this Hatchdoor to look at its log.".to_string(),
                None,
            ),
            Refused::KeyTooLow { has, needs } => {
                ("vault_access_too_low", key_stops_short(*has, *needs), None)
            }
            Refused::NotForAKey => (
                "not_for_an_agent_key",
                "Your agent key cannot do this. An admin does it in the web app: whether someone is an admin, how an admin signs in, any admin key, the keys of an admin you do not work for, the files of a removed Vault, and removing the person picked for a public demo.".to_string(),
                None,
            ),
            Refused::DemoPersonSetOnServer => (
                "demo_person_set_on_server",
                "The person for a public demo is set on the server, with HATCHDOOR_DEMO_PERSON. Change it there.".to_string(),
                None,
            ),
            Refused::Demo => ("demo_read_only", DEMO_CHANGES_NOTHING.to_string(), None),
            Refused::Failed(error) => {
                tracing::error!("A change to who can sign in failed: {error}");
                (
                    "internal_error",
                    "Hatchdoor could not save that. Its log says why.".to_string(),
                    None,
                )
            }
        };
        Told {
            code,
            message,
            field,
        }
    }
}
