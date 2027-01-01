//! The Security page and the protection settings (ADR-58), through the
//! assembled router with the moment and the address set by the test.

use super::agent_keys::{CONNECT, DAY, KEYS, asked, flip, key_at, make_at};
use super::getting_back_in::{losing_the_app, reset_link};
use super::managing::{answered, invite, joined, last_entries, own_id, role};
use super::own_page::{Browser, CHROME, FIREFOX, NEW_PASSWORD, SECOND_KEY, begun, made, refused};
use super::saved_changes::until;
use super::*;
use crate::arrival::{HTTPS_ONLY, TRUSTED_PROXY};
use crate::people::{SECOND_STEP, SIGN_IN_DAYS, code_shown, written_time};
use crate::server::test_instance::mcp_tool_call;

const SECURITY: &str = "/api/v1/security";
const SEEN: &str = "/api/v1/security/seen";
const EVERYONE_OUT: &str = "/api/v1/security/sign-everyone-out";
const GIVE_UP: &str = "/api/v1/me/authenticator/remove";
const SETTINGS: &str = "/api/settings";
/// 14 characters, 15 and 16.
const TOO_SHORT_ALONE: &str = "four red foxes";
const ALONE: &str = "five red foxes!";
const ALONE_TOO: &str = "seven red foxes!";

fn signed_out(id: &str) -> String {
    format!("/api/v1/people/{id}/sign-ins/end")
}

/// The cookies of a browser as it would have them at the https:// address.
fn over_https(browser: &Browser) -> Vec<(String, String)> {
    let named = |(name, value): &(String, String)| (format!("__Host-{name}"), value.clone());
    browser.cookies.iter().map(named).collect()
}

/// Let `days` pass with these browsers in use twice a day, so that none is
/// signed out for being left alone, also not by a restart that comes next.
async fn days_pass(data: &TempDir, clock: &Clock, days: u32, browsers: &mut [&mut Browser]) {
    for _ in 0..2 * days {
        clock.advance(DAY / 2);
        for browser in browsers.iter_mut() {
            assert!(browser.is_in().await);
        }
        // Saved beside the first request, which does not wait for it.
        let used = written_time(clock.now());
        until("the use is saved", || {
            let saved = std::fs::read_to_string(state_file(data, "sign-ins.json"));
            saved.expect("sign-ins").contains(&used)
        })
        .await;
    }
}

/// An instance whose environment sets none of what the page is about, with its
/// first admin signed in at home.
async fn with_nothing_set(data: &TempDir, clock: &Clock) -> (TestInstance, Browser) {
    let instance = TestInstance::start(data.path(), &[], clock).await;
    let instance = instance.expect("start");
    let cookie = instance.set_up(data.path()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("name and value");
    admin.cookies.push((name.to_string(), value.to_string()));
    (instance, admin)
}

async fn page(admin: &mut Browser) -> Value {
    let page = admin.ask("GET", SECURITY, None).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()["cache-control"], "no-store");
    body(page).await
}

/// Whether the Settings button has its mark.
async fn has_mark(admin: &mut Browser) -> bool {
    let news = admin.ask("GET", "/api/v1/security/news", None).await;
    body(news).await["news"].as_bool().expect("news")
}

/// Open the page as the web app does, and return what was new on it.
async fn visit(admin: &mut Browser) -> Vec<String> {
    let page = page(admin).await;
    let seen = json!({ "as_of": page["as_of"] });
    assert_eq!(admin.change("POST", SEEN, seen).await, made());
    let events = page["events"].as_array().expect("events").iter();
    let new = events.filter(|event| event["is_new"] == true);
    new.map(|event| event["what"].as_str().expect("what").to_string())
        .collect()
}

/// Save settings. The status, and the errors by setting or else the code.
async fn save(admin: &mut Browser, updates: Value, proof: Option<&str>) -> (StatusCode, Value) {
    let sent = json!({ "updates": updates, "proof": proof });
    let answer = admin.ask("PATCH", SETTINGS, Some(sent)).await;
    (answer.status(), body(answer).await)
}

fn sign_in_with(name: &str, password: &str) -> Value {
    json!({ "sign_in_name": name, "password": password, "keep_signed_in": true })
}

async fn signs_in(browser: &mut Browser, name: &str, password: &str) -> (StatusCode, String) {
    let sent = sign_in_with(name, password);
    let (status, answer) = answered(browser, "/api/v1/sign-in", sent).await;
    let code = answer["code"].as_str().unwrap_or_default().to_string();
    (status, code)
}

/// Someone who joined with [`ALONE`] and nothing else, after the rule was
/// lifted.
async fn joined_without_a_code(
    instance: &TestInstance,
    admin: &mut Browser,
    name: &str,
) -> (String, Browser) {
    let (id, code) = invite(admin, name).await;
    let mut phone = Browser::at(instance, "192.168.1.30", CHROME);
    let chosen = json!({ "code": code, "password": ALONE });
    let (status, answer) = answered(&mut phone, "/api/v1/invite", chosen).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    (id, phone)
}

#[tokio::test]
async fn a_fresh_instance_has_nothing_to_look_at_and_only_admins_read_the_page() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let fresh = page(&mut admin).await;
    assert_eq!(fresh["events"], json!([]));
    assert_eq!(fresh["without_a_code"], json!([]));
    assert_eq!(fresh["agent_keys"], 0);
    let tries = json!({
        "passwords": 0, "codes": 0, "agent_keys": 0, "links": 0, "made_to_wait": 0,
        "plain_http": 0, "names": [], "nobody": 0, "nobody_lately": 0,
    });
    assert_eq!(fresh["wrong_tries"], tries);
    let settings = fresh["settings"].as_array().expect("settings");
    let set: Vec<(&str, &str)> = settings
        .iter()
        .map(|row| (&row["key"], &row["value"]))
        .map(|(key, value)| (key.as_str().expect("key"), value.as_str().expect("value")))
        .collect();
    for expected in [
        (SECOND_STEP, "everyone"),
        (SIGN_IN_DAYS, "30"),
        (HTTPS_ONLY, "false"),
    ] {
        assert!(set.contains(&expected), "{set:?}");
    }
    assert!(!has_mark(&mut admin).await);

    let (id, mut ann) = joined(&instance, &mut admin, "Ann").await;
    let no = refused(StatusCode::FORBIDDEN, "not_an_admin");
    for uri in [SEEN, EVERYONE_OUT, &signed_out(&id)] {
        assert_eq!(ann.change("POST", uri, json!({})).await, no, "{uri}");
    }
    for uri in [SECURITY, "/api/v1/security/news"] {
        assert_eq!(ann.ask("GET", uri, None).await.status(), 403, "{uri}");
        assert_eq!(status(&instance.app, uri, None).await, 401, "{uri}");
    }
    instance.stop().await;
}

