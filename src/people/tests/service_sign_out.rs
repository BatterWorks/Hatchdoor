//! The outside sign-in service says that someone signed out there (ADR-58
//! decision 13), through the assembled router and against a stand-in for it.

use super::managing::{answered, joined};
use super::own_page::{Browser, CHROME};
use super::sign_in_service::{
    CODE, LEAVE, RETURN, arrives, connected, prove_as_joined, ties, trip,
};
use super::stand_in_service::{AccountThere, StandIn, lotte, robin, token};
use super::*;

const SIGNED_OUT: &str = "/auth/signed-out";
const TAKEN: StatusCode = StatusCode::OK;
const REFUSED: StatusCode = StatusCode::BAD_REQUEST;
/// Pocket ID sends the message again after this one, and never after the other.
const LATER: StatusCode = StatusCode::SERVICE_UNAVAILABLE;

/// What the service gets for `text` as its message.
async fn told(instance: &TestInstance, text: &str) -> StatusCode {
    let request = Request::post(SIGNED_OUT)
        .header("host", "localhost")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("more=1&logout_token={text}")))
        .expect("request");
    let answer = send(&instance.app, request).await;
    assert_eq!(answer.headers()["cache-control"], "no-store");
    answer.status()
}

/// The service signs a message about `named` now, and sends it.
async fn tells(instance: &TestInstance, service: &StandIn, named: Value) -> StatusCode {
    let claims = service.message(instance.now(), named);
    told(instance, &token(&claims, true)).await
}

/// Another browser, signed in as `account` with the service's code `session`.
async fn comes_in(
    instance: &TestInstance,
    service: &StandIn,
    account: &AccountThere,
    session: &'static str,
) -> Browser {
    let mut browser = Browser::at(instance, "192.168.1.30", CHROME);
    let account = account.in_session(session);
    service.is_at(instance.now());
    let state = arrives(&mut browser, service, &account).await;
    assert_eq!(state, "signed_in");
    browser
}

#[tokio::test]
async fn a_message_ends_the_sign_in_it_names_or_all_of_a_person_and_nothing_else() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    let (_, mut nora) = joined(&instance, &mut admin, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    ties(&mut nora, &service, &lotte()).await;
    super::agent_keys::flip(&mut admin, &instance, super::agent_keys::CONNECT, "true").await;
    let (_, key) = super::agent_keys::make_at(
        &mut admin,
        &instance,
        FIRST_KEY,
        super::agent_keys::KEYS,
        super::agent_keys::asked("Reader", "read"),
    )
    .await;
    let mut noras = comes_in(&instance, &service, &lotte(), "noras").await;
    let mut phone = comes_in(&instance, &service, &robin(), "phone").await;
    let mut tablet = comes_in(&instance, &service, &robin(), "tablet").await;
    let mut desk = comes_in(&instance, &service, &robin(), "desk").await;

    let before = activity(&data).len();
    let named = json!({"sub": robin().id, "sid": "phone"});
    assert_eq!(tells(&instance, &service, named).await, TAKEN);
    assert!(!phone.is_in().await);
    assert!(tablet.is_in().await && desk.is_in().await);
    let only_the_code = json!({"sid": "tablet"});
    assert_eq!(tells(&instance, &service, only_the_code).await, TAKEN);
    assert!(!tablet.is_in().await && desk.is_in().await);

    instance.advance(Duration::from_secs(1));
    let mut tablet = comes_in(&instance, &service, &robin(), "tablet again").await;
    let person = json!({"sub": robin().id});
    assert_eq!(tells(&instance, &service, person).await, TAKEN);
    assert!(!tablet.is_in().await && !desk.is_in().await);
    // What came in with a password, whoever else did, and an agent.
    assert!(admin.is_in().await && nora.is_in().await && noras.is_in().await);
    let received = super::agent_keys::received(&instance.app, &key).await;
    assert_eq!(received, StatusCode::OK);

    let ended: Vec<_> = (activity(&data).split_off(before).into_iter())
        .filter(|entry| entry["action"] != "signed_in")
        .map(|entry| {
            assert_eq!(entry["actor"], json!({"server": true}));
            assert_eq!(entry["way_in"], "service");
            assert_eq!(entry["service"], "Pocket ID");
            assert_eq!(entry["person"]["sign_in_name"], FIRST_ADMIN);
            let devices = entry["signed_out"].as_array().expect("devices").len();
            (entry["action"].clone(), devices)
        })
        .collect();
    let one = |devices| (json!("person_signed_out"), devices);
    assert_eq!(ended, [one(1), one(1), one(2)]);
    instance.stop().await;
}

