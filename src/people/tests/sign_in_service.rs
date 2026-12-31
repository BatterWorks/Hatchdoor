//! The outside sign-in service (ADR-58 decisions 13, 14 and 17), through the
//! assembled router and against a stand-in for the service.

use super::managing::{answered, joined, last_entries, own_id, people};
use super::own_page::{
    Browser, CHROME, FIREFOX, NEW_PASSWORD, SECOND_KEY, begun, made, refused, said,
};
use super::stand_in_service::{
    AccountThere, CLIENT_ID, CLIENT_SECRET, Quirk, StandIn, pairs, robin,
};
use super::*;
use crate::people::code_shown;
use crate::server::StartRefused;

pub(super) const LEAVE: &str = "/api/v1/sign-in-service/leave";
pub(super) const RETURN: &str = "/api/v1/sign-in-service/return";
pub(super) const CODE: &str = "/api/v1/sign-in-service/code";
const TIE: &str = "/api/v1/me/sign-in-service/leave";
pub(super) const UNTIE: &str = "/api/v1/me/sign-in-service/remove";
pub(super) const CONNECT: &str = "/api/v1/security/sign-in-service";
const DIRECT: &str = "/api/v1/security/sign-in-service/direct";
const FILE: &str = "sign-in-service.json";

pub(super) fn form(service: &StandIn) -> Value {
    json!({
        "name": "Pocket ID",
        "address": service.url,
        "client_id": CLIENT_ID,
        "client_secret": CLIENT_SECRET,
    })
}

/// An instance with `service` connected in the web app and its first admin
/// signed in at home, who just proved that it is them.
pub(super) async fn connected(
    data: &TempDir,
    clock: &Clock,
    service: &StandIn,
) -> (TestInstance, Browser) {
    let (instance, mut admin) = begun(data, clock).await;
    admin.prove(&instance).await;
    assert_eq!(admin.change("POST", CONNECT, form(service)).await, made());
    (instance, admin)
}

/// Go to the service from `uri`, sign in there as `account` and come back.
pub(super) async fn trip(
    browser: &mut Browser,
    service: &StandIn,
    uri: &str,
    account: &AccountThere,
) -> (StatusCode, Value) {
    trip_with(browser, service, (uri, json!({})), account).await
}

/// [`trip`] with something to send along at the departure.
pub(super) async fn trip_with(
    browser: &mut Browser,
    service: &StandIn,
    (uri, sent): (&str, Value),
    account: &AccountThere,
) -> (StatusCode, Value) {
    let (status, left) = answered(browser, uri, sent).await;
    assert_eq!(status, StatusCode::OK, "{left}");
    let back = service.visit(left["address"].as_str().expect("address"), account);
    answered(browser, RETURN, back).await
}

/// Connect `account` to whoever is signed in to `browser`.
pub(super) async fn ties(browser: &mut Browser, service: &StandIn, account: &AccountThere) {
    let tied = trip(browser, service, TIE, account).await;
    let expected = json!({"state": "tied", "service": "Pocket ID"});
    assert_eq!(tied, (StatusCode::OK, expected));
}

/// The state a trip to sign in ended in, or the code of the refusal.
pub(super) async fn arrives(
    browser: &mut Browser,
    service: &StandIn,
    account: &AccountThere,
) -> String {
    let (_, answer) = trip(browser, service, LEAVE, account).await;
    let told = answer.get("state").or(answer.get("code"));
    told.and_then(Value::as_str).expect("state").to_string()
}

fn on_file(data: &TempDir, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(state_file(data, name)).expect("file")).expect("JSON")
}

pub(super) fn edit(data: &TempDir, name: &str, change: impl FnOnce(&mut Value)) {
    let mut contents = on_file(data, name);
    change(&mut contents);
    std::fs::write(state_file(data, name), contents.to_string()).expect("write");
}

/// The environment that names `service`.
pub(super) fn named(service: &StandIn) -> Vec<(&'static str, String)> {
    vec![
        ("HATCHDOOR_SIGN_IN_SERVICE_URL", format!("{}/", service.url)),
        ("HATCHDOOR_SIGN_IN_SERVICE_CLIENT_ID", CLIENT_ID.to_string()),
        (
            "HATCHDOOR_SIGN_IN_SERVICE_CLIENT_SECRET",
            CLIENT_SECRET.to_string(),
        ),
    ]
}

pub(super) async fn start_with(
    data: &TempDir,
    clock: &Clock,
    settings: &[(&'static str, String)],
) -> Result<TestInstance, StartRefused> {
    let settings = settings.iter().map(|(key, it)| (*key, it.as_str()));
    // As [`start`] has it, so that only the service differs.
    let settings: Vec<_> = settings.chain([WITH_A_PROXY]).collect();
    TestInstance::start(data.path(), &settings, clock).await
}

#[tokio::test]
async fn a_tied_person_signs_in_and_a_stranger_gets_the_page_and_no_person() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut laptop, &service, &robin()).await;

    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let session = body(phone.ask("GET", "/api/v1/session", None).await).await;
    assert_eq!(session["sign_in_service"], "Pocket ID");
    let (status, answer) = trip(&mut phone, &service, LEAVE, &robin()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["state"], "signed_in");
    assert_eq!(answer["person"]["sign_in_name"], FIRST_ADMIN);
    // An admin, whom a sign-in without a second step opens nothing for.
    assert!(phone.is_in().await);
    let entry = activity(&data).pop().expect("entry");
    assert_eq!(entry["action"], "signed_in");
    assert_eq!(entry["way_in"], "service");
    // What its sign-out message will name.
    let sign_ins = on_file(&data, "sign-ins.json");
    let through = &sign_ins["sign_ins"][1]["through"];
    let expected = json!({"service": service.url, "account": "account-1", "session": "sid-of-account-1", "issued_at": 1_800_000_000, "strong": true});
    assert_eq!(*through, expected);

    let before = on_file(&data, "people.json");
    let mut wims = Browser::at(&instance, "192.168.1.40", CHROME);
    let wim = AccountThere::new("account-2", "wim.k", "phr");
    let answer = trip(&mut wims, &service, LEAVE, &wim).await;
    let stranger = json!({"state": "stranger", "service": "Pocket ID", "account": "wim.k"});
    assert_eq!(answer, (StatusCode::OK, stranger));
    assert!(!wims.is_in().await);
    assert_eq!(on_file(&data, "people.json"), before, "no person was made");
    instance.stop().await;
}