#[tokio::test]
async fn the_page_says_how_the_admin_got_here() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = with_nothing_set(&data, &clock).await;
    let home = json!({
        "address": "192.168.1.20", "at_home": true, "https": false,
        "proxy": null, "proxy_is_named": false, "claimed_address": null,
    });
    assert_eq!(page(&mut admin).await["arrival"], home);
    flip(&mut admin, &instance, TRUSTED_PROXY, PROXY).await;
    let mut outside = Browser::at(&instance, "203.0.113.40", FIREFOX);
    outside.cookies = over_https(&admin);
    let through = json!({
        "address": "203.0.113.40", "at_home": false, "https": true,
        "proxy": PROXY, "proxy_is_named": true, "claimed_address": null,
    });
    assert_eq!(page(&mut outside).await["arrival"], through);

    // With no proxy named, the page shows the one it came through and what
    // that says.
    flip(&mut admin, &instance, TRUSTED_PROXY, "").await;
    let mut unnamed = Browser::at(&instance, PROXY, FIREFOX);
    unnamed.cookies = admin.cookies.clone();
    unnamed.headers.push(("x-forwarded-for", "192.168.1.77"));
    let arrival = page(&mut unnamed).await["arrival"].clone();
    assert_eq!(arrival["proxy"], PROXY);
    assert_eq!(arrival["proxy_is_named"], false);
    assert_eq!(arrival["claimed_address"], "192.168.1.77");
    instance.stop().await;
}