#[tokio::test]
async fn a_message_twice_or_out_of_order_ends_the_same_sign_ins_once() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    // As for an account that is disabled there: one names the open sign-in and
    // one the person alone.
    for (person_first, session, next) in [(false, "phone", "tablet"), (true, "desk", "laptop")] {
        let mut phone = comes_in(&instance, &service, &robin(), session).await;
        let mut messages = [
            json!({"sub": robin().id, "sid": session}),
            json!({"sub": robin().id}),
        ]
        .map(|named| token(&service.message(instance.now(), named), true));
        if person_first {
            messages.reverse();
        }
        let before = activity(&data).len();
        for text in messages.iter().chain(&messages) {
            assert_eq!(told(&instance, text).await, TAKEN);
            assert!(!phone.is_in().await);
        }
        assert_eq!(activity(&data).len(), before + 1);
        // Back in, a message from before does not count again, and neither does
        // one from before that comes only now.
        let late = token(
            &service.message(instance.now(), json!({"sub": robin().id})),
            true,
        );
        instance.advance(Duration::from_secs(1));
        let mut phone = comes_in(&instance, &service, &robin(), next).await;
        for text in messages.iter().chain([&late]) {
            assert_eq!(told(&instance, text).await, TAKEN);
        }
        assert!(phone.is_in().await);
        instance.advance(Duration::from_secs(1));
    }
    // About nobody here.
    let before = activity(&data).len();
    let stranger = json!({"sub": "account-9", "sid": "never"});
    assert_eq!(tells(&instance, &service, stranger).await, TAKEN);
    assert_eq!(activity(&data).len(), before);
    instance.stop().await;
}

#[tokio::test]
async fn a_message_that_does_not_hold_ends_nothing() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut phone = comes_in(&instance, &service, &robin(), "phone").await;
    let named = json!({"sub": robin().id, "sid": "phone"});
    let good = service.message(instance.now(), named);
    let signed = token(&good, true);
    let parts: Vec<&str> = signed.split('.').collect();

    let forged = token(&good, false);
    let unsigned = format!("{}.{}.", parts[0], parts[1]);
    for text in [&*forged, &*unsigned, "", "a.b.c"] {
        assert_eq!(told(&instance, text).await, REFUSED, "{text}");
        clock.advance(Duration::from_secs(10));
    }
    // Made up ones do not make this server ask the service each time.
    assert_eq!(told(&instance, &forged).await, REFUSED);
    let asked = service.asked().len();
    for _ in 0..5 {
        assert_eq!(told(&instance, &forged).await, LATER);
    }
    assert_eq!(service.asked().len(), asked);
    let request = Request::post(SIGNED_OUT).header("host", "localhost");
    let empty = send(&instance.app, request.body(Body::empty()).expect("request")).await;
    assert!(empty.status().is_client_error(), "{}", empty.status());
    assert!(phone.is_in().await);

    clock.advance(Duration::from_secs(10 * 60));
    assert_eq!(told(&instance, &signed).await, REFUSED, "it ran out");
    assert!(phone.is_in().await);
    instance.stop().await;
}

/// The service signs with another key from one day to the next.
#[tokio::test]
async fn a_new_key_of_the_service_is_asked_for() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    assert_eq!(
        tells(&instance, &service, json!({"sid": "nobody"})).await,
        TAKEN
    );
    let mut phone = comes_in(&instance, &service, &robin(), "phone").await;
    clock.advance(Duration::from_secs(60));
    let claims = service.message(instance.now(), json!({"sid": "phone"}));
    service.changes_its_key();
    assert_eq!(told(&instance, &token(&claims, false)).await, TAKEN);
    assert!(!phone.is_in().await);
    // Anyone can send one that asks for the keys, so not for each of them.
    clock.advance(Duration::from_secs(9));
    let next = service.message(instance.now(), json!({"sid": "phone"}));
    assert_eq!(told(&instance, &token(&next, true)).await, LATER);
    clock.advance(Duration::from_secs(1));
    assert_eq!(told(&instance, &token(&next, true)).await, REFUSED);
    instance.stop().await;
}

/// The service sends a message again when it hears that this is a bad moment.
#[tokio::test]
async fn a_message_that_cannot_be_checked_now_is_asked_for_again() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut phone = comes_in(&instance, &service, &robin(), "phone").await;
    let text = token(
        &service.message(instance.now(), json!({"sid": "phone"})),
        true,
    );
    service.is_down(true);
    assert_eq!(told(&instance, &text).await, LATER);
    service.is_down(false);
    assert_eq!(told(&instance, &text).await, LATER, "it was asked just now");
    assert!(phone.is_in().await);
    clock.advance(Duration::from_secs(1));
    assert_eq!(told(&instance, &text).await, TAKEN);
    assert!(!phone.is_in().await);

    // The keys it has stay good while the service does not answer.
    let mut phone = comes_in(&instance, &service, &robin(), "tablet").await;
    clock.advance(Duration::from_secs(10));
    service.is_down(true);
    let forged = token(
        &service.message(instance.now(), json!({"sid": "tablet"})),
        false,
    );
    assert_eq!(told(&instance, &forged).await, LATER);
    assert_eq!(
        tells(&instance, &service, json!({"sid": "tablet"})).await,
        TAKEN
    );
    assert!(!phone.is_in().await);
    instance.stop().await;
}

