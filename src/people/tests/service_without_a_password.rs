//! Living without a password: adding one, removing it, the proof somebody gives
//! who has only the outside service (ADR-58 decision 6), and the way back in
//! while that is down.

use super::getting_back_in::{from_the_server, link_for};
use super::managing::{answered, invite, last_entries, people};
use super::own_page::{Browser, CHROME, FIREFOX, NEW_PASSWORD, SECOND_KEY, made, refused, said};
use super::sign_in_service::{
    LEAVE, RETURN, UNTIE, arrives, connected, edit, named, start_with, ties, trip, trip_with,
};
use super::stand_in_service::{StandIn, lotte, pairs, robin};
use super::*;
use crate::people::code_shown;

const PROVE: &str = "/api/v1/me/proof/leave";
const PASSWORD: &str = "/api/v1/me/password";
const REMOVE: &str = "/api/v1/me/password/remove";
const OTHERS: &str = "/api/v1/me/sign-ins/end-others";
const MINUTE: Duration = Duration::from_secs(60);
/// One that can stand alone.
const LONG_PASSWORD: &str = "four green herons by the water";

/// `Lotte`, who joined through the service and has nothing else.
pub(super) async fn lottes(
    instance: &TestInstance,
    admin: &mut Browser,
    service: &StandIn,
) -> Browser {
    let (_, code) = invite(admin, "Lotte").await;
    let mut phone = Browser::at(instance, "192.168.1.30", CHROME);
    let link = ("/api/v1/invite/leave", json!({ "code": code }));
    let (_, answer) = trip_with(&mut phone, service, link, &lotte()).await;
    assert_eq!(answer["state"], "signed_in", "{answer}");
    phone
}

/// Sign in at the service once more, as proof.
async fn proves(browser: &mut Browser, instance: &TestInstance, service: &StandIn) {
    let fresh = lotte().signed_in_at(instance.now());
    let proved = trip(browser, service, PROVE, &fresh).await;
    let expected = json!({"state": "proved", "service": "Pocket ID"});
    assert_eq!(proved, (StatusCode::OK, expected));
}

#[tokio::test]
async fn someone_with_the_service_only_proves_it_with_a_fresh_sign_in_there() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let mut phone = lottes(&instance, &mut laptop, &service).await;
    let needed = refused(StatusCode::FORBIDDEN, "proof_needed");
    assert_eq!(phone.change("POST", OTHERS, json!({})).await, needed);
    let typed = json!({ "proof": "123456" });
    assert_eq!(phone.change("POST", OTHERS, typed).await, needed);

    // The service is asked for a new sign-in, whoever is signed in there.
    let (_, left) = answered(&mut phone, PROVE, json!({})).await;
    let address = left["address"].as_str().expect("address").to_string();
    let asked = pairs(address.split_once('?').expect("query").1);
    assert_eq!((&*asked["prompt"], &*asked["max_age"]), ("login", "0"));

    // One from before the trip is none, however the browser changed that
    // address. Neither is one the service says nothing about, or one to come.
    instance.advance(5 * MINUTE);
    let now = instance.now();
    let not_fresh = refused(StatusCode::FORBIDDEN, "sign_in_not_fresh");
    for stale in [
        lotte().signed_in_at(now - Duration::from_secs(61)),
        lotte().signed_in_at(now + Duration::from_secs(61)),
        lotte(),
    ] {
        let (status, answer) = trip(&mut phone, &service, PROVE, &stale).await;
        let code = answer["code"].as_str().expect("code");
        assert_eq!((status, code.to_string()), not_fresh);
    }
    let not_theirs = robin().signed_in_at(now);
    let weak = lotte().signed_in_at(now).with(json!(["otp"]));
    for (account, code) in [(not_theirs, "another_account"), (weak, "proof_too_weak")] {
        let (status, answer) = trip(&mut phone, &service, PROVE, &account).await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::FORBIDDEN, &json!(code))
        );
    }
    assert_eq!(phone.change("POST", OTHERS, json!({})).await, needed);

    // The clocks of the two servers can be a minute apart.
    let behind = lotte().signed_in_at(now - MINUTE);
    let (status, answer) = trip(&mut phone, &service, PROVE, &behind).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(phone.page().await["proved_until"].is_string());
    assert_eq!(phone.change("POST", OTHERS, json!({})).await, made());
    instance.advance(16 * MINUTE);
    assert_eq!(phone.change("POST", OTHERS, json!({})).await, needed);
    instance.stop().await;
}