/// ADR-58 decision 4: lifting the rule asks for proof, goes into the record,
/// and lets nobody off who is an admin.
#[tokio::test]
async fn an_excused_person_joins_and_signs_in_with_a_long_password_alone() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    clock.advance(HOUR);
    let lifted = json!({ SECOND_STEP: "admins" });
    let (status, answer) = save(&mut admin, lifted.clone(), None).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::FORBIDDEN, &json!("proof_needed"))
    );
    let wrong = json!({ SECOND_STEP: "nobody" });
    let (status, answer) = save(&mut admin, wrong, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let proof = instance.next_code();
    let (status, _) = save(&mut admin, lifted, Some(&proof)).await;
    assert_eq!(status, StatusCode::OK);
    let entry = json!({
        "actor": FIRST_ADMIN, "action": "second_step_lifted", "settings": [SECOND_STEP],
    });
    assert_eq!(last_entries(&data, 1), [entry]);

    let (_, code) = invite(&mut admin, "bram").await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let opened = answered(&mut phone, "/api/v1/invite/check", json!({ "code": code })).await;
    let invited =
        json!({ "sign_in_name": "bram", "invited_by": FIRST_ADMIN, "code_optional": true });
    assert_eq!(opened, (StatusCode::OK, invited));
    let short = json!({ "code": code, "password": TOO_SHORT_ALONE });
    let (status, answer) = answered(&mut phone, "/api/v1/invite", short).await;
    assert_eq!(
        (status, &answer["field"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("password"))
    );
    // With a code 8 characters do.
    let with = json!({ "code": code, "password": TOO_SHORT_ALONE, "with_a_code": true });
    let (_, answer) = answered(&mut phone, "/api/v1/invite", with).await;
    assert_eq!(answer["code"], "authenticator_setup_needed", "{answer}");
    let alone = json!({ "code": code, "password": ALONE });
    let (status, _) = answered(&mut phone, "/api/v1/invite", alone).await;
    assert_eq!(status, StatusCode::OK);
    assert!(phone.is_in().await);
    let own = phone.page().await;
    assert_eq!(own["authenticator"], Value::Null);
    assert_eq!(own["code_needed"], false);
    assert_eq!(page(&mut admin).await["without_a_code"], json!(["bram"]));
    let listed = body(admin.ask("GET", "/api/v1/people", None).await).await;
    let listed = listed["people"].as_array().expect("people");
    let optional: Vec<(&Value, &Value)> = (listed.iter())
        .map(|each| (&each["sign_in_name"], &each["code_optional"]))
        .collect();
    let (robin, bram) = (json!(FIRST_ADMIN), json!("bram"));
    let yes = json!(true);
    assert!(optional.contains(&(&bram, &yes)), "{optional:?}");
    assert!(optional.contains(&(&robin, &Value::Null)), "{optional:?}");

    // The password is their proof.
    let prove = async |phone: &mut Browser, proof: &str| {
        let proof = json!({ "proof": proof });
        phone.change("POST", "/api/v1/me/proof", proof).await
    };
    clock.advance(HOUR);
    let wrong = refused(StatusCode::FORBIDDEN, "wrong_proof");
    assert_eq!(prove(&mut phone, ALONE_TOO).await, wrong);
    let key = asked("Laptop", "read");
    let none = refused(StatusCode::FORBIDDEN, "proof_needed");
    assert_eq!(phone.change("POST", KEYS, key).await, none);
    assert_eq!(prove(&mut phone, ALONE).await, made());
    let short = json!({ "current_password": ALONE, "new_password": TOO_SHORT_ALONE });
    let kept = phone.change("PUT", "/api/v1/me/password", short).await;
    assert_eq!(kept.0, StatusCode::UNPROCESSABLE_ENTITY);
    let changed = json!({ "current_password": ALONE, "new_password": ALONE_TOO });
    let changed = phone.change("PUT", "/api/v1/me/password", changed).await;
    assert_eq!(changed, made());

    let mut tablet = Browser::at(&instance, "192.168.1.31", FIREFOX);
    let is_in = refused(StatusCode::OK, "");
    assert_eq!(signs_in(&mut tablet, "bram", ALONE_TOO).await, is_in);
    assert!(tablet.is_in().await);
    admin.prove(&instance).await;
    // An admin is never let off, whatever their password.
    let long = json!({ "current_password": FIRST_PASSWORD, "new_password": ALONE });
    let changed = admin.change("PUT", "/api/v1/me/password", long).await;
    assert_eq!(changed, made());
    let mut other = Browser::at(&instance, "192.168.1.32", FIREFOX);
    let asked = signs_in(&mut other, FIRST_ADMIN, ALONE).await;
    assert_eq!(asked.1, "authenticator_code_needed", "{asked:?}");

    // The rule comes back: nobody is thrown out, and the next sign-in adds
    // an app.
    flip(&mut admin, &instance, SECOND_STEP, "everyone").await;
    assert_eq!(
        last_entries(&data, 1)[0]["action"],
        "instance_settings_changed"
    );
    assert!(tablet.is_in().await);
    let mut third = Browser::at(&instance, "192.168.1.33", FIREFOX);
    let asked = signs_in(&mut third, "bram", ALONE_TOO).await;
    assert_eq!(asked.1, "authenticator_setup_needed", "{asked:?}");
    assert!(!third.is_in().await);
    instance.stop().await;
    // A restart changes nothing about that.
    let instance = start(&data, &clock).await;
    tablet.moves_to(&instance);
    assert!(tablet.is_in().await);
    instance.stop().await;
}

/// Somebody whose password is too short to stand alone goes on as before.
#[tokio::test]
async fn a_short_password_still_asks_for_an_app_with_the_rule_lifted() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (id, code) = invite(&mut admin, "Ann").await;
    let mut ann = Browser::at(&instance, "192.168.1.30", CHROME);
    let short = json!({
        "code": code, "password": TOO_SHORT_ALONE, "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, instance.now()),
    });
    let came = answered(&mut ann, "/api/v1/invite", short).await;
    assert_eq!(came.0, StatusCode::OK, "{came:?}");
    flip(&mut admin, &instance, SECOND_STEP, "admins").await;
    assert!(ann.is_in().await);
    // The app they have is asked for as before.
    let asked = signs_in(&mut ann, "Ann", TOO_SHORT_ALONE).await;
    assert_eq!(asked.1, "authenticator_code_needed");
    let lost = admin.change("POST", &losing_the_app(&id), json!({})).await;
    assert_eq!(lost, made());
    let mut tablet = Browser::at(&instance, "192.168.1.31", FIREFOX);
    let wanted = signs_in(&mut tablet, "Ann", TOO_SHORT_ALONE).await;
    assert_eq!(wanted.1, "authenticator_setup_needed");

    // A reset link lets them choose a longer one instead of a new app.
    let link = answered(&mut admin, &reset_link(&id), json!({})).await.1;
    let code = link["code"].as_str().expect("code");
    let opened = answered(&mut tablet, "/api/v1/reset/check", json!({ "code": code })).await;
    assert_eq!(opened.1["code_optional"], true, "{opened:?}");
    let short = json!({ "code": code, "password": TOO_SHORT_ALONE });
    let short = answered(&mut tablet, "/api/v1/reset", short).await;
    assert_eq!(short.1["field"], "password", "{short:?}");
    let chosen = json!({ "code": code, "password": ALONE });
    let chosen = answered(&mut tablet, "/api/v1/reset", chosen).await;
    assert_eq!(chosen.0, StatusCode::OK, "{chosen:?}");
    assert!(tablet.is_in().await);
    instance.stop().await;
}

#[tokio::test]
async fn only_someone_excused_stops_using_a_code_and_with_a_password_of_15() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, mut ann) = joined(&instance, &mut admin, "Ann").await;
    let alone = json!({ "new_password": ALONE });
    let stays = refused(StatusCode::FORBIDDEN, "code_needed_here");
    instance.next_code();
    let mut proved = alone.clone();
    proved["proof"] = json!(code_shown(SECOND_KEY, instance.now()));
    assert_eq!(ann.change("POST", GIVE_UP, proved).await, stays);
    flip(&mut admin, &instance, SECOND_STEP, "admins").await;
    assert_eq!(admin.change("POST", GIVE_UP, alone.clone()).await, stays);

    clock.advance(HOUR);
    let asked = refused(StatusCode::FORBIDDEN, "proof_needed");
    assert_eq!(ann.change("POST", GIVE_UP, alone.clone()).await, asked);
    let proof = json!({ "proof": code_shown(SECOND_KEY, instance.now()) });
    assert_eq!(ann.change("POST", "/api/v1/me/proof", proof).await, made());
    let short = json!({ "new_password": TOO_SHORT_ALONE });
    let (status, answer) = answered(&mut ann, GIVE_UP, short).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["field"], "new_password");
    assert_ne!(ann.page().await["authenticator"], Value::Null);

    // Another device of theirs hears of it, and stays when they say so.
    let mut tablet = Browser::at(&instance, "192.168.1.31", FIREFOX);
    instance.next_code();
    let mut with_code = sign_in_with("Ann", NEW_PASSWORD);
    with_code["authenticator_code"] = json!(code_shown(SECOND_KEY, instance.now()));
    let came = answered(&mut tablet, "/api/v1/sign-in", with_code).await;
    assert_eq!(came.0, StatusCode::OK, "{came:?}");
    let staying = json!({ "new_password": ALONE, "sign_out_others": false });
    assert_eq!(ann.change("POST", GIVE_UP, staying).await, made());
    assert_eq!(ann.page().await["authenticator"], Value::Null);
    assert_eq!(last_entries(&data, 1)[0]["action"], "code_given_up");
    let news = tablet.news().await;
    assert!(
        news.iter().any(|(what, _)| what == "code_given_up"),
        "{news:?}"
    );
    let mut phone = Browser::at(&instance, "192.168.1.32", FIREFOX);
    let is_in = refused(StatusCode::OK, "");
    assert_eq!(signs_in(&mut phone, "Ann", ALONE).await, is_in);

    // Starting again adds one, and it is asked for from then on.
    clock.advance(HOUR);
    let app = json!({
        "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, instance.now()),
        "proof": ALONE,
    });
    let added = ann.change("PUT", "/api/v1/me/authenticator", app).await;
    assert_eq!(added, made());
    assert_eq!(last_entries(&data, 1)[0]["action"], "authenticator_added");
    let asked = signs_in(&mut phone, "Ann", ALONE).await;
    assert_eq!(asked.1, "authenticator_code_needed");
    instance.stop().await;
}