#[tokio::test]
async fn an_account_tied_to_someone_else_is_refused() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut laptop, &service, &robin()).await;
    let (_, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;

    let (status, answer) = trip(&mut nora, &service, TIE, &robin()).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::CONFLICT, &json!("account_taken"))
    );
    assert_eq!(
        answer["error"],
        "That Pocket ID account already belongs to someone here. Sign in there with your own \
         account."
    );
    assert_eq!(nora.page().await["tie"], Value::Null);
    // Robin has theirs still.
    assert_eq!(arrives(&mut nora, &service, &robin()).await, "signed_in");
    assert_eq!(nora.page().await["sign_in_name"], FIRST_ADMIN);
    instance.stop().await;
}

/// Whoever joined with [`joined`] proves that it is them.
pub(super) async fn prove_as_joined(browser: &mut Browser, instance: &TestInstance) {
    instance.advance(Duration::from_secs(30));
    let code = code_shown(SECOND_KEY, instance.now());
    let proof = json!({ "proof": code });
    assert_eq!(
        browser.change("POST", "/api/v1/me/proof", proof).await,
        made()
    );
}

/// The stand-in gives every account the same email address, and here the same
/// name too.
#[tokio::test]
async fn two_accounts_with_one_name_and_email_address_stay_two() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let twin = AccountThere::new("account-9", "robin.k", "phr");
    ties(&mut laptop, &service, &robin()).await;

    let mut other = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut other, &service, &twin).await, "stranger");
    let (_, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    ties(&mut nora, &service, &twin).await;
    for (account, name) in [(robin(), FIRST_ADMIN), (twin, "Nora")] {
        assert_eq!(arrives(&mut other, &service, &account).await, "signed_in");
        assert_eq!(other.page().await["sign_in_name"], name);
    }
    let kept = on_file(&data, "people.json").to_string();
    assert!(!kept.contains("example.org"), "no email address or picture");
    instance.stop().await;
}

#[tokio::test]
async fn a_strong_word_skips_the_code_and_any_other_asks_for_it() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut laptop, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    for strong in [
        json!(["phr"]),
        json!(["phrh"]),
        json!(["pwd", "mfa"]),
        json!("mfa"),
    ] {
        let state = arrives(&mut phone, &service, &robin().with(strong.clone())).await;
        assert_eq!(state, "signed_in", "{strong}");
    }
    phone.cookies.clear();
    for weak in [
        json!(["otp"]),
        json!(["pwd"]),
        json!(["user"]),
        json!(["PHR"]),
        json!(["never-heard-of"]),
        json!([]),
        json!([{"mfa": true}]),
        Value::Null,
    ] {
        let (_, answer) = trip(&mut phone, &service, LEAVE, &robin().with(weak.clone())).await;
        assert_eq!(answer["state"], "code_needed", "{weak}");
        assert_eq!(answer["sign_in_name"], FIRST_ADMIN);
        assert_eq!(answer["authenticator"], Value::Null);
        assert!(!phone.is_in().await, "{weak}");
    }

    let wrong = phone
        .change("POST", CODE, json!({"authenticator_code": "000000"}))
        .await;
    assert_eq!(
        wrong,
        refused(StatusCode::UNAUTHORIZED, "wrong_authenticator_code")
    );
    let none = phone.change("POST", CODE, json!({})).await;
    assert_eq!(
        none,
        refused(StatusCode::UNAUTHORIZED, "authenticator_code_needed")
    );
    assert!(!phone.is_in().await);
    let given = json!({"authenticator_code": instance.next_code(), "keep_signed_in": true});
    let (status, answer) = answered(&mut phone, CODE, given).await;
    assert_eq!(
        (status, &answer["state"]),
        (StatusCode::OK, &json!("signed_in"))
    );
    assert!(phone.is_in().await);

    // Without the cookie of that trip a code opens nothing, and neither does
    // one that waited too long.
    let late = json!({"authenticator_code": instance.next_code()});
    assert_eq!(
        phone.change("POST", CODE, late).await,
        refused(StatusCode::GONE, "sign_in_trip_ended")
    );
    let weak = robin().with(json!(["otp"]));
    assert_eq!(arrives(&mut phone, &service, &weak).await, "code_needed");
    instance.advance(Duration::from_secs(10 * 60));
    let late = json!({"authenticator_code": instance.next_code()});
    assert_eq!(
        phone.change("POST", CODE, late).await,
        refused(StatusCode::GONE, "sign_in_trip_ended")
    );
    instance.stop().await;
}

