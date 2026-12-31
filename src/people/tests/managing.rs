//! Adding, renaming, promoting and removing people, and the invite link,
//! through the assembled router with the moment set by the test.

use super::getting_back_in::{cancelling, losing_the_app, reset_link};
use super::own_page::{
    Browser, CHROME, FIREFOX, NEW_PASSWORD as PASSWORD, SECOND_KEY as KEY, begun, made, refused,
};
use super::*;
use crate::people::code_shown;

/// What a change that answers with more than a refusal came to.
pub(super) async fn answered(browser: &mut Browser, uri: &str, sent: Value) -> (StatusCode, Value) {
    let answer = browser.ask("POST", uri, Some(sent)).await;
    assert_eq!(answer.headers()["cache-control"], "no-store", "{uri}");
    (answer.status(), body(answer).await)
}

/// Add `name`, and return their ID and the code of their invite link.
pub(super) async fn invite(admin: &mut Browser, name: &str) -> (String, String) {
    let (status, added) = answered(admin, "/api/v1/people", json!({ "sign_in_name": name })).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let text = |value: &Value| value.as_str().expect("text").to_string();
    (text(&added["id"]), text(&added["code"]))
}

/// What the web app asks when somebody opens an invite link.
async fn open(browser: &mut Browser, code: &str) -> (StatusCode, Value) {
    answered(browser, "/api/v1/invite/check", json!({ "code": code })).await
}

/// Finish an invite with the password and the app of this file.
pub(super) async fn finish(
    browser: &mut Browser,
    instance: &TestInstance,
    code: &str,
) -> (StatusCode, Value) {
    let finished = json!({
        "code": code,
        "password": PASSWORD,
        "authenticator_key": KEY,
        "authenticator_code": code_shown(KEY, instance.now()),
    });
    answered(browser, "/api/v1/invite", finished).await
}

/// Invite `name` and have them join from a phone of their own.
pub(super) async fn joined(
    instance: &TestInstance,
    admin: &mut Browser,
    name: &str,
) -> (String, Browser) {
    let (id, code) = invite(admin, name).await;
    let mut phone = Browser::at(instance, "192.168.1.30", CHROME);
    let (status, _) = finish(&mut phone, instance, &code).await;
    assert_eq!(status, StatusCode::OK);
    (id, phone)
}

/// The list of people as this browser gets it, without the IDs.
pub(super) async fn people(browser: &mut Browser) -> Vec<Value> {
    let answer = browser.ask("GET", "/api/v1/people", None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["cache-control"], "no-store");
    let mut people = body(answer).await["people"]
        .as_array()
        .expect("people")
        .clone();
    for person in &mut people {
        person.as_object_mut().expect("person").remove("id");
    }
    people
}

pub(super) async fn own_id(browser: &mut Browser) -> String {
    let session = body(browser.ask("GET", "/api/v1/session", None).await).await;
    session["person"]["id"].as_str().expect("id").to_string()
}

pub(super) fn role(id: &str) -> String {
    format!("/api/v1/people/{id}/admin")
}

pub(super) fn name_of(id: &str) -> String {
    format!("/api/v1/people/{id}/sign-in-name")
}

pub(super) fn removal(id: &str) -> String {
    format!("/api/v1/people/{id}/remove")
}

fn new_link(id: &str) -> String {
    format!("/api/v1/people/{id}/invite")
}

/// The activity record without what every entry has: the last `count`.
pub(super) fn last_entries(data: &TempDir, count: usize) -> Vec<Value> {
    let mut entries = activity(data);
    entries.drain(..entries.len() - count);
    for entry in &mut entries {
        let entry = entry.as_object_mut().expect("entry");
        for every in ["at", "way_in", "address", "device"] {
            assert!(entry.remove(every).is_some(), "{every}");
        }
        for person in ["actor", "person"] {
            if let Some(person) = entry.get_mut(person) {
                *person = person["sign_in_name"].clone();
            }
        }
    }
    entries
}

