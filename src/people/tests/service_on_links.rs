//! Choosing the outside sign-in service on a setup link or an invite link
//! (ADR-58 decisions 1, 4 and 13), against a stand-in for the service.

use super::managing::{answered, invite, last_entries, people};
use super::own_page::{Browser, CHROME, FIREFOX, SECOND_KEY, made, refused};
use super::sign_in_service::{CODE, RETURN, connected, named, start_with, ties, trip_with};
use super::stand_in_service::{AccountThere, StandIn, lotte, robin};
use super::*;
use crate::people::code_shown;

const SETUP: &str = "/api/v1/setup/leave";
const INVITE: &str = "/api/v1/invite/leave";
const HOUR: Duration = Duration::from_secs(60 * 60);

fn setup_with(data: &TempDir) -> Value {
    let code = setup_code(data.path(), "setup-link.txt");
    json!({ "code": code, "sign_in_name": FIRST_ADMIN })
}

/// What someone sends who gives their app the key of [`SECOND_KEY`].
fn app_at(instance: &TestInstance) -> Value {
    let code = code_shown(SECOND_KEY, instance.now());
    json!({ "authenticator_key": SECOND_KEY, "authenticator_code": code })
}

#[tokio::test]
async fn a_first_admin_sets_up_through_the_service_and_holds_no_password_and_no_code() {
    let data = data_folder();
    let service = StandIn::start();
    let instance = start_with(&data, &stopped_clock(), &named(&service))
        .await
        .expect("start");
    // What the setup page offers it by.
    let before = session(&instance.app, None).await;
    assert_eq!(before["state"], "not_set_up");
    assert_eq!(before["sign_in_service"], "127.0.0.1");
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let link = setup_with(&data);
    let (status, answer) = trip_with(&mut laptop, &service, (SETUP, link.clone()), &robin()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["state"], "signed_in");
    assert_eq!(answer["person"]["sign_in_name"], FIRST_ADMIN);
    assert_eq!(answer["person"]["admin"], true);
    assert!(laptop.is_in().await);
    let page = laptop.page().await;
    assert_eq!(page["password"], Value::Null);
    assert_eq!(page["authenticator"], Value::Null);
    assert_eq!(page["tie"]["account"], "robin.k");
    assert_eq!(page["sign_ins"][0]["way_in"], "service");
    assert_eq!(
        last_entries(&data, 1),
        [json!({
            "action": "setup_finished", "actor": FIRST_ADMIN, "service": page["tie"]["service"],
        })]
    );
    // The link is spent, for either way in.
    let mut other = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(
        other.change("POST", SETUP, link).await,
        refused(StatusCode::GONE, "setup_link_dead")
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_first_admin_with_a_weak_sign_in_there_sets_up_a_code() {
    let data = data_folder();
    let service = StandIn::start();
    let instance = start_with(&data, &stopped_clock(), &named(&service))
        .await
        .expect("start");
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let weak = robin().with(json!(["otp"]));
    let link = setup_with(&data);
    let (_, answer) = trip_with(&mut laptop, &service, (SETUP, link), &weak).await;
    assert_eq!(answer["state"], "code_needed", "{answer}");
    assert_eq!(answer["sign_in_name"], FIRST_ADMIN);
    assert!(answer["authenticator"]["key"].is_string());
    // Nobody is on file yet.
    assert_eq!(session(&instance.app, None).await["state"], "not_set_up");
    assert_eq!(
        laptop.change("POST", CODE, json!({})).await,
        refused(StatusCode::UNAUTHORIZED, "authenticator_setup_needed")
    );

    let (status, _) = answered(&mut laptop, CODE, app_at(&instance)).await;
    assert_eq!(status, StatusCode::OK);
    let page = laptop.page().await;
    assert_eq!(page["admin"], true);
    assert_eq!(page["password"], Value::Null);
    assert!(page["authenticator"].is_object() && page["tie"].is_object());
    instance.stop().await;
}

#[tokio::test]
async fn an_invited_person_who_picks_the_service_is_in_until_a_day_without_use() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let (_, code) = invite(&mut laptop, "Lotte").await;
    let link = json!({ "code": code });
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let (_, about) = answered(&mut phone, "/api/v1/invite/check", link.clone()).await;
    assert_eq!(about["sign_in_service"], "Pocket ID");
    let (status, answer) = trip_with(&mut phone, &service, (INVITE, link.clone()), &lotte()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["state"], "signed_in");
    assert_eq!(answer["person"]["sign_in_name"], "Lotte");
    let page = phone.page().await;
    assert_eq!(page["password"], Value::Null);
    assert_eq!(page["authenticator"], Value::Null);
    assert_eq!(page["tie"]["account"], "lotte");
    assert_eq!(page["sign_ins"][0]["kept"], false);
    assert_eq!(
        last_entries(&data, 1),
        [json!({"action": "invite_used", "actor": "Lotte", "service": "Pocket ID"})]
    );
    assert_eq!(
        phone.change("POST", INVITE, link).await,
        refused(StatusCode::GONE, "invite_link_dead")
    );

    instance.advance(23 * HOUR);
    assert!(phone.is_in().await);
    instance.advance(23 * HOUR);
    assert!(phone.is_in().await, "it was used an hour before");
    instance.advance(24 * HOUR);
    assert!(!phone.is_in().await);
    instance.stop().await;
}

#[tokio::test]
async fn an_invited_person_with_a_weak_sign_in_adds_a_code_unless_an_admin_excused_them() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let weak = lotte().with(json!(["pwd"]));
    let (_, code) = invite(&mut laptop, "Lotte").await;
    let link = json!({ "code": code });
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let (_, answer) = trip_with(&mut phone, &service, (INVITE, link.clone()), &weak).await;
    assert_eq!(answer["state"], "code_needed");
    assert_eq!(answer["sign_in_name"], "Lotte");
    assert_eq!(people(&mut laptop).await[1]["tie"], Value::Null, "not yet");
    // Asking to stay signed in here is no use: nobody was asked.
    let mut given = app_at(&instance);
    given["keep_signed_in"] = json!(true);
    let (status, _) = answered(&mut phone, CODE, given).await;
    assert_eq!(status, StatusCode::OK);
    let page = phone.page().await;
    assert!(page["authenticator"].is_object());
    assert_eq!(page["sign_ins"][0]["kept"], false);

    laptop.prove(&instance).await;
    let lifted = json!({"updates": {"HATCHDOOR_SECOND_STEP": "admins"}});
    let saved = laptop.ask("PATCH", "/api/settings", Some(lifted)).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let (_, code) = invite(&mut laptop, "Bram").await;
    let bram = AccountThere::new("account-3", "bram", "pwd");
    let mut tablet = Browser::at(&instance, "192.168.1.40", CHROME);
    let link = (INVITE, json!({ "code": code }));
    let (_, answer) = trip_with(&mut tablet, &service, link, &bram).await;
    assert_eq!(answer["state"], "signed_in", "{answer}");
    assert_eq!(tablet.page().await["authenticator"], Value::Null);
    instance.stop().await;
}