#[tokio::test]
async fn someone_with_no_app_adds_one_after_a_weak_word_unless_the_rule_lets_them_off() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    let (id, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    let account = AccountThere::new("account-2", "nora", "otp");
    ties(&mut nora, &service, &account).await;
    let lost = format!("/api/v1/people/{id}/authenticator/remove");
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(laptop.change("POST", &lost, proof).await, made());

    let (_, answer) = trip(&mut nora, &service, LEAVE, &account).await;
    assert_eq!(answer["state"], "code_needed");
    let key = answer["authenticator"]["key"]
        .as_str()
        .expect("a key")
        .to_string();
    let code = code_shown(&key.replace(' ', ""), instance.now());
    let given = json!({"authenticator_key": key, "authenticator_code": code});
    let (status, _) = answered(&mut nora, CODE, given).await;
    assert_eq!(status, StatusCode::OK);
    assert!(nora.is_in().await);
    assert!(nora.page().await["authenticator"].is_object());

    // Let off, with no app on file, the same word is enough. With an app it
    // still takes a code.
    let lifted = json!({
        "updates": {"HATCHDOOR_SECOND_STEP": "admins"}, "proof": instance.next_code(),
    });
    let saved = laptop.ask("PATCH", "/api/settings", Some(lifted)).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(arrives(&mut nora, &service, &account).await, "code_needed");
    let gone = json!({ "proof": instance.next_code() });
    assert_eq!(laptop.change("POST", &lost, gone).await, made());
    assert_eq!(arrives(&mut nora, &service, &account).await, "signed_in");
    assert!(nora.is_in().await);
    instance.stop().await;
}

#[tokio::test]
async fn the_tie_shows_its_account_name_or_that_it_is_connected() {
    let data = data_folder();
    // Its ID token holds no name, which the other endpoint has.
    let service = StandIn::with(Quirk::NameApart);
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let page = laptop.page().await;
    assert_eq!(
        (&page["tie"], &page["sign_in_service"]),
        (&Value::Null, &json!("Pocket ID"))
    );
    ties(&mut laptop, &service, &robin()).await;
    let shown = json!({"service": "Pocket ID", "account": "robin.k", "waiting": false});
    assert_eq!(laptop.page().await["tie"], shown);
    assert_eq!(people(&mut laptop).await[0]["tie"], shown);

    // Refreshed at each sign-in, and gone once it is hidden there.
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let renamed = AccountThere::new("account-1", "bob\u{202e}by", "phr");
    assert_eq!(arrives(&mut phone, &service, &renamed).await, "signed_in");
    assert_eq!(phone.page().await["tie"]["account"], "bobby");
    let hidden = AccountThere {
        name: None,
        ..robin()
    };
    assert_eq!(arrives(&mut phone, &service, &hidden).await, "signed_in");
    assert_eq!(
        phone.page().await["tie"],
        json!({"service": "Pocket ID", "waiting": false})
    );
    // Nora reads no one else's.
    let (_, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    assert_eq!(people(&mut nora).await[0].get("tie"), None);
    instance.stop().await;
}

#[tokio::test]
async fn removing_a_tie_signs_out_what_came_in_through_it_and_is_told_and_recorded() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    let mut desktop = Browser::at(&instance, "203.0.113.40", CHROME);
    desktop.sign_in(&instance).await;
    assert_eq!(
        laptop.change("POST", UNTIE, json!({})).await,
        refused(StatusCode::NOT_FOUND, "no_tie")
    );
    ties(&mut laptop, &service, &robin()).await;
    assert_eq!(
        last_entries(&data, 1),
        [json!({"action": "tie_made", "actor": FIRST_ADMIN, "service": "Pocket ID"})]
    );
    assert_eq!(desktop.news().await, [said("tie_made", "Firefox on Linux")]);
    assert_eq!(desktop.page().await["notices"][0]["service"], "Pocket ID");

    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "signed_in");
    // Not without proof, 15 minutes on.
    clock.advance(Duration::from_secs(16 * 60));
    assert_eq!(
        laptop.change("POST", UNTIE, json!({})).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(laptop.change("POST", UNTIE, proof).await, made());
    assert!(!phone.is_in().await);
    assert!(desktop.is_in().await && laptop.is_in().await);
    assert_eq!(
        last_entries(&data, 1),
        [json!({
            "action": "tie_removed", "actor": FIRST_ADMIN, "service": "Pocket ID",
            "signed_out": [{"address": "192.168.1.30", "device": CHROME}],
        })]
    );
    let told = desktop.news().await;
    assert!(
        told.contains(&said("tie_removed", "Firefox on Linux")),
        "{told:?}"
    );
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "stranger");
    instance.stop().await;
}

#[tokio::test]
async fn nobody_removes_their_last_way_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    ties(&mut laptop, &service, &robin()).await;
    instance.stop().await;
    // As somebody is who never chose a password (#1048).
    edit(&data, "people.json", |people| {
        let ways = people["people"][0]["ways_in"].as_array_mut().expect("ways");
        ways.retain(|way| way["kind"] == "tie");
        assert_eq!(ways.len(), 1);
    });
    let instance = start(&data, &clock).await;
    laptop.moves_to(&instance);
    let page = laptop.page().await;
    assert_eq!(page["password"], Value::Null);
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(
        laptop.change("POST", UNTIE, proof).await,
        refused(StatusCode::CONFLICT, "last_way_in")
    );
    assert_eq!(laptop.page().await["tie"]["account"], "robin.k");
    let report = body(laptop.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["an_admin_has_a_password"], false);
    instance.stop().await;
}