/// An admin always gives the second step, so what they opened without it ends.
#[tokio::test]
async fn somebody_without_a_code_who_becomes_an_admin_signs_in_again_with_one() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    flip(&mut admin, &instance, SECOND_STEP, "admins").await;
    let (id, mut bram) = joined_without_a_code(&instance, &mut admin, "bram").await;
    let promoted = admin
        .change("PUT", &role(&id), json!({ "admin": true }))
        .await;
    assert_eq!(promoted, made());
    let entry = &last_entries(&data, 1)[0];
    assert_eq!(entry["action"], "admin_made");
    assert_eq!(entry["signed_out"].as_array().map(Vec::len), Some(1));
    assert!(!bram.is_in().await);
    // An admin is asked for one at the next sign-in, whatever the rule.
    assert_eq!(page(&mut admin).await["without_a_code"], json!([]));
    let asked = signs_in(&mut bram, "bram", ALONE).await;
    assert_eq!(asked.1, "authenticator_setup_needed", "{asked:?}");
    instance.stop().await;
}

/// They gave the second step when they signed in, and have none any more.
#[tokio::test]
async fn somebody_who_gave_up_their_code_and_becomes_an_admin_adds_one_too() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (id, mut ann) = joined(&instance, &mut admin, "Ann").await;
    flip(&mut admin, &instance, SECOND_STEP, "admins").await;
    instance.next_code();
    let alone = json!({
        "new_password": ALONE, "proof": code_shown(SECOND_KEY, instance.now()),
    });
    assert_eq!(ann.change("POST", GIVE_UP, alone).await, made());
    assert!(ann.is_in().await);
    let promoted = json!({ "admin": true, "proof": instance.next_code() });
    assert_eq!(admin.change("PUT", &role(&id), promoted).await, made());
    assert!(!ann.is_in().await);
    let asked = signs_in(&mut ann, "Ann", ALONE).await;
    assert_eq!(asked.1, "authenticator_setup_needed", "{asked:?}");
    instance.stop().await;
}