#[tokio::test]
async fn an_invited_person_joins_in_one_visit_and_the_link_is_spent() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, code) = invite(&mut admin, " lotte ").await;

    // Opening it uses nothing up, however often, also where someone is
    // signed in.
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let invited =
        json!({ "sign_in_name": "lotte", "invited_by": FIRST_ADMIN, "code_optional": false });
    for browser in [&mut phone, &mut admin] {
        for _ in 0..2 {
            assert_eq!(
                open(browser, &code).await,
                (StatusCode::OK, invited.clone())
            );
        }
        assert!(browser.cookies.iter().all(|(_, value)| *value != code));
    }
    assert!(admin.is_in().await);

    // A password alone opens nothing, and says what is missing.
    let (status, asked) = answered(
        &mut phone,
        "/api/v1/invite",
        json!({ "code": code, "password": PASSWORD }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(asked["code"], "authenticator_setup_needed");
    assert!(asked["authenticator"]["key"].is_string());
    let (status, short) = answered(
        &mut phone,
        "/api/v1/invite",
        json!({ "code": code, "password": "short" }),
    )
    .await;
    assert_eq!(
        (status, &short["field"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("password"))
    );
    assert!(!phone.is_in().await);

    let (status, session) = finish(&mut phone, &instance, &code).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["person"]["sign_in_name"], "lotte");
    assert_eq!(session["person"]["admin"], false);
    assert!(phone.is_in().await);
    assert_eq!(phone.page().await["notices"], json!([]));

    let (status, dead) = finish(&mut phone, &instance, &code).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(dead["code"], "invite_link_dead");

    // And from then on they sign in like anybody.
    clock.advance(Duration::from_secs(30));
    let again = json!({
        "sign_in_name": "Lotte",
        "password": PASSWORD,
        "authenticator_code": code_shown(KEY, instance.now()),
    });
    let mut laptop = Browser::at(&instance, "192.168.1.31", FIREFOX);
    let (status, _) = answered(&mut laptop, "/api/v1/sign-in", again).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        last_entries(&data, 3),
        [
            json!({"action": "person_added", "actor": FIRST_ADMIN, "person": "lotte"}),
            json!({"action": "invite_used", "actor": "lotte"}),
            json!({"action": "signed_in", "actor": "lotte"}),
        ]
    );
    instance.stop().await;
    for (path, contents) in contents_under(data.path()) {
        assert!(!holds(&contents, &code), "{}", path.display());
    }
}

#[tokio::test]
async fn someone_renamed_while_they_join_is_told_and_the_link_still_works() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (id, code) = invite(&mut admin, "lotte").await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let as_name = |name: &str| {
        json!({
            "code": code,
            "sign_in_name": name,
            "password": PASSWORD,
            "authenticator_key": KEY,
            "authenticator_code": code_shown(KEY, instance.now()),
        })
    };
    let renamed = json!({ "sign_in_name": "charlotte" });
    assert_eq!(admin.change("PUT", &name_of(&id), renamed).await, made());

    let (status, refusal) = answered(&mut phone, "/api/v1/invite", as_name("lotte")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refusal["code"], "sign_in_name_changed");
    assert!(
        refusal["error"]
            .as_str()
            .expect("error")
            .contains("to charlotte.")
    );
    assert!(!phone.is_in().await);

    let (status, session) = answered(&mut phone, "/api/v1/invite", as_name("charlotte")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["person"]["sign_in_name"], "charlotte");
    instance.stop().await;
}

#[tokio::test]
async fn every_dead_invite_link_gets_the_same_words() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let mut dead = Vec::new();

    let (used_id, used) = invite(&mut admin, "used").await;
    assert_eq!(finish(&mut phone, &instance, &used).await.0, StatusCode::OK);
    dead.push(used);
    // Somebody who joined has no use for another one.
    assert_eq!(
        admin.change("POST", &new_link(&used_id), json!({})).await,
        refused(StatusCode::CONFLICT, "already_joined")
    );

    let (replaced_id, replaced) = invite(&mut admin, "replaced").await;
    let (status, fresh) = answered(&mut admin, &new_link(&replaced_id), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let fresh = fresh["code"].as_str().expect("code").to_string();
    dead.push(replaced);

    let (cancelled_id, cancelled) = invite(&mut admin, "cancelled").await;
    let removed = admin
        .change("POST", &removal(&cancelled_id), json!({}))
        .await;
    assert_eq!(removed, made());
    dead.push(cancelled);

    dead.push("no-such-code".to_string());
    dead.push(String::new());
    clock.advance(7 * DAY - Duration::from_secs(1));
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let signed_in = json!({
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_code": instance.code(),
    });
    let (status, _) = answered(&mut admin, "/api/v1/sign-in", signed_in).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(open(&mut phone, &fresh).await.0, StatusCode::OK);
    assert_eq!(
        people(&mut admin).await[2]["invite"],
        json!({"ends_at": "2027-01-22T08:00:00Z", "ran_out": false})
    );
    clock.advance(Duration::from_secs(1));
    dead.push(fresh);
    assert_eq!(
        people(&mut admin).await[2]["invite"],
        json!({"ends_at": "2027-01-22T08:00:00Z", "ran_out": true})
    );

    let mut words = Vec::new();
    for code in dead {
        words.push(open(&mut phone, &code).await);
        words.push(finish(&mut phone, &instance, &code).await);
    }
    assert_eq!(words[0].0, StatusCode::GONE);
    assert!(
        words.windows(2).all(|pair| pair[0] == pair[1]),
        "{words:#?}"
    );
    instance.stop().await;
}