/// A trip belongs to the browser it began in, and holds once.
#[tokio::test]
async fn a_browser_comes_back_only_from_its_own_trip() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut laptop, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let gone = refused(StatusCode::GONE, "sign_in_trip_ended");
    let (_, left) = answered(&mut phone, LEAVE, json!({})).await;
    let address = left["address"].as_str().expect("address");
    let back = service.visit(address, &robin());

    let mut other = Browser::at(&instance, "192.168.1.31", CHROME);
    assert_eq!(other.change("POST", RETURN, back.clone()).await, gone);
    let (_, theirs) = answered(&mut other, LEAVE, json!({})).await;
    assert_eq!(other.change("POST", RETURN, back.clone()).await, gone);
    // Somebody else's code under the right state, which the PKCE check and the
    // nonce both catch.
    let their_state = &pairs(theirs["address"].as_str().expect("address"))["state"];
    let mixed = json!({"code": back["code"], "state": their_state});
    assert_eq!(other.change("POST", RETURN, mixed).await, gone);
    assert!(!other.is_in().await);

    // Whoever signs in meanwhile in the same browser does not get the account.
    let (_, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    let (_, left) = answered(&mut nora, TIE, json!({})).await;
    let trip = |cookie: &&(String, String)| cookie.0.contains("trip");
    let hers = nora.cookies.iter().find(trip).expect("a trip").clone();
    let account = AccountThere::new("account-2", "nora", "phr");
    let back = service.visit(left["address"].as_str().expect("address"), &account);
    let out = nora.ask("POST", "/api/v1/sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    let (status, _) = answered(&mut nora, RETURN, back.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, mut wim) = joined(&instance, &mut laptop, "Wim").await;
    prove_as_joined(&mut wim, &instance).await;
    wim.cookies.push(hers);
    assert_eq!(wim.change("POST", RETURN, back).await, gone);
    assert_eq!(wim.page().await["tie"], Value::Null);
    assert_eq!(arrives(&mut nora, &service, &account).await, "stranger");
    // One account a person.
    assert_eq!(
        laptop.change("POST", TIE, json!({})).await,
        refused(StatusCode::CONFLICT, "tied_already")
    );
    instance.stop().await;
}

#[tokio::test]
async fn what_the_service_says_no_to_is_told_in_words() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, _) = connected(&data, &stopped_clock(), &service).await;
    let back_with = |state: Value, error: &str| json!({"state": state, "error": error, "error_description": "insecure protocol"});
    for (outside, error, code) in [
        (false, "invalid_request", "sign_in_service_refuses_address"),
        (false, "access_denied", "sign_in_service_refused"),
        (true, "invalid_request", "sign_in_service_refused"),
    ] {
        let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
        let origin = if outside {
            "https://notes.example.org"
        } else {
            "http://192.168.1.10:42824"
        };
        phone.headers.push(("origin", origin));
        phone.headers.push(("sec-fetch-site", "same-origin"));
        let (_, left) = answered(&mut phone, LEAVE, json!({})).await;
        let asked = pairs(
            left["address"]
                .as_str()
                .expect("address")
                .split_once('?')
                .unwrap()
                .1,
        );
        assert_eq!(asked["redirect_uri"], format!("{origin}/auth/callback"));
        assert_eq!(asked["scope"], "openid profile");
        let answer = phone
            .change("POST", RETURN, back_with(json!(asked["state"]), error))
            .await;
        assert_eq!(
            answer,
            refused(StatusCode::FORBIDDEN, code),
            "{origin} {error}"
        );
    }
    instance.stop().await;
}