#[tokio::test]
async fn a_shorter_sign_in_ends_the_older_ones_at_once() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, mut old) = joined(&instance, &mut admin, "Ann").await;
    days_pass(&data, &clock, 9, &mut [&mut old, &mut admin]).await;
    let (_, mut young) = joined(&instance, &mut admin, "Bram").await;
    for days in ["31", "0", "", "+7", "7.5", "many"] {
        let (status, answer) = save(&mut admin, json!({ SIGN_IN_DAYS: days }), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{days}");
        let told = answer.to_string();
        assert!(told.contains("Pick a number from 1 to 30."), "{told}");
    }
    // Shorter than the admin's own is one that ends theirs too, and no proof
    // is asked.
    let (status, _) = save(&mut admin, json!({ SIGN_IN_DAYS: "10" }), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(old.is_in().await && young.is_in().await);
    let before = activity(&data).len();
    let (status, _) = save(&mut admin, json!({ SIGN_IN_DAYS: "8" }), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!old.is_in().await);
    assert!(!admin.is_in().await);
    assert!(young.is_in().await);
    let entries = last_entries(&data, activity(&data).len() - before);
    let short: Vec<(&Value, &Value)> = (entries.iter())
        .map(|entry| (&entry["action"], &entry["person"]))
        .collect();
    let out = json!("person_signed_out");
    let (robin, ann) = (json!(FIRST_ADMIN), json!("Ann"));
    let settings = json!("instance_settings_changed");
    assert_eq!(
        short,
        [(&settings, &Value::Null), (&out, &robin), (&out, &ann)]
    );

    // The sign-in page tells how long, before anyone is in.
    let session = body(get(&instance.app, "/api/v1/session", None).await).await;
    assert_eq!(session["sign_in_days"], 8);

    // A new one gets the new length, in its cookie.
    instance.next_code();
    let mut with_code = sign_in_with("Ann", NEW_PASSWORD);
    with_code["authenticator_code"] = json!(code_shown(SECOND_KEY, instance.now()));
    let mut fresh = Browser::at(&instance, "192.168.1.33", FIREFOX);
    let came = fresh.ask("POST", "/api/v1/sign-in", Some(with_code)).await;
    let cookies = came.headers().get_all("set-cookie").iter();
    let cookies: Vec<&str> = cookies.filter_map(|set| set.to_str().ok()).collect();
    assert!(cookies[0].ends_with("; Max-Age=691200"), "{cookies:?}");
    // One from before ends no later than that.
    let own = young.page().await;
    let ends = own["sign_ins"][0]["ends_at"]
        .as_str()
        .expect("an end")
        .to_string();
    let after = crate::people::written_time(instance.now() + 8 * DAY);
    assert!(ends <= after, "{ends} is later than {after}");
    instance.stop().await;
    let instance = start(&data, &clock).await;
    old.moves_to(&instance);
    assert!(!old.is_in().await);
    instance.stop().await;
}

#[tokio::test]
async fn ending_the_sign_ins_of_somebody_else_keeps_the_admins_own() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "Ann").await;
    let (_, mut bram) = joined(&instance, &mut admin, "Bram").await;
    let (waiting, _) = invite(&mut admin, "Cas").await;
    let own = own_id(&mut admin).await;
    clock.advance(HOUR);
    let uri = signed_out(&ann_id);
    let none = refused(StatusCode::FORBIDDEN, "proof_needed");
    assert_eq!(admin.change("POST", &uri, json!({})).await, none);
    assert!(ann.is_in().await);
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(admin.change("POST", &uri, proof).await, made());
    assert!(!ann.is_in().await);
    assert!(bram.is_in().await && admin.is_in().await);
    let entry = &last_entries(&data, 1)[0];
    assert_eq!(entry["action"], "person_signed_out");
    assert_eq!(entry["person"], "Ann");
    // With nothing left to end there is nothing to record.
    let before = activity(&data).len();
    assert_eq!(admin.change("POST", &uri, json!({})).await, made());
    assert_eq!(activity(&data).len(), before);
    let own = admin.change("POST", &signed_out(&own), json!({})).await;
    assert!(own.0.is_client_error(), "{own:?}");
    let waiting = admin.change("POST", &signed_out(&waiting), json!({})).await;
    assert!(waiting.0.is_client_error(), "{waiting:?}");

    // Everyone, on every device but this one.
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    let code = instance.next_code();
    let mut with_code = sign_in_with(FIRST_ADMIN, FIRST_PASSWORD);
    with_code["authenticator_code"] = json!(code);
    let came = answered(&mut desktop, "/api/v1/sign-in", with_code).await;
    assert_eq!(came.0, StatusCode::OK, "{came:?}");
    assert_eq!(admin.change("POST", EVERYONE_OUT, json!({})).await, made());
    assert!(admin.is_in().await);
    assert!(!desktop.is_in().await);
    assert!(!bram.is_in().await);
    let entries = last_entries(&data, 2);
    assert_eq!(entries[0]["action"], "sign_ins_ended");
    assert_eq!(entries[1]["action"], "person_signed_out");
    assert_eq!(entries[1]["person"], "Bram");

    // No list an admin gets says where somebody else is signed in.
    let ann_in = {
        instance.next_code();
        let mut given = sign_in_with("Ann", NEW_PASSWORD);
        given["authenticator_code"] = json!(code_shown(SECOND_KEY, instance.now()));
        answered(&mut ann, "/api/v1/sign-in", given).await
    };
    assert_eq!(ann_in.0, StatusCode::OK);
    for uri in ["/api/v1/people", SECURITY, "/api/v1/me", "/api/v1/session"] {
        let answer = body(admin.ask("GET", uri, None).await).await.to_string();
        assert!(!answer.contains("192.168.1.30"), "{uri}: {answer}");
    }
    instance.stop().await;
}

/// Wrong passwords for `name`, ten from each of three addresses, which is as
/// many as an address gets without a wait. The third comes half an hour later,
/// or the name itself would be slowed.
async fn thirty_guess_at(instance: &TestInstance, name: &str) {
    guess_at(instance, name, &["192.168.1.66", "192.168.2.66"]).await;
    instance.advance(Duration::from_secs(31 * 60));
    guess_at(instance, name, &["192.168.3.66"]).await;
}

async fn guess_at(instance: &TestInstance, name: &str, from: &[&'static str]) {
    for address in from {
        let mut guesser = Browser::at(instance, address, FIREFOX);
        for _ in 0..10 {
            let wrong = signs_in(&mut guesser, name, "a wrong password").await;
            assert_eq!(wrong.0, StatusCode::UNAUTHORIZED, "{wrong:?}");
        }
    }
}

#[tokio::test]
async fn guessed_names_are_shown_when_they_exist_and_only_counted_otherwise() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (ann_id, _) = joined(&instance, &mut admin, "Ann").await;
    clock.advance(HOUR);
    visit(&mut admin).await;
    let mut guesser = Browser::at(&instance, "192.168.1.65", FIREFOX);
    for _ in 0..2 {
        signs_in(&mut guesser, "typed-by-mistake", "a wrong password").await;
    }
    assert!(!has_mark(&mut admin).await);
    clock.advance(HOUR);
    thirty_guess_at(&instance, "Ann").await;
    assert!(has_mark(&mut admin).await);
    let seen = page(&mut admin).await;
    let tries = &seen["wrong_tries"];
    assert_eq!(tries["passwords"], 32);
    assert_eq!(
        (&tries["nobody"], &tries["nobody_lately"]),
        (&json!(2), &json!(2))
    );
    let ann = json!([{
        "person_id": ann_id, "sign_in_name": "Ann", "has_code": true, "tries": 30, "lately": 30,
    }]);
    assert_eq!(tries["names"], ann);
    assert!(!seen.to_string().contains("typed-by-mistake"));
    let guessing = &seen["events"][0];
    assert_eq!(guessing["what"], "guessing");
    assert_eq!(
        (&guessing["person"], &guessing["tries"]),
        (&json!("Ann"), &json!(30))
    );
    assert_eq!(visit(&mut admin).await, ["guessing"]);
    assert!(!has_mark(&mut admin).await);

    // The same run goes on the next day: still one event, and nothing new.
    days_pass(&data, &clock, 1, &mut [&mut admin]).await;
    thirty_guess_at(&instance, "Ann").await;
    assert!(!has_mark(&mut admin).await);
    let events = page(&mut admin).await["events"].clone();
    assert_eq!(events.as_array().map(Vec::len), Some(1), "{events}");
    assert_eq!(events[0]["tries"], 60);
    // Two days later it is a new one, and what is lately is not.
    days_pass(&data, &clock, 3, &mut [&mut admin]).await;
    let quiet = page(&mut admin).await["wrong_tries"]["names"][0].clone();
    assert_eq!((&quiet["tries"], &quiet["lately"]), (&json!(60), &json!(0)));
    thirty_guess_at(&instance, "Ann").await;
    assert_eq!(visit(&mut admin).await, ["guessing"]);
    instance.stop().await;
}