#[tokio::test]
async fn the_link_starts_with_the_public_address_when_there_is_one() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let new = json!({ "sign_in_name": "lotte" });
    let (_, added) = answered(&mut admin, "/api/v1/people", new).await;
    assert_eq!(added["link"], Value::Null, "the web app knows its own");
    assert_eq!(added["ends_at"], "2027-01-22T08:00:00Z");
    instance.stop().await;

    let settings = [("HATCHDOOR_PUBLIC_URL", "https://notes.example.com/")];
    let instance = TestInstance::start(data.path(), &settings, &clock)
        .await
        .expect("start");
    let mut again = Browser::at(&instance, "192.168.1.20", FIREFOX);
    again.cookies.clone_from(&admin.cookies);
    let new = json!({ "sign_in_name": "wim" });
    let (_, added) = answered(&mut again, "/api/v1/people", new).await;
    let code = added["code"].as_str().expect("code");
    assert_eq!(
        added["link"],
        format!("https://notes.example.com/invite#{code}")
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_name_once_used_is_refused_and_one_nobody_signed_in_with_is_free() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, _) = joined(&instance, &mut admin, "tomas").await;
    let (wim, _) = joined(&instance, &mut admin, "zoë").await;
    let add = |name: &str| ("POST", "/api/v1/people", json!({ "sign_in_name": name }));
    let taken = refused(StatusCode::CONFLICT, "sign_in_name_taken");
    let used = refused(StatusCode::CONFLICT, "sign_in_name_used");

    let (method, uri, sent) = add("TOMAS");
    assert_eq!(admin.change(method, uri, sent).await, taken);
    let renamed = json!({ "sign_in_name": "thomas" });
    assert_eq!(admin.change("PUT", &name_of(&tomas), renamed).await, made());
    assert_eq!(
        admin.change("POST", &removal(&wim), json!({})).await,
        made()
    );
    for name in ["Tomas", "tomas", "ZOE\u{308}"] {
        let (method, uri, sent) = add(name);
        assert_eq!(admin.change(method, uri, sent).await, used, "{name}");
    }
    // Nor can anybody be renamed to one.
    let robin = own_id(&mut admin).await;
    for (name, answer) in [("zoë", &used), ("Thomas", &taken)] {
        let renamed = json!({ "sign_in_name": name });
        let refusal = admin.change("PUT", &name_of(&robin), renamed).await;
        assert_eq!(refusal, *answer, "{name}");
    }
    // The person who had it can have it back, in other capitals too.
    for name in ["Tomas", "tomas"] {
        let back = json!({ "sign_in_name": name });
        assert_eq!(admin.change("PUT", &name_of(&tomas), back).await, made());
    }
    let (method, uri, sent) = add("thomas");
    assert_eq!(admin.change(method, uri, sent).await, used);

    // Someone who never signed in leaves every name they had free, once they
    // are gone.
    let (bram, _) = invite(&mut admin, "bram").await;
    let renamed = json!({ "sign_in_name": "abraham" });
    assert_eq!(admin.change("PUT", &name_of(&bram), renamed).await, made());
    let (method, uri, sent) = add("Bram");
    assert_eq!(admin.change(method, uri, sent).await, used);
    assert_eq!(
        admin.change("POST", &removal(&bram), json!({})).await,
        made()
    );
    invite(&mut admin, "Bram").await;
    invite(&mut admin, "abraham").await;

    let (method, uri, sent) = add("no spaces");
    let refusal = admin.change(method, uri, sent).await;
    assert_eq!(
        refusal,
        refused(StatusCode::UNPROCESSABLE_ENTITY, "unusable")
    );
    instance.stop().await;
    // It holds over a restart: it is on file.
    let instance = start(&data, &clock).await;
    let mut again = Browser::at(&instance, "192.168.1.20", FIREFOX);
    again.cookies.clone_from(&admin.cookies);
    let (method, uri, sent) = add("THOMAS");
    assert_eq!(again.change(method, uri, sent).await, used);
    instance.stop().await;
}