#[tokio::test]
async fn a_token_signed_by_someone_else_signs_nobody_in() {
    let data = data_folder();
    let service = StandIn::with(Quirk::WrongKey);
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    let (status, answer) = trip(&mut laptop, &service, TIE, &robin()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answer["code"], "sign_in_service_answer");
    assert_eq!(laptop.page().await["tie"], Value::Null);
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_connects_a_service_with_proof_and_its_secret_is_shown_nowhere() {
    let data = data_folder();
    let service = StandIn::with(Quirk::SecretInForm);
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["service"], Value::Null);
    assert_eq!(
        report["shipped_strong_words"],
        json!(["phr", "phrh", "mfa"])
    );
    let asked = admin.change("POST", CONNECT, form(&service)).await;
    assert_eq!(asked, refused(StatusCode::FORBIDDEN, "proof_needed"));
    assert_eq!(service.asked(), Vec::<String>::new());
    admin.prove(&instance).await;

    let with = |key: &str, value: Value| {
        let mut form = form(&service);
        form[key] = value;
        form
    };
    let elsewhere = format!("{}/elsewhere", service.url);
    for (sent, field, words) in [
        (
            with("address", json!("")),
            "address",
            "Type the address of the service.",
        ),
        (
            with("address", json!("http://id.example.org")),
            "address",
            "The address starts with https://.",
        ),
        (
            with("address", json!("https://id.example.org/?a=b")),
            "address",
            "no address",
        ),
        (
            with("address", json!("http://127.0.0.1:9")),
            "address",
            "Nothing answered at http",
        ),
        (
            with("address", json!(elsewhere)),
            "address",
            "Something answered at http",
        ),
        (
            with("client_id", json!(" ")),
            "client_id",
            "Type the client ID",
        ),
        (
            with("client_secret", json!("")),
            "client_secret",
            "Type the client secret",
        ),
        (
            with("strong_words", json!(["two words"])),
            "strong_words",
            "no spaces",
        ),
    ] {
        let (status, answer) = answered(&mut admin, CONNECT, sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["field"], field);
        let told = answer["error"].as_str().expect("words");
        assert!(told.contains(words), "{told}");
    }
    assert!(!state_file(&data, FILE).exists());

    let sent = with("strong_words", json!(["phr", " mfa ", "phr", "", "hwk"]));
    assert_eq!(admin.change("POST", CONNECT, sent).await, made());
    let expected = json!({
        "name": "Pocket ID", "address": service.url, "client_id": CLIENT_ID,
        "strong_words": ["phr", "mfa", "hwk"], "direct": false, "set_on_server": false, "people": 0, "only_way_in": [],
    });
    let answer = admin.ask("GET", "/api/v1/security", None).await;
    let report = body(answer).await;
    assert_eq!(report["service"], expected);
    assert_eq!(report["an_admin_has_a_password"], true);
    assert_eq!(report["events"][0]["what"], "service_connected");
    assert_eq!(report["events"][0]["service"], "Pocket ID");
    assert_eq!(
        last_entries(&data, 1),
        [json!({"action": "service_connected", "actor": FIRST_ADMIN, "service": "Pocket ID"})]
    );
    let again = admin.change("POST", CONNECT, form(&service)).await;
    assert_eq!(
        again,
        refused(StatusCode::CONFLICT, "sign_in_service_there")
    );

    // The words count from now on, and the secret works in a form.
    ties(&mut admin, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let strong = robin().with(json!(["hwk"]));
    assert_eq!(arrives(&mut phone, &service, &strong).await, "signed_in");

    // Somebody who is no admin gets nowhere near it.
    let (_, mut nora) = joined(&instance, &mut admin, "Nora").await;
    assert_eq!(
        nora.change("POST", CONNECT, form(&service)).await,
        refused(StatusCode::FORBIDDEN, "not_an_admin")
    );
    instance.stop().await;

    // One file has the secret, for its own account alone.
    let holding: Vec<_> = contents_under(data.path())
        .into_iter()
        .filter(|(_, contents)| holds(contents, CLIENT_SECRET))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(holding, [state_file(&data, FILE)]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(state_file(&data, FILE)).expect("file");
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
    // And a restart finds nothing changed.
    let entries = activity(&data).len();
    let instance = start(&data, &stopped_clock()).await;
    phone.moves_to(&instance);
    assert!(phone.is_in().await);
    assert_eq!(activity(&data).len(), entries);
    instance.stop().await;
}

#[tokio::test]
async fn an_agent_with_an_admin_key_cannot_connect_a_service() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    super::agent_keys::flip(&mut admin, &instance, super::agent_keys::CONNECT, "true").await;
    let mut asked = super::agent_keys::asked("Runner", "admin");
    let end = instance.now() + super::agent_keys::DAY;
    asked["ends_at"] = json!(crate::people::written_time(end));
    let (_, secret) = super::agent_keys::make_at(
        &mut admin,
        &instance,
        FIRST_KEY,
        super::agent_keys::KEYS,
        asked,
    )
    .await;
    let mut request = post_json(CONNECT, form(&service));
    let bearer = format!("Bearer {secret}").parse().expect("header");
    request.headers_mut().insert("authorization", bearer);
    let answer = send(&instance.app, request).await;
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    assert!(!state_file(&data, FILE).exists());
    instance.stop().await;
}

#[tokio::test]
async fn the_environment_names_the_service_and_the_page_shows_it_as_set_there() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let mut settings = named(&service);
    settings.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Authelia".to_string()));
    settings.push((
        "HATCHDOOR_SIGN_IN_SERVICE_STRONG_WORDS",
        "user, hwk".to_string(),
    ));
    let instance = start_with(&data, &clock, &settings).await.expect("start");
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let cookie = instance.set_up(data.path()).await;
    let (name, value) = cookie.split_once('=').expect("name and value");
    admin.cookies.push((name.to_string(), value.to_string()));

    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    let shown = json!({
        "name": "Authelia", "address": service.url, "client_id": CLIENT_ID,
        "strong_words": ["phr", "phrh", "mfa", "user", "hwk"], "direct": false, "set_on_server": true, "people": 0, "only_way_in": [],
    });
    assert_eq!(report["service"], shown);
    admin.prove(&instance).await;
    assert_eq!(
        admin.change("POST", CONNECT, form(&service)).await,
        refused(StatusCode::CONFLICT, "set_on_the_server")
    );
    let tied = trip(&mut admin, &service, TIE, &robin()).await;
    assert_eq!(tied.1["service"], "Authelia");
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let strong = robin().with(json!(["user"]));
    assert_eq!(arrives(&mut phone, &service, &strong).await, "signed_in");
    instance.stop().await;
    for (path, contents) in contents_under(&data.path().join("state")) {
        assert!(!holds(&contents, CLIENT_SECRET), "{}", path.display());
    }

    // Another secret is a change to the same service: nobody is signed out.
    let before = activity(&data).len();
    settings[2].1 = "another secret".to_string();
    let instance = start_with(&data, &clock, &settings).await.expect("start");
    phone.moves_to(&instance);
    assert!(phone.is_in().await);
    instance.stop().await;
    let change = json!({"action": "service_changed", "actor": null, "service": "Authelia"});
    assert_eq!(last_entries_of_the_server(&data, before), [change]);

    // Another address is another one: what came in through the first ends, its
    // tie waits, and the admins hear of it.
    let before = activity(&data).len();
    let second = StandIn::start();
    let mut moved = named(&second);
    moved.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID".to_string()));
    let instance = start_with(&data, &clock, &moved).await.expect("start");
    phone.moves_to(&instance);
    admin.moves_to(&instance);
    assert!(!phone.is_in().await && admin.is_in().await);
    let waits = json!({"service": "Authelia", "account": "robin.k", "waiting": true});
    assert_eq!(admin.page().await["tie"], waits);
    assert_eq!(arrives(&mut phone, &second, &robin()).await, "stranger");
    let news = body(admin.ask("GET", "/api/v1/security/news", None).await).await;
    assert_eq!(news["news"], true);
    let entries = last_entries_of_the_server(&data, before);
    let changed = json!({"action": "service_changed", "actor": null, "service": "Pocket ID"});
    assert_eq!(entries[0], changed);
    assert_eq!(entries[1]["action"], "person_signed_out");
    assert_eq!(entries[1]["person"], FIRST_ADMIN);
    instance.stop().await;

    // The first one back, and the tie works again.
    let instance = start_with(&data, &clock, &settings[..3])
        .await
        .expect("start");
    admin.moves_to(&instance);
    assert_eq!(admin.page().await["tie"]["waiting"], false);
    instance.stop().await;

    // None at all.
    let before = activity(&data).len();
    let instance = start(&data, &clock).await;
    admin.moves_to(&instance);
    assert_eq!(admin.page().await["tie"]["waiting"], true);
    assert_eq!(admin.page().await["sign_in_service"], Value::Null);
    let session = session(&instance.app, None).await;
    assert_eq!(session.get("sign_in_service"), None);
    // A tie that waits can go, and proof is all it takes.
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(admin.change("POST", UNTIE, proof).await, made());
    instance.stop().await;
    let entries = last_entries_of_the_server(&data, before);
    assert_eq!(entries[0]["action"], "service_disconnected");
}