/// What the page calls guessing and what puts the mark are the same.
#[tokio::test]
async fn guesses_on_both_sides_of_midnight_are_one_run() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    joined(&instance, &mut admin, "Ann").await;
    visit(&mut admin).await;
    guess_at(&instance, "Ann", &["192.168.1.66", "192.168.2.66"]).await;
    assert!(!has_mark(&mut admin).await);
    days_pass(&data, &clock, 1, &mut [&mut admin]).await;
    guess_at(&instance, "Ann", &["192.168.3.66"]).await;
    let seen = page(&mut admin).await;
    assert_eq!(seen["wrong_tries"]["names"][0]["lately"], 30);
    assert_eq!(seen["events"][0]["what"], "guessing");
    assert_eq!(seen["events"][0]["tries"], 30);
    assert_eq!(visit(&mut admin).await, ["guessing"]);
    instance.stop().await;
}

/// The days before a run go off the counts one by one.
#[tokio::test]
async fn guessing_never_shows_fewer_tries_than_make_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    joined(&instance, &mut admin, "Ann").await;
    guess_at(&instance, "Ann", &["192.168.1.66", "192.168.2.66"]).await;
    days_pass(&data, &clock, 1, &mut [&mut admin]).await;
    guess_at(&instance, "Ann", &["192.168.3.66"]).await;
    clock.advance(27 * DAY);
    admin.sign_in(&instance).await;
    for _ in 27..32 {
        days_pass(&data, &clock, 1, &mut [&mut admin]).await;
        let events = page(&mut admin).await["events"].clone();
        for event in events.as_array().expect("events") {
            assert_eq!(event["tries"], 30, "{event}");
        }
    }
    instance.stop().await;
}

/// The computer's clock ran ahead for a while, and was set right.
#[tokio::test]
async fn a_clock_that_was_wrong_neither_keeps_the_mark_nor_hides_what_follows() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (ann, _) = joined(&instance, &mut admin, "Ann").await;
    joined(&instance, &mut admin, "Ben").await;
    let ahead = 6 * HOUR;
    let promoted = json!({ "admin": true });
    clock.advance(ahead);
    admin.prove(&instance).await;
    assert_eq!(admin.change("PUT", &role(&ann), promoted).await, made());
    clock.turn_back(ahead);
    // Dated later than now, so it waits until then.
    assert!(!has_mark(&mut admin).await);
    assert!(visit(&mut admin).await.is_empty());

    clock.advance(ahead + HOUR);
    assert_eq!(visit(&mut admin).await, ["admin_made"]);
    clock.turn_back(ahead);
    thirty_guess_at(&instance, "Ben").await;
    assert!(has_mark(&mut admin).await);
    assert_eq!(visit(&mut admin).await, ["guessing"]);
    assert!(!has_mark(&mut admin).await);
    instance.stop().await;
}

/// Moments are kept in whole seconds.
#[tokio::test]
async fn what_happens_in_the_second_the_page_was_read_is_still_new() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (id, _) = joined(&instance, &mut admin, "Ann").await;
    admin.prove(&instance).await;
    let read = page(&mut admin).await;
    let promoted = json!({ "admin": true });
    assert_eq!(admin.change("PUT", &role(&id), promoted).await, made());
    let seen = json!({ "as_of": read["as_of"] });
    assert_eq!(admin.change("POST", SEEN, seen).await, made());
    assert!(has_mark(&mut admin).await);
    assert_eq!(visit(&mut admin).await, ["admin_made"]);
    assert!(!has_mark(&mut admin).await);
    instance.stop().await;
}