/// The proof belongs to the sign-in that asked for it.
#[tokio::test]
async fn a_proof_from_the_service_counts_on_the_device_it_was_asked_on() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let mut phone = lottes(&instance, &mut laptop, &service).await;
    let mut tablet = Browser::at(&instance, "192.168.1.40", FIREFOX);
    assert_eq!(arrives(&mut tablet, &service, &lotte()).await, "signed_in");
    let fresh = lotte().signed_in_at(instance.now());

    let (_, left) = answered(&mut phone, PROVE, json!({})).await;
    let back = service.visit(left["address"].as_str().expect("address"), &fresh);
    let trip = phone.cookies.iter().find(|(name, _)| name.contains("trip"));
    tablet.cookies.push(trip.expect("a trip").clone());
    assert_eq!(
        tablet.change("POST", RETURN, back).await,
        refused(StatusCode::GONE, "sign_in_trip_ended")
    );
    proves(&mut phone, &instance, &service).await;
    assert_eq!(tablet.page().await["proved_until"], Value::Null);

    // A trip that only signs in proves nothing.
    assert_eq!(arrives(&mut tablet, &service, &fresh).await, "signed_in");
    assert_eq!(tablet.page().await["proved_until"], Value::Null);

    // Someone with a code gives that.
    assert_eq!(
        laptop.change("POST", PROVE, json!({})).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_password_goes_only_while_the_service_works_and_can_come_back() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    let mut desktop = Browser::at(&instance, "203.0.113.40", CHROME);
    desktop.sign_in(&instance).await;
    laptop.prove(&instance).await;
    assert_eq!(
        laptop.change("POST", REMOVE, json!({})).await,
        refused(StatusCode::CONFLICT, "last_way_in")
    );
    ties(&mut laptop, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "signed_in");
    instance.advance(16 * MINUTE);
    assert_eq!(
        laptop.change("POST", REMOVE, json!({})).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(laptop.change("POST", REMOVE, proof).await, made());

    let page = laptop.page().await;
    assert_eq!(page["password"], Value::Null);
    // The device that came in with the password goes, as with a tie.
    assert!(!desktop.is_in().await);
    assert!(laptop.is_in().await && phone.is_in().await);
    assert_eq!(
        last_entries(&data, 1),
        [json!({
            "action": "password_removed", "actor": FIRST_ADMIN,
            "signed_out": [{"address": "203.0.113.40", "device": CHROME}],
        })]
    );
    let told = phone.news().await;
    assert!(
        told.contains(&said("password_removed", "Firefox on Linux")),
        "{told:?}"
    );
    let old = json!({"sign_in_name": FIRST_ADMIN, "password": FIRST_PASSWORD});
    assert_eq!(
        desktop.change("POST", "/api/v1/sign-in", old).await,
        refused(StatusCode::UNAUTHORIZED, "wrong_name_or_password")
    );
    assert_eq!(
        laptop.change("POST", REMOVE, json!({})).await,
        refused(StatusCode::NOT_FOUND, "no_password")
    );
    assert_eq!(
        laptop.change("POST", UNTIE, json!({})).await,
        refused(StatusCode::CONFLICT, "last_way_in")
    );
    let change = json!({"current_password": "", "new_password": NEW_PASSWORD});
    assert_eq!(
        laptop.change("PUT", PASSWORD, change).await,
        refused(StatusCode::NOT_FOUND, "no_password")
    );

    // And back.
    let new = |password: &str| json!({ "new_password": password });
    assert_eq!(
        laptop.change("POST", PASSWORD, new("short")).await,
        refused(StatusCode::UNPROCESSABLE_ENTITY, "unusable")
    );
    assert_eq!(
        laptop.change("POST", PASSWORD, new(NEW_PASSWORD)).await,
        made()
    );
    assert_eq!(
        last_entries(&data, 1),
        [json!({"action": "password_added", "actor": FIRST_ADMIN})]
    );
    assert!(phone.is_in().await);
    assert!(
        phone
            .news()
            .await
            .contains(&said("password_added", "Firefox on Linux"))
    );
    assert_eq!(
        laptop.change("POST", PASSWORD, new(NEW_PASSWORD)).await,
        refused(StatusCode::CONFLICT, "has_a_password")
    );
    let signs_in = json!({
        "sign_in_name": FIRST_ADMIN, "password": NEW_PASSWORD,
        "authenticator_code": instance.next_code(),
    });
    let (status, _) = answered(&mut desktop, "/api/v1/sign-in", signs_in).await;
    assert_eq!(status, StatusCode::OK);
    instance.stop().await;
}

#[tokio::test]
async fn a_password_stays_while_the_service_is_not_connected() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let instance = start_with(&data, &clock, &named(&service))
        .await
        .expect("start");
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let cookie = instance.set_up(data.path()).await;
    let (name, value) = cookie.split_once('=').expect("name and value");
    laptop.cookies.push((name.to_string(), value.to_string()));
    laptop.prove(&instance).await;
    let tied = trip(
        &mut laptop,
        &service,
        "/api/v1/me/sign-in-service/leave",
        &robin(),
    )
    .await;
    assert_eq!(tied.1["state"], "tied");
    instance.stop().await;

    let instance = start(&data, &clock).await;
    laptop.moves_to(&instance);
    assert_eq!(laptop.page().await["tie"]["waiting"], true);
    assert_eq!(
        laptop.change("POST", REMOVE, json!({})).await,
        refused(StatusCode::CONFLICT, "last_way_in")
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_first_password_is_as_long_as_what_stands_beside_it_asks() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let mut phone = lottes(&instance, &mut laptop, &service).await;
    let new = |password: &str| json!({ "new_password": password });
    assert_eq!(
        phone.change("POST", PASSWORD, new(NEW_PASSWORD)).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    // Excused from a code, so the password stands alone.
    let lifted = json!({"updates": {"HATCHDOOR_SECOND_STEP": "admins"}});
    let saved = laptop.ask("PATCH", "/api/settings", Some(lifted)).await;
    assert_eq!(saved.status(), StatusCode::OK);
    proves(&mut phone, &instance, &service).await;
    let short = phone.change("POST", PASSWORD, new("ten chars!")).await;
    assert_eq!(short, refused(StatusCode::UNPROCESSABLE_ENTITY, "unusable"));
    assert_eq!(
        phone.change("POST", PASSWORD, new(LONG_PASSWORD)).await,
        made()
    );

    // Nobody who forgot it is stuck: the service vouches for them too.
    instance.advance(16 * MINUTE);
    let wrong = json!({ "proof": "not that one" });
    assert_eq!(
        phone.change("POST", REMOVE, wrong).await,
        refused(StatusCode::FORBIDDEN, "wrong_proof")
    );
    proves(&mut phone, &instance, &service).await;
    assert_eq!(phone.change("POST", REMOVE, json!({})).await, made());
    instance.stop().await;
}

/// Stopping a code takes a longer password in place of one that is there. With
/// none there it would be a new way in, which the record calls something else.
#[tokio::test]
async fn someone_without_a_password_does_not_get_one_by_giving_up_a_code() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let mut phone = lottes(&instance, &mut laptop, &service).await;
    proves(&mut phone, &instance, &service).await;
    let app = json!({
        "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, instance.now()),
    });
    let added = phone.change("PUT", "/api/v1/me/authenticator", app).await;
    assert_eq!(added, made());
    let lifted = json!({"updates": {"HATCHDOOR_SECOND_STEP": "admins"}});
    let saved = laptop.ask("PATCH", "/api/settings", Some(lifted)).await;
    assert_eq!(saved.status(), StatusCode::OK);

    let alone = json!({ "new_password": LONG_PASSWORD });
    let gives_up = "/api/v1/me/authenticator/remove";
    assert_eq!(
        phone.change("POST", gives_up, alone).await,
        refused(StatusCode::NOT_FOUND, "no_password")
    );
    assert_ne!(phone.page().await["authenticator"], Value::Null);
    instance.stop().await;
}

/// A code is asked for once there is a password for it to go with.
#[tokio::test]
async fn a_password_beside_the_service_brings_the_code_at_its_first_sign_in() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let mut phone = lottes(&instance, &mut laptop, &service).await;
    let report = |report: Value| report["without_a_code"].clone();
    let security = body(laptop.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(
        report(security),
        json!([]),
        "nobody can guess what she has not"
    );
    proves(&mut phone, &instance, &service).await;
    let new = json!({ "new_password": NEW_PASSWORD });
    assert_eq!(phone.change("POST", PASSWORD, new).await, made());
    let security = body(laptop.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report(security), json!(["Lotte"]));
    let given = json!({"sign_in_name": "Lotte", "password": NEW_PASSWORD});
    let mut tablet = Browser::at(&instance, "192.168.1.40", FIREFOX);
    assert_eq!(
        tablet.change("POST", "/api/v1/sign-in", given).await,
        refused(StatusCode::UNAUTHORIZED, "authenticator_setup_needed")
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_reset_link_gives_a_password_and_leaves_the_tie() {
    let data = data_folder();
    // At the machine's own time, which the command on the server goes by.
    let clock = Clock::stopped_at(std::time::SystemTime::now());
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    drop(lottes(&instance, &mut laptop, &service).await);
    let id = body(laptop.ask("GET", "/api/v1/people", None).await).await["people"][1]["id"].clone();
    let from_an_admin = link_for(&mut laptop, &instance, id.as_str().expect("id")).await;
    // An admin with the service only has the command on the server.
    ties(&mut laptop, &service, &robin()).await;
    assert_eq!(laptop.change("POST", REMOVE, json!({})).await, made());
    instance.stop().await;
    edit(&data, "people.json", |people| {
        people["people"][0]["authenticator"] = Value::Null;
    });
    let instance = start(&data, &clock).await;
    let from_the_server = from_the_server(&data, FIRST_ADMIN);

    for (name, link) in [("Lotte", from_an_admin), (FIRST_ADMIN, from_the_server)] {
        let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
        let about = answered(&mut phone, "/api/v1/reset/check", json!({ "code": link })).await;
        assert_eq!(about.1["authenticator_code_needed"], false, "{name}");
        let chosen = json!({
            "code": link, "password": NEW_PASSWORD, "authenticator_key": SECOND_KEY,
            "authenticator_code": code_shown(SECOND_KEY, instance.now()),
        });
        let (status, answer) = answered(&mut phone, "/api/v1/reset", chosen).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let page = phone.page().await;
        assert_eq!(page["sign_in_name"], name);
        assert!(page["password"].is_object());
        assert_eq!(page["tie"]["waiting"], false);
        // It is theirs to keep, or to remove again.
        let account = if name == "Lotte" { lotte() } else { robin() };
        assert_eq!(arrives(&mut phone, &service, &account).await, "signed_in");
        instance.advance(Duration::from_secs(30));
        let proof = json!({ "proof": code_shown(SECOND_KEY, instance.now()) });
        assert_eq!(phone.change("POST", REMOVE, proof).await, made());
    }
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    assert_eq!(arrives(&mut laptop, &service, &robin()).await, "signed_in");
    assert_eq!(people(&mut laptop).await.len(), 2);
    assert_eq!(
        trip(&mut laptop, &service, LEAVE, &lotte()).await.0,
        StatusCode::OK
    );
    instance.stop().await;
}