/// The entries since the first `before`, without what a server's entry always
/// or never has.
fn last_entries_of_the_server(data: &TempDir, before: usize) -> Vec<Value> {
    let mut entries = activity(data).split_off(before);
    entries.retain(|entry| entry["way_in"] == "server");
    for entry in &mut entries {
        let person = entry["person"]["sign_in_name"].clone();
        let entry = entry.as_object_mut().expect("entry");
        assert_eq!(entry.remove("actor"), Some(json!({"server": true})));
        entry.insert("actor".to_string(), Value::Null);
        for every in ["at", "way_in"] {
            assert!(entry.remove(every).is_some(), "{every}");
        }
        if entry.contains_key("person") {
            entry.insert("person".to_string(), person);
        }
    }
    entries
}

#[tokio::test]
async fn half_a_service_in_the_environment_refuses_the_start_without_a_secret_in_the_words() {
    let url = (
        "HATCHDOOR_SIGN_IN_SERVICE_URL",
        "https://id.example.org".to_string(),
    );
    let id = ("HATCHDOOR_SIGN_IN_SERVICE_CLIENT_ID", CLIENT_ID.to_string());
    let secret = (
        "HATCHDOOR_SIGN_IN_SERVICE_CLIENT_SECRET",
        CLIENT_SECRET.to_string(),
    );
    let name = ("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID".to_string());
    let words = (
        "HATCHDOOR_SIGN_IN_SERVICE_STRONG_WORDS",
        "two words".to_string(),
    );
    let plain = (
        "HATCHDOOR_SIGN_IN_SERVICE_URL",
        "http://id.example.org".to_string(),
    );
    let direct = |value: &str| ("HATCHDOOR_SIGN_IN_SERVICE_DIRECT", value.to_string());
    for (settings, told) in [
        (vec![url.clone(), secret.clone()], "have to be set together"),
        (vec![secret.clone()], "have to be set together"),
        (vec![name], "HATCHDOOR_SIGN_IN_SERVICE_NAME is set, but"),
        (
            vec![direct("true")],
            "HATCHDOOR_SIGN_IN_SERVICE_DIRECT is set, but",
        ),
        (
            vec![url.clone(), id.clone(), secret.clone(), direct("yes")],
            "HATCHDOOR_SIGN_IN_SERVICE_DIRECT has to be true or false",
        ),
        (
            vec![plain, id.clone(), secret.clone()],
            "SERVICE_URL will not do",
        ),
        (
            vec![url, id, secret, words],
            "SERVICE_STRONG_WORDS will not do",
        ),
    ] {
        let data = data_folder();
        let refused = start_with(&data, &stopped_clock(), &settings).await;
        let reason = refused.err().expect("a refusal").reason;
        assert!(reason.contains(told), "{reason}");
        assert!(!reason.contains(CLIENT_SECRET), "{reason}");
        assert!(contents_under(data.path()).is_empty(), "{told}");
    }
}