/// The mark on the Settings button, for each thing built so far.
#[tokio::test]
async fn each_notable_event_puts_the_mark_until_the_page_is_opened() {
    let data = data_folder();
    let clock = Clock::stopped_at(std::time::SystemTime::now());
    let (instance, mut admin) = begun(&data, &clock).await;
    admin.prove(&instance).await;
    let (ann_id, _) = joined(&instance, &mut admin, "Ann").await;
    flip(&mut admin, &instance, CONNECT, "true").await;
    let next = async |admin: &mut Browser| {
        assert!(has_mark(admin).await);
        let new = visit(admin).await;
        assert!(!has_mark(admin).await);
        // Moments are kept in whole seconds.
        instance.advance(Duration::from_secs(1));
        new
    };
    // An invite, an agent switch and an ordinary key are no news.
    let ordinary = asked("Laptop", "read");
    let (laptop, _) = make_at(&mut admin, &instance, FIRST_KEY, KEYS, ordinary).await;
    assert!(!has_mark(&mut admin).await);
    instance.advance(Duration::from_secs(1));

    let promoted = admin
        .change("PUT", &role(&ann_id), json!({ "admin": true }))
        .await;
    assert_eq!(promoted, made());
    assert_eq!(next(&mut admin).await, ["admin_made"]);
    let mut key = asked("House keeper", "admin");
    key["ends_at"] = json!(crate::people::written_time(instance.now() + 90 * DAY));
    make_at(&mut admin, &instance, FIRST_KEY, KEYS, key).await;
    let event = page(&mut admin).await["events"][0].clone();
    assert_eq!(
        (&event["by"], &event["key"]),
        (&json!(FIRST_ADMIN), &json!("House keeper"))
    );
    assert_eq!(next(&mut admin).await, ["admin_key_made"]);
    let ends_at = json!(crate::people::written_time(instance.now() + 90 * DAY));
    let raised = json!({ "level": "admin", "vaults": "every", "ends_at": ends_at });
    let raised = admin.change("PATCH", &key_at(&laptop), raised).await;
    assert_eq!(raised, made());
    assert_eq!(next(&mut admin).await, ["admin_key_made"]);
    flip(&mut admin, &instance, SECOND_STEP, "admins").await;
    assert_eq!(next(&mut admin).await, ["second_step_lifted"]);
    let lost = admin
        .change("POST", &losing_the_app(&ann_id), json!({}))
        .await;
    assert_eq!(lost, made());
    assert_eq!(next(&mut admin).await, ["code_removed"]);

    // With an admin's link.
    let (bram_id, mut bram) = joined_without_a_code(&instance, &mut admin, "Bram").await;
    let link = answered(&mut admin, &reset_link(&bram_id), json!({}))
        .await
        .1;
    assert!(!has_mark(&mut admin).await);
    let chosen = json!({ "code": link["code"], "password": ALONE_TOO });
    let reset = answered(&mut bram, "/api/v1/reset", chosen).await;
    assert_eq!(reset.0, StatusCode::OK, "{reset:?}");
    assert_eq!(next(&mut admin).await, ["way_in_reset"]);

    // With the command on the server.
    let settings = environment(data.path(), &[("PORT", "24824")]);
    let link = crate::server::reset_link(&settings, "Ann").expect("a link");
    let (_, code) = link.split_once('#').expect("a code");
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let chosen = json!({
        "code": code, "password": ALONE, "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, instance.now()),
    });
    let reset = answered(&mut phone, "/api/v1/reset", chosen).await;
    assert_eq!(reset.0, StatusCode::OK, "{reset:?}");
    let event = page(&mut admin).await["events"][0].clone();
    assert_eq!(event["person"], "Ann");
    assert_eq!(event.get("by"), None);
    assert!(has_mark(&mut admin).await);
    // Each admin has their own. Ann saw nothing since the day they became one.
    let anns = visit(&mut phone).await;
    assert!(anns.contains(&"second_step_lifted".to_string()), "{anns:?}");
    assert!(!anns.contains(&"admin_made".to_string()), "{anns:?}");
    assert!(has_mark(&mut admin).await);
    instance.stop().await;

    // A restart remembers what happened and what was seen.
    let instance = start(&data, &clock).await;
    admin.moves_to(&instance);
    phone.moves_to(&instance);
    assert!(!has_mark(&mut phone).await);
    assert_eq!(visit(&mut admin).await, ["way_in_reset"]);
    assert_eq!(
        page(&mut admin).await["events"].as_array().map(Vec::len),
        Some(7)
    );
    // A moment nobody has reached yet would hide what comes.
    let ahead = json!({ "as_of": crate::people::written_time(instance.now() + DAY) });
    let ahead = admin.change("POST", SEEN, ahead).await;
    assert_eq!(ahead.0, StatusCode::UNPROCESSABLE_ENTITY);
    instance.stop().await;
}

#[tokio::test]
async fn https_only_is_turned_on_from_https_alone() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = with_nothing_set(&data, &clock).await;
    flip(&mut admin, &instance, TRUSTED_PROXY, PROXY).await;
    let on = json!({ HTTPS_ONLY: "true" });
    let (status, answer) = save(&mut admin, on.clone(), Some(&instance.next_code())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        answer
            .to_string()
            .contains("open Hatchdoor at its https:// address first")
    );
    assert_eq!(status_of(&mut admin, HTTPS_ONLY).await, "false");

    let mut outside = Browser::at(&instance, "203.0.113.40", FIREFOX);
    outside.cookies = over_https(&admin);
    clock.advance(HOUR);
    let (status, answer) = save(&mut outside, on.clone(), None).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::FORBIDDEN, &json!("proof_needed"))
    );
    let (status, _) = save(&mut outside, on, Some(&instance.next_code())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(last_entries(&data, 1)[0]["settings"], json!([HTTPS_ONLY]));
    // The plain address at home is closed, and the proxy cannot be unnamed:
    // Hatchdoor would no longer see the HTTPS.
    assert_eq!(admin.ask("GET", GUARDED, None).await.status(), 403);
    let (status, answer) = save(&mut outside, json!({ TRUSTED_PROXY: "" }), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(outside.is_in().await);
    let (status, _) = save(&mut outside, json!({ HTTPS_ONLY: "false" }), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(admin.is_in().await);
    instance.stop().await;
}

/// The value of a setting as the page has it.
async fn status_of(admin: &mut Browser, key: &str) -> String {
    let page = page(admin).await;
    let settings = page["settings"].as_array().expect("settings");
    let row = settings.iter().find(|row| row["key"] == key).expect(key);
    row["value"].as_str().expect("value").to_string()
}

#[tokio::test]
async fn the_proxy_is_an_address_and_naming_it_asks_for_proof() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = with_nothing_set(&data, &clock).await;
    clock.advance(HOUR);
    for wrong in ["caddy", "172.20.0", "172.20.0.2, 10.0.0.1x"] {
        let (status, answer) = save(&mut admin, json!({ TRUSTED_PROXY: wrong }), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
        let told = answer.to_string();
        assert!(
            told.contains("Type an address in numbers, such as 172.20.0.2."),
            "{told}"
        );
    }
    let named = json!({ TRUSTED_PROXY: "172.20.0.2" });
    let (status, answer) = save(&mut admin, named.clone(), None).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::FORBIDDEN, &json!("proof_needed"))
    );
    let (status, _) = save(&mut admin, named, Some(&instance.next_code())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        last_entries(&data, 1)[0]["settings"],
        json!([TRUSTED_PROXY])
    );
    assert_eq!(status_of(&mut admin, TRUSTED_PROXY).await, "172.20.0.2");
    instance.stop().await;
}