#[tokio::test]
async fn an_account_somebody_has_and_a_link_that_ended_make_nobody() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut laptop, &service, &robin()).await;
    let (id, code) = invite(&mut laptop, "Lotte").await;
    let link = json!({ "code": code });
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    for taken in [robin(), robin().with(json!(["otp"]))] {
        let trip = trip_with(&mut phone, &service, (INVITE, link.clone()), &taken);
        let (status, answer) = trip.await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(answer["code"], "account_taken");
    }
    assert!(!phone.is_in().await);

    // Cancelled while they were at the service, and while they set up a code.
    let weak = lotte().with(json!(["otp"]));
    let (_, answer) = trip_with(&mut phone, &service, (INVITE, link.clone()), &weak).await;
    assert_eq!(answer["state"], "code_needed");
    let (_, left) = answered(&mut laptop, INVITE, link).await;
    let back = service.visit(left["address"].as_str().expect("address"), &lotte());
    let again = format!("/api/v1/people/{id}/invite");
    let (status, _) = answered(&mut laptop, &again, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        laptop.change("POST", RETURN, back).await,
        refused(StatusCode::GONE, "invite_link_dead")
    );
    assert_eq!(
        phone.change("POST", CODE, app_at(&instance)).await,
        refused(StatusCode::GONE, "invite_link_dead")
    );
    assert_eq!(
        laptop.change("POST", "/api/v1/me/proof", json!({})).await,
        made(),
        "the admin stayed who they were"
    );
    instance.stop().await;
}

/// The browser keeps no code of a link, and a restart ends the trip.
#[tokio::test]
async fn a_trip_from_a_link_is_remembered_here_and_nowhere_else() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    let (_, code) = invite(&mut laptop, "Lotte").await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let (_, left) = answered(&mut phone, INVITE, json!({ "code": code })).await;
    let address = left["address"].as_str().expect("address");
    let decoded = |value: &str| {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(value);
        String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
    };
    for (_, value) in &phone.cookies {
        assert!(!value.contains(&code) && !decoded(value).contains(&code));
    }
    assert!(!address.contains(&code));
    let back = service.visit(address, &lotte());
    instance.stop().await;
    let instance = start(&data, &clock).await;
    phone.moves_to(&instance);
    assert_eq!(
        phone.change("POST", RETURN, back).await,
        refused(StatusCode::GONE, "sign_in_trip_ended")
    );
    instance.stop().await;
}

#[tokio::test]
async fn nobody_pushes_out_the_trip_of_somebody_else() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let (_, code) = invite(&mut laptop, "Lotte").await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let (_, left) = answered(&mut phone, INVITE, json!({ "code": code })).await;
    let back = service.visit(left["address"].as_str().expect("address"), &lotte());
    let (_, others) = invite(&mut laptop, "Bram").await;
    let mut tablet = Browser::at(&instance, "192.168.1.31", CHROME);
    for _ in 0..100 {
        let (status, _) = answered(&mut tablet, INVITE, json!({ "code": others })).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, answer) = answered(&mut phone, RETURN, back).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["state"], "signed_in");
    instance.stop().await;
}