#[tokio::test]
async fn a_rename_and_every_other_act_is_recorded_under_the_name_of_that_day() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let (bram, _) = invite(&mut admin, "bram").await;
    admin.prove(&instance).await;
    for (method, uri, sent) in [
        ("POST", new_link(&bram), json!({})),
        ("PUT", name_of(&tomas), json!({"sign_in_name": "thomas"})),
        ("PUT", role(&tomas), json!({"admin": true})),
        ("PUT", role(&tomas), json!({"admin": false})),
        // Nothing changes, so nothing is written.
        ("PUT", role(&tomas), json!({"admin": false})),
        ("PUT", name_of(&tomas), json!({"sign_in_name": "thomas"})),
        ("POST", removal(&bram), json!({})),
        ("POST", removal(&tomas), json!({})),
    ] {
        let answer = admin.ask(method, &uri, Some(sent)).await;
        assert!(answer.status().is_success(), "{uri} {}", answer.status());
    }
    assert!(!phone.is_in().await);
    let mut entries = last_entries(&data, 7);
    let signed_out = entries[6]["signed_out"].take();
    assert_eq!(signed_out.as_array().map(Vec::len), Some(1));
    entries[6]
        .as_object_mut()
        .expect("entry")
        .remove("signed_out");
    let by_robin = |action: &str, person: &str| json!({"action": action, "actor": FIRST_ADMIN, "person": person});
    let mut renamed = by_robin("person_renamed", "tomas");
    renamed["new_name"] = json!("thomas");
    assert_eq!(
        entries,
        [
            by_robin("person_added", "bram"),
            by_robin("invite_made_again", "bram"),
            renamed,
            by_robin("admin_made", "thomas"),
            by_robin("admin_unmade", "thomas"),
            by_robin("person_removed", "bram"),
            by_robin("person_removed", "thomas"),
        ]
    );
    instance.stop().await;
}

#[tokio::test]
async fn the_last_admin_keeps_the_role_and_stays_by_every_route() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let robin = own_id(&mut admin).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let (lotte, _) = invite(&mut admin, "lotte").await;
    let last = refused(StatusCode::CONFLICT, "last_admin");

    // Each of these unmakes or makes an admin, so it asks for proof first.
    for (method, uri, sent) in [
        ("PUT", role(&tomas), json!({"admin": true})),
        ("PUT", role(&robin), json!({"admin": false})),
        ("POST", removal(&robin), json!({})),
    ] {
        assert_eq!(
            admin.change(method, &uri, sent).await,
            refused(StatusCode::FORBIDDEN, "proof_needed"),
            "{uri}"
        );
    }
    admin.prove(&instance).await;
    // Nobody can sign in as lotte yet, so she would be no admin to rely on.
    let answer = admin
        .change("PUT", &role(&lotte), json!({"admin": true}))
        .await;
    assert_eq!(answer, refused(StatusCode::CONFLICT, "not_joined"));
    let down = json!({"admin": false});
    assert_eq!(admin.change("PUT", &role(&robin), down.clone()).await, last);
    assert_eq!(
        admin.change("POST", &removal(&robin), json!({})).await,
        last
    );

    let up = json!({"admin": true});
    assert_eq!(admin.change("PUT", &role(&tomas), up).await, made());
    assert_eq!(phone.page().await["admin"], true, "at the next request");
    assert_eq!(admin.change("PUT", &role(&robin), down).await, made());
    // Robin is an ordinary person at once, so the way back is through tomas.
    let up = json!({"admin": true});
    assert_eq!(
        admin.change("PUT", &role(&robin), up).await,
        refused(StatusCode::FORBIDDEN, "not_an_admin")
    );
    clock.advance(Duration::from_secs(30));
    let proof = json!({ "proof": code_shown(KEY, instance.now()) });
    let removed = phone.change("POST", &removal(&tomas), proof).await;
    assert_eq!(removed, last);
    assert!(phone.is_in().await);
    assert_eq!(
        phone.change("POST", &removal(&robin), json!({})).await,
        made()
    );
    assert!(!admin.is_in().await);
    instance.stop().await;
}