#[tokio::test]
async fn a_new_password_leaves_the_tie_and_a_removed_person_frees_the_account() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    let (id, mut nora) = joined(&instance, &mut admin, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    ties(&mut nora, &service, &robin()).await;
    let changed = json!({
        "current_password": NEW_PASSWORD, "new_password": "another long enough password",
    });
    let (status, _) = nora.change("PUT", "/api/v1/me/password", changed).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nora.page().await["tie"]["account"], "robin.k");
    assert_eq!(own_id(&mut nora).await, id);

    let removal = super::managing::removal(&id);
    let proof = json!({ "proof": instance.next_code() });
    let answer = admin.ask("POST", &removal, Some(proof)).await;
    assert!(answer.status().is_success());
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "stranger");
    ties(&mut admin, &service, &robin()).await;
    instance.stop().await;
}

/// Proof counts for the whole trip, and a trip for ten minutes.
#[tokio::test]
async fn a_trip_to_connect_an_account_takes_the_proof_it_left_with() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    for (minutes, expected) in [(11, StatusCode::GONE), (9, StatusCode::OK)] {
        clock.advance(Duration::from_secs(16 * 60));
        laptop.prove(&instance).await;
        // It stands for 15 minutes, and runs out on the way.
        clock.advance(Duration::from_secs(10 * 60));
        let (_, left) = answered(&mut laptop, TIE, json!({})).await;
        clock.advance(Duration::from_secs(minutes * 60));
        let back = service.visit(left["address"].as_str().expect("address"), &robin());
        let (status, answer) = answered(&mut laptop, RETURN, back).await;
        assert_eq!(status, expected, "{minutes}: {answer}");
    }
    assert_eq!(laptop.page().await["tie"]["account"], "robin.k");
    instance.stop().await;
}

/// Refused for somebody else's account, a person gets to pick another.
#[tokio::test]
async fn a_person_who_connects_an_account_can_pick_another() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &stopped_clock(), &service).await;
    laptop.prove(&instance).await;
    for (sent, prompt) in [
        (json!({}), None),
        (json!({"another_account": true}), Some("login")),
    ] {
        let (_, left) = answered(&mut laptop, TIE, sent).await;
        let asked = pairs(
            left["address"]
                .as_str()
                .expect("address")
                .split_once('?')
                .unwrap()
                .1,
        );
        assert_eq!(asked.get("prompt").map(String::as_str), prompt);
    }
    instance.stop().await;
}

/// The one an admin connected waits while the environment names one.
#[tokio::test]
async fn the_environment_leaves_the_service_on_file_alone() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    ties(&mut laptop, &service, &robin()).await;
    instance.stop().await;
    let kept = on_file(&data, FILE);

    let other = StandIn::start();
    let instance = start_with(&data, &clock, &named(&other))
        .await
        .expect("start");
    laptop.moves_to(&instance);
    assert_eq!(laptop.page().await["tie"]["waiting"], true);
    // A change of something else writes the people files too.
    laptop.prove(&instance).await;
    instance.stop().await;
    assert_eq!(on_file(&data, FILE), kept);

    let instance = start(&data, &clock).await;
    laptop.moves_to(&instance);
    let page = laptop.page().await;
    assert_eq!(page["tie"]["waiting"], false);
    assert_eq!(page["sign_in_service"], "Pocket ID");
    instance.stop().await;
}

/// Also when no admin can sign in any more: the environment wins, and there is
/// the command on the server.
#[tokio::test]
async fn the_environment_wins_when_the_admins_have_no_password() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = connected(&data, &clock, &service).await;
    ties(&mut laptop, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "signed_in");
    let gone = laptop.change("POST", "/api/v1/me/password/remove", json!({}));
    assert_eq!(gone.await, made());
    instance.stop().await;

    let other = StandIn::start();
    let mut environment = named(&other);
    environment.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Authelia".to_string()));
    let instance = start_with(&data, &clock, &environment)
        .await
        .expect("start");
    phone.moves_to(&instance);
    assert!(!phone.is_in().await);
    let session = body(phone.ask("GET", "/api/v1/session", None).await).await;
    assert_eq!(session["sign_in_service"], "Authelia");
    instance.stop().await;
}

/// An instance that knew no such service before says that it has one now.
#[tokio::test]
async fn the_first_start_that_names_a_service_records_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = begun(&data, &clock).await;
    instance.stop().await;
    edit(&data, "instance.json", |state| {
        let sections = state.as_object_mut().expect("sections");
        sections
            .remove("sign_in_service")
            .expect("a memory of none");
    });
    let before = activity(&data).len();
    let instance = start_with(&data, &clock, &named(&service))
        .await
        .expect("start");
    admin.moves_to(&instance);
    let news = body(admin.ask("GET", "/api/v1/security/news", None).await).await;
    assert_eq!(news["news"], true);
    instance.stop().await;
    let entries = last_entries_of_the_server(&data, before);
    assert_eq!(entries[0]["action"], "service_connected");
}

/// The bookkeeping file of 2.x, put back for a trip to that version, remembers
/// no service. Somebody's account at it does.
#[tokio::test]
async fn a_service_somebody_uses_is_no_news_after_a_trip_back_to_2x() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = begun(&data, &clock).await;
    instance.stop().await;
    let mut environment = named(&service);
    environment.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID".to_string()));
    let instance = start_with(&data, &clock, &environment)
        .await
        .expect("start");
    admin.moves_to(&instance);
    admin.prove(&instance).await;
    ties(&mut admin, &service, &robin()).await;
    instance.stop().await;
    edit(&data, "instance.json", |state| {
        state
            .as_object_mut()
            .expect("sections")
            .remove("sign_in_service");
    });
    let before = activity(&data).len();
    start_with(&data, &clock, &environment)
        .await
        .expect("start")
        .stop()
        .await;
    assert_eq!(activity(&data).len(), before);
}