/// The sign-in ends at once, and the service's next try saves that.
#[tokio::test]
async fn a_message_that_cannot_be_saved_is_asked_for_again() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut phone = comes_in(&instance, &service, &robin(), "phone").await;
    let mut tablet = Browser::at(&instance, "192.168.1.31", CHROME);
    let (_, left) = answered(&mut tablet, LEAVE, json!({})).await;
    let back = service.visit(
        left["address"].as_str().expect("address"),
        &robin().in_session("phone"),
    );
    // A folder where the sign-ins belong: nothing can take its place.
    let file = state_file(&data, "sign-ins.json");
    let kept = std::fs::read(&file).expect("read");
    std::fs::remove_file(&file).expect("remove");
    std::fs::create_dir_all(file.join("in the way")).expect("folder");
    for _ in 0..2 {
        let answer = tells(&instance, &service, json!({"sid": "phone"})).await;
        assert_eq!(answer, LATER);
        assert!(!phone.is_in().await);
    }
    std::fs::remove_dir_all(&file).expect("remove");
    std::fs::write(&file, kept).expect("write");
    // It holds all the same for one that is being made.
    let (_, answer) = answered(&mut tablet, RETURN, back).await;
    assert_eq!(answer["code"], "sign_in_service_refused");
    let ends = || {
        let mut entries = activity(&data);
        entries.retain(|entry| entry["action"] == "person_signed_out");
        entries.len()
    };
    assert_eq!(ends(), 0);
    for _ in 0..2 {
        let answer = tells(&instance, &service, json!({"sid": "phone"})).await;
        assert_eq!(answer, TAKEN);
        assert_eq!(ends(), 1);
    }
    instance.stop().await;

    let instance = start(&data, &clock).await;
    phone.moves_to(&instance);
    assert!(!phone.is_in().await);
    instance.stop().await;
}

/// The service vouched for somebody, and they signed out there before their
/// browser was back here.
#[tokio::test]
async fn a_sign_in_still_being_made_does_not_outlive_the_message() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    let weak = || robin().with(json!(["otp"]));
    for (account, session, named) in [
        (robin(), "phone", json!({"sub": robin().id, "sid": "phone"})),
        (robin(), "tablet", json!({"sub": robin().id})),
        (weak(), "desk", json!({"sid": "desk"})),
    ] {
        // A service can write its statement only when Hatchdoor fetches it.
        let later = u64::from(named["sid"].is_string());
        service.is_at(instance.now() + Duration::from_secs(later));
        let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
        let (_, left) = answered(&mut phone, LEAVE, json!({})).await;
        let address = left["address"].as_str().expect("address");
        let back = service.visit(address, &account.in_session(session));
        assert_eq!(tells(&instance, &service, named).await, TAKEN);
        let (_, answer) = answered(&mut phone, RETURN, back).await;
        assert_eq!(answer["code"], "sign_in_service_refused", "{answer}");
        assert!(!phone.is_in().await);
        // The next one is another.
        instance.advance(Duration::from_secs(1));
        let mut phone = comes_in(&instance, &service, &robin(), "another").await;
        assert!(phone.is_in().await);
    }
    instance.stop().await;
}

/// Somebody who still has to give a code is on the way in with that sign-in.
#[tokio::test]
async fn a_sign_in_that_waits_for_a_code_ends_too() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    for (session, named) in [
        ("phone", json!({"sid": "phone"})),
        ("tablet", json!({"sub": robin().id})),
    ] {
        instance.advance(Duration::from_secs(1));
        service.is_at(instance.now());
        let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
        let weak = robin().with(json!(["otp"])).in_session(session);
        let (_, answer) = trip(&mut phone, &service, LEAVE, &weak).await;
        assert_eq!(answer["state"], "code_needed");
        assert_eq!(tells(&instance, &service, named).await, TAKEN);
        let given = json!({"authenticator_code": instance.next_code()});
        let (status, answer) = answered(&mut phone, CODE, given).await;
        assert_eq!(status, StatusCode::GONE, "{answer}");
        assert!(!phone.is_in().await);
    }
    instance.stop().await;
}

#[tokio::test]
async fn nothing_listens_without_a_service() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, _admin) = super::own_page::begun(&data, &stopped_clock()).await;
    let named = json!({"sub": robin().id});
    assert_eq!(tells(&instance, &service, named).await, REFUSED);
    assert_eq!(service.asked(), Vec::<String>::new());
    instance.stop().await;
}