#[tokio::test]
async fn removing_a_person_ends_their_sign_ins_at_their_next_request() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    assert!(phone.is_in().await);
    assert_eq!(
        admin.change("POST", &removal(&tomas), json!({})).await,
        made()
    );
    assert!(!phone.is_in().await);
    clock.advance(Duration::from_secs(30));
    let again = json!({
        "sign_in_name": "tomas",
        "password": PASSWORD,
        "authenticator_code": code_shown(KEY, instance.now()),
    });
    let (status, answer) = answered(&mut phone, "/api/v1/sign-in", again).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer["code"], "wrong_name_or_password");
    // Every other change to them finds nobody.
    for (method, uri, sent) in [
        ("POST", removal(&tomas), json!({})),
        ("POST", new_link(&tomas), json!({})),
        ("PUT", name_of(&tomas), json!({"sign_in_name": "wim"})),
        (
            "POST",
            reset_link(&tomas),
            json!({"proof": instance.next_code()}),
        ),
        ("POST", cancelling(&tomas), json!({})),
        ("POST", losing_the_app(&tomas), json!({})),
    ] {
        assert_eq!(
            admin.change(method, &uri, sent).await,
            refused(StatusCode::NOT_FOUND, "person_not_found"),
            "{uri}"
        );
    }
    assert_eq!(people(&mut admin).await.len(), 1);
    instance.stop().await;
    // Their name stays on record, and nothing they signed in with.
    let file = std::fs::read(state_file(&data, "people.json")).expect("people");
    assert!(holds(&file, "tomas"));
    assert!(!holds(&file, KEY));
    let file: Value = serde_json::from_slice(&file).expect("json");
    assert_eq!(file["people"][1]["ways_in"], json!([]));
    let sign_ins = std::fs::read(state_file(&data, "sign-ins.json")).expect("sign-ins");
    assert!(!holds(&sign_ins, &tomas));
}

#[tokio::test]
async fn someone_who_is_no_admin_reads_the_list_and_changes_nothing() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let robin = own_id(&mut admin).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let (lotte, _) = invite(&mut admin, "lotte").await;
    let row = |name: &str, admin: bool, you: bool| json!({"sign_in_name": name, "admin": admin, "you": you});
    let mut waiting = row("lotte", false, false);
    waiting["invite"] = json!({"ends_at": "2027-01-22T08:00:00Z", "ran_out": false});
    assert_eq!(
        people(&mut phone).await,
        [
            row(FIRST_ADMIN, true, false),
            row("tomas", false, true),
            waiting.clone(),
        ]
    );
    // An admin also sees how each of them signs in.
    let ways = json!(["password", "authenticator"]);
    let mut first = row(FIRST_ADMIN, true, true);
    let mut second = row("tomas", false, false);
    first["signs_in_with"] = ways.clone();
    second["signs_in_with"] = ways;
    waiting["signs_in_with"] = json!([]);
    for each in [&mut first, &mut second, &mut waiting] {
        each["agent_keys"] = json!([]);
    }
    assert_eq!(people(&mut admin).await, [first, second, waiting]);

    let before = std::fs::read(state_file(&data, "people.json")).expect("people");
    let no = refused(StatusCode::FORBIDDEN, "not_an_admin");
    for (method, uri, sent) in [
        (
            "POST",
            "/api/v1/people".to_string(),
            json!({"sign_in_name": "wim"}),
        ),
        ("POST", new_link(&lotte), json!({})),
        ("PUT", name_of(&tomas), json!({"sign_in_name": "wim"})),
        ("PUT", name_of(&robin), json!({"sign_in_name": "wim"})),
        ("PUT", role(&tomas), json!({"admin": true})),
        ("PUT", role(&robin), json!({"admin": false})),
        ("POST", removal(&robin), json!({})),
        ("POST", removal(&tomas), json!({})),
        ("POST", removal("no-such-person"), json!({})),
        (
            "POST",
            reset_link(&robin),
            json!({"proof": instance.code()}),
        ),
        ("POST", cancelling(&robin), json!({})),
        (
            "POST",
            losing_the_app(&robin),
            json!({"proof": instance.code()}),
        ),
    ] {
        assert_eq!(phone.change(method, &uri, sent).await, no, "{uri}");
    }
    let after = std::fs::read(state_file(&data, "people.json")).expect("people");
    assert!(before == after, "not even a code was used up");
    instance.stop().await;
}