/// Over HTTPS a browser needs another cookie than over plain HTTP, and until
/// the proxy has a name Hatchdoor takes the one for the other.
#[tokio::test]
async fn naming_the_proxy_over_https_keeps_the_admin_signed_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut at_home) = with_nothing_set(&data, &clock).await;
    let mut admin = Browser::at(&instance, PROXY, FIREFOX);
    admin.headers = vec![
        ("x-forwarded-for", "192.168.1.20"),
        ("x-forwarded-proto", "https"),
    ];
    admin.cookies.clone_from(&at_home.cookies);
    let arrival = page(&mut admin).await["arrival"].clone();
    assert_eq!(arrival["proxy_is_named"], false, "{arrival}");
    let named = json!({ TRUSTED_PROXY: PROXY });
    let (status, answer) = save(&mut admin, named, Some(&instance.next_code())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let arrival = page(&mut admin).await["arrival"].clone();
    assert_eq!(
        (&arrival["https"], &arrival["address"]),
        (&json!(true), &json!("192.168.1.20"))
    );
    let own = admin.page().await["sign_ins"].clone();
    assert_eq!(own.as_array().map(Vec::len), Some(1), "{own}");
    // The one from before may have been read on the way, and opens nothing.
    assert!(!at_home.is_in().await);
    // A save that changes nothing about it hands out no other.
    let before = admin.cookies.clone();
    let (status, _) = save(&mut admin, json!({ SIGN_IN_DAYS: "20" }), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(admin.cookies, before);
    instance.stop().await;
}

/// Nobody was there to hear of it, and nothing changed.
#[tokio::test]
async fn an_instance_that_begins_with_the_rule_lifted_has_no_news() {
    let data = data_folder();
    let clock = stopped_clock();
    let lifted = [(SECOND_STEP, "admins")];
    let instance = TestInstance::start(data.path(), &lifted, &clock).await;
    let instance = instance.expect("start");
    let cookie = instance.set_up(data.path()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("name and value");
    admin.cookies.push((name.to_string(), value.to_string()));
    assert_eq!(page(&mut admin).await["events"], json!([]));
    assert_eq!(status_of(&mut admin, SECOND_STEP).await, "admins");
    joined_without_a_code(&instance, &mut admin, "bram").await;
    instance.stop().await;
}

/// ADR-58 decision 17.
#[tokio::test]
async fn the_environment_sets_each_one_and_wins() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, mut ann) = joined(&instance, &mut admin, "Ann").await;
    visit(&mut admin).await;
    days_pass(&data, &clock, 5, &mut [&mut ann, &mut admin]).await;
    instance.stop().await;
    let before = activity(&data).len();
    let set = [
        WITH_A_PROXY,
        (SECOND_STEP, "admins"),
        (SIGN_IN_DAYS, "6"),
        (HTTPS_ONLY, "false"),
    ];
    let started = async |set: &[(&str, &str)]| {
        let instance = TestInstance::start(data.path(), set, &clock).await;
        instance.expect("start")
    };
    let instance = started(&set).await;
    admin.moves_to(&instance);
    ann.moves_to(&instance);
    assert!(ann.is_in().await);
    let entries = activity(&data).split_off(before);
    assert!(!entries.is_empty());
    assert_eq!(entries[0]["action"], "second_step_lifted");
    assert_eq!(entries[0]["settings"], json!([SECOND_STEP]));
    assert_eq!(visit(&mut admin).await, ["second_step_lifted"]);
    let rows = page(&mut admin).await["settings"].clone();
    for row in rows.as_array().expect("settings") {
        let key = row["key"].as_str().expect("key");
        if set.iter().any(|(set, _)| *set == key) {
            assert_eq!(row["source"], "environment", "{row}");
        }
    }
    for (key, value) in [
        (SECOND_STEP, "everyone"),
        (SIGN_IN_DAYS, "7"),
        (HTTPS_ONLY, "true"),
    ] {
        let (status, _) = save(&mut admin, json!({ key: value }), None).await;
        assert!(status.is_client_error(), "{key}");
    }
    instance.stop().await;

    // The same again is no news. Fewer days sign the older devices out.
    let recorded = activity(&data).len();
    let instance = started(&set).await;
    assert_eq!(activity(&data).len(), recorded);
    instance.stop().await;
    let fewer = [
        WITH_A_PROXY,
        (SECOND_STEP, "admins"),
        (SIGN_IN_DAYS, "3"),
        (HTTPS_ONLY, "false"),
    ];
    let instance = started(&fewer).await;
    ann.moves_to(&instance);
    assert!(!ann.is_in().await);
    let entries = activity(&data).split_off(recorded);
    let actions: Vec<&Value> = entries.iter().map(|entry| &entry["action"]).collect();
    let out = "person_signed_out";
    assert_eq!(actions, ["instance_settings_changed", out, out]);
    instance.stop().await;

    for (key, wrong) in [
        (SECOND_STEP, "sometimes"),
        (SIGN_IN_DAYS, "31"),
        (SIGN_IN_DAYS, "soon"),
    ] {
        let refused = TestInstance::start(data.path(), &[(key, wrong)], &clock).await;
        let why = refused.err().expect("a refused start").reason;
        assert!(why.contains(key) && !why.contains(wrong), "{why}");
    }
}

#[tokio::test]
async fn an_admin_key_changes_none_of_them() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    flip(&mut admin, &instance, CONNECT, "true").await;
    let mut key = asked("House keeper", "admin");
    key["ends_at"] = json!(crate::people::written_time(instance.now() + 90 * DAY));
    let (_, secret) = make_at(&mut admin, &instance, FIRST_KEY, KEYS, key).await;
    let before = activity(&data).len();
    for (key, value) in [
        (SECOND_STEP, "admins"),
        (SIGN_IN_DAYS, "7"),
        (TRUSTED_PROXY, "172.20.0.2"),
        (HTTPS_ONLY, "true"),
    ] {
        let change = json!({ "settings": { key: value } });
        let answer = mcp_tool_call(&instance.app, &secret, "change_settings", change).await;
        assert_ne!(super::agent_keys::came(&answer), "ok", "{key}: {answer}");
        let listed = mcp_tool_call(&instance.app, &secret, "get_settings", json!({})).await;
        assert!(!listed.to_string().contains(key), "{listed}");
    }
    assert_eq!(activity(&data).len(), before);
    instance.stop().await;
}