/// During the trip the operator took the service out of the environment.
#[tokio::test]
async fn a_service_gone_since_a_trip_back_to_2x_keeps_nobody_signed_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = begun(&data, &clock).await;
    instance.stop().await;
    let mut environment = named(&service);
    environment.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID".to_string()));
    let instance = start_with(&data, &clock, &environment)
        .await
        .expect("start");
    admin.moves_to(&instance);
    admin.prove(&instance).await;
    ties(&mut admin, &service, &robin()).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut phone, &service, &robin()).await, "signed_in");
    instance.stop().await;
    edit(&data, "instance.json", |state| {
        state
            .as_object_mut()
            .expect("sections")
            .remove("sign_in_service");
    });
    let instance = start_with(&data, &clock, &[]).await.expect("start");
    phone.moves_to(&instance);
    admin.moves_to(&instance);
    assert!(!phone.is_in().await);
    assert!(admin.is_in().await);
    instance.stop().await;
}

/// Whoever is signed out goes straight to the service, once an admin says so.
#[tokio::test]
async fn an_admin_sends_people_straight_to_the_service_with_proof() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let straight = |direct: bool| json!({ "direct": direct });
    assert_eq!(
        laptop.change("POST", DIRECT, straight(true)).await,
        refused(StatusCode::CONFLICT, "no_sign_in_service")
    );
    laptop.prove(&instance).await;
    assert_eq!(laptop.change("POST", CONNECT, form(&service)).await, made());
    let (_, mut nora) = joined(&instance, &mut laptop, "Nora").await;
    assert_eq!(
        nora.change("POST", DIRECT, straight(true)).await,
        refused(StatusCode::FORBIDDEN, "not_an_admin")
    );
    instance.advance(Duration::from_secs(16 * 60));
    assert_eq!(
        laptop.change("POST", DIRECT, straight(true)).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    assert_eq!(
        session(&instance.app, None).await.get("sign_in_direct"),
        None
    );
    laptop.prove(&instance).await;
    let entry = json!({"action": "service_changed", "actor": FIRST_ADMIN, "service": "Pocket ID"});
    let before = activity(&data).len();
    // Asked for twice, it is one change.
    for _ in 0..2 {
        assert_eq!(laptop.change("POST", DIRECT, straight(true)).await, made());
    }
    assert_eq!(activity(&data).len(), before + 1);
    assert_eq!(last_entries(&data, 1)[0], entry);
    let report = body(laptop.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["service"]["direct"], true);
    let shown = session(&instance.app, None).await;
    assert_eq!(shown["sign_in_direct"], true);
    assert_eq!(shown["sign_in_service"], "Pocket ID");
    // The password box has an address of its own.
    let page = laptop.ask("GET", "/sign-in", None).await;
    assert_eq!(page.status(), StatusCode::OK);
    instance.stop().await;

    let before = activity(&data).len();
    let instance = start(&data, &clock).await;
    laptop.moves_to(&instance);
    assert_eq!(session(&instance.app, None).await["sign_in_direct"], true);
    assert_eq!(activity(&data).len(), before, "nothing changed");
    assert_eq!(laptop.change("POST", DIRECT, straight(false)).await, made());
    assert_eq!(last_entries(&data, 1), [entry]);
    assert_eq!(
        session(&instance.app, None).await.get("sign_in_direct"),
        None
    );
    instance.stop().await;
}

#[tokio::test]
async fn the_environment_sends_people_straight_there_and_no_key_changes_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let mut settings = named(&service);
    let instance = start_with(&data, &clock, &settings).await.expect("start");
    instance.set_up(data.path()).await;
    instance.stop().await;
    let before = activity(&data).len();
    settings.push(("HATCHDOOR_SIGN_IN_SERVICE_DIRECT", "True".to_string()));
    settings.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID".to_string()));
    let instance = start_with(&data, &clock, &settings).await.expect("start");
    let changed = json!({"action": "service_changed", "actor": null, "service": "Pocket ID"});
    assert_eq!(last_entries_of_the_server(&data, before), [changed]);
    assert_eq!(session(&instance.app, None).await["sign_in_direct"], true);

    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.sign_in(&instance).await;
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["service"]["direct"], true);
    admin.prove(&instance).await;
    assert_eq!(
        admin.change("POST", DIRECT, json!({"direct": false})).await,
        refused(StatusCode::CONFLICT, "set_on_the_server")
    );
    super::agent_keys::flip(&mut admin, &instance, super::agent_keys::CONNECT, "true").await;
    let mut asked = super::agent_keys::asked("Runner", "admin");
    let end = instance.now() + super::agent_keys::DAY;
    asked["ends_at"] = json!(crate::people::written_time(end));
    let secret = super::agent_keys::make_at(
        &mut admin,
        &instance,
        FIRST_KEY,
        super::agent_keys::KEYS,
        asked,
    )
    .await;
    for uri in [
        DIRECT,
        "/api/v1/me/password",
        "/api/v1/me/password/remove",
        "/api/v1/me/proof/leave",
    ] {
        let mut request = post_json(uri, json!({"direct": false}));
        let bearer = format!("Bearer {}", secret.1).parse().expect("header");
        request.headers_mut().insert("authorization", bearer);
        let answer = send(&instance.app, request).await;
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    instance.stop().await;
}
