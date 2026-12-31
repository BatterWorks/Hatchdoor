//! Getting back in: the reset link of an admin, the removed code and the
//! command on the server, through the assembled router.

use super::managing::{
    answered, finish, invite, joined, last_entries, own_id, people, removal, role,
};
use super::own_page::{
    Browser, CHROME, FIREFOX, NEW_PASSWORD as OLD_PASSWORD, SECOND_KEY as KEY, begun, made,
    refused, said,
};
use super::*;
use crate::people::files::{self, Loaded};
use crate::people::{code_shown, save_change};

const PASSWORD: &str = "seven slow barges";
/// The key in the app on the phone that replaces the lost one.
const NEW_KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const STEP: Duration = Duration::from_secs(30);
const MINUTE: Duration = Duration::from_secs(60);

pub(super) fn reset_link(id: &str) -> String {
    format!("/api/v1/people/{id}/reset-link")
}

pub(super) fn cancelling(id: &str) -> String {
    format!("/api/v1/people/{id}/reset-link/cancel")
}

pub(super) fn losing_the_app(id: &str) -> String {
    format!("/api/v1/people/{id}/authenticator/remove")
}

/// Make a reset link, proving it where asked, and return its code.
pub(super) async fn link_for(admin: &mut Browser, instance: &TestInstance, id: &str) -> String {
    let proof = json!({ "proof": instance.next_code() });
    let (status, link) = answered(admin, &reset_link(id), proof).await;
    assert_eq!(status, StatusCode::OK, "{link}");
    assert_eq!(link["link"], Value::Null, "the web app knows its own");
    link["code"].as_str().expect("code").to_string()
}

async fn open(browser: &mut Browser, code: &str) -> (StatusCode, Value) {
    answered(browser, "/api/v1/reset/check", json!({ "code": code })).await
}

/// Give the code the app with `key` shows, 30 seconds on.
async fn prove(
    browser: &mut Browser,
    instance: &TestInstance,
    code: &str,
    key: &str,
) -> (StatusCode, Value) {
    instance.next_code();
    let shown = code_shown(key, instance.now());
    let given = json!({ "code": code, "authenticator_code": shown });
    answered(browser, "/api/v1/reset/prove", given).await
}

/// Choose [`PASSWORD`], with whatever else goes along.
async fn choose(browser: &mut Browser, code: &str, with: Value) -> (StatusCode, Value) {
    let mut chosen = json!({ "code": code, "password": PASSWORD });
    for (name, value) in with.as_object().expect("fields") {
        chosen[name] = value.clone();
    }
    answered(browser, "/api/v1/reset", chosen).await
}

fn new_app(instance: &TestInstance) -> Value {
    json!({
        "authenticator_key": NEW_KEY,
        "authenticator_code": code_shown(NEW_KEY, instance.now()),
    })
}

/// The status and the code of an answer.
fn short((status, answer): (StatusCode, Value)) -> (StatusCode, String) {
    let code = answer["code"].as_str().unwrap_or_default();
    (status, code.to_string())
}

/// Sign `name` in 30 seconds on, with the code of the app holding `key`.
async fn sign_in(
    browser: &mut Browser,
    instance: &TestInstance,
    name: &str,
    password: &str,
    key: &str,
) -> (StatusCode, String) {
    instance.next_code();
    let given = json!({
        "sign_in_name": name,
        "password": password,
        "authenticator_code": code_shown(key, instance.now()),
    });
    short(answered(browser, "/api/v1/sign-in", given).await)
}

fn is_in() -> (StatusCode, String) {
    refused(StatusCode::OK, "")
}

fn dead() -> (StatusCode, String) {
    refused(StatusCode::GONE, "reset_link_dead")
}

/// The command on the server for `name`: the code of the link it prints.
pub(super) fn from_the_server(data: &TempDir, name: &str) -> String {
    let link = crate::server::reset_link(&environment(data.path(), &[("PORT", "24824")]), name)
        .expect("a link");
    let code = link.strip_prefix("http://localhost:24824/reset#");
    code.unwrap_or_else(|| panic!("{link}")).to_string()
}

#[tokio::test]
async fn a_reset_link_takes_a_new_password_only_after_the_code() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;

    // The admin proves it first, and only the person it is for is asked more.
    assert_eq!(
        admin.change("POST", &reset_link(&tomas), json!({})).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    let code = link_for(&mut admin, &instance, &tomas).await;
    let listed = people(&mut admin).await;
    assert_eq!(
        listed[1]["reset_link"],
        json!({"ends_at": "2027-01-16T08:00:30Z", "made_on_server": false})
    );
    assert_eq!(listed[0].get("reset_link"), None);
    let seen = people(&mut phone).await;
    assert_eq!(seen[1].get("reset_link"), None, "no admin");

    let mut laptop = Browser::at(&instance, "203.0.113.40", FIREFOX);
    let page = json!({ "sign_in_name": "tomas", "authenticator_code_needed": true, "code_optional": false });
    for _ in 0..2 {
        assert_eq!(
            open(&mut laptop, &code).await,
            (StatusCode::OK, page.clone())
        );
    }

    // No password without the code, whatever else is sent.
    let unproved = refused(StatusCode::FORBIDDEN, "reset_proof_needed");
    for with in [json!({}), json!({ "proof": "made-up" }), new_app(&instance)] {
        assert_eq!(short(choose(&mut laptop, &code, with).await), unproved);
    }
    let (status, wrong) = prove(&mut laptop, &instance, &code, NEW_KEY).await;
    assert_eq!(
        (status, &wrong["field"]),
        (StatusCode::UNAUTHORIZED, &json!("authenticator_code"))
    );
    let (status, proved) = prove(&mut laptop, &instance, &code, KEY).await;
    assert_eq!(status, StatusCode::OK, "{proved}");
    let proof = json!({ "proof": proved["proof"] });

    // The old password works until the link is used.
    let mut tablet = Browser::at(&instance, "192.168.1.31", CHROME);
    assert_eq!(
        sign_in(&mut tablet, &instance, "tomas", OLD_PASSWORD, KEY).await,
        is_in()
    );
    let (status, answer) = answered(
        &mut laptop,
        "/api/v1/reset",
        json!({ "code": code, "password": "short", "proof": proved["proof"] }),
    )
    .await;
    assert_eq!(
        (status, &answer["field"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("password"))
    );
    assert!(phone.is_in().await && tablet.is_in().await);

    let (status, session) = choose(&mut laptop, &code, proof.clone()).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["person"]["sign_in_name"], "tomas");
    assert!(laptop.is_in().await);
    assert!(!phone.is_in().await && !tablet.is_in().await);
    assert!(admin.is_in().await);
    assert_eq!(short(choose(&mut laptop, &code, proof).await), dead());
    assert_eq!(people(&mut admin).await[1].get("reset_link"), None);

    assert_eq!(
        last_entries(&data, 3)[0],
        json!({"action": "reset_link_made", "actor": FIRST_ADMIN, "person": "tomas"})
    );
    let mut used = last_entries(&data, 1).remove(0);
    let ended = used["signed_out"].take();
    assert_eq!(ended.as_array().map(Vec::len), Some(2));
    assert_eq!(
        used,
        json!({"action": "reset_link_used", "actor": "tomas", "signed_out": null})
    );

    // The old password is gone, the app is the same, and the phone hears why.
    let (status, _) = sign_in(&mut phone, &instance, "tomas", OLD_PASSWORD, KEY).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        sign_in(&mut phone, &instance, "tomas", PASSWORD, KEY).await,
        is_in()
    );
    let notices = phone.page().await["notices"].clone();
    let reset = notices
        .as_array()
        .expect("notices")
        .iter()
        .find(|notice| notice["what"] == "password_reset")
        .expect("the reset");
    assert_eq!(reset["by"], FIRST_ADMIN);
    assert_eq!(reset["address"], "203.0.113.40");
    instance.stop().await;
    let secrets = [code, proved["proof"].as_str().expect("proof").to_string()];
    for (path, contents) in contents_under(data.path()) {
        for secret in secrets.iter().map(String::as_str).chain([PASSWORD]) {
            assert!(!holds(&contents, secret), "{}", path.display());
        }
    }
}

#[tokio::test]
async fn removing_a_code_signs_them_out_and_the_next_sign_in_adds_another() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    assert_eq!(
        admin
            .change("POST", &losing_the_app(&tomas), json!({}))
            .await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    assert!(phone.is_in().await);
    let proof = json!({ "proof": instance.next_code() });
    assert_eq!(
        admin.change("POST", &losing_the_app(&tomas), proof).await,
        made()
    );
    assert!(!phone.is_in().await);
    assert!(admin.is_in().await);
    assert_eq!(
        people(&mut admin).await[1]["signs_in_with"],
        json!(["password"])
    );
    let mut removed = last_entries(&data, 1).remove(0);
    let ended = removed["signed_out"].take();
    assert_eq!(ended.as_array().map(Vec::len), Some(1));
    assert_eq!(
        removed,
        json!({
            "action": "authenticator_removed",
            "actor": FIRST_ADMIN,
            "person": "tomas",
            "signed_out": null,
        })
    );
    // Once more changes nothing and is no entry.
    let entries = activity(&data).len();
    assert_eq!(
        admin
            .change("POST", &losing_the_app(&tomas), json!({}))
            .await,
        made()
    );
    assert_eq!(activity(&data).len(), entries);

    // Their password still is theirs, and brings them to a new app.
    let mut given = json!({ "sign_in_name": "tomas", "password": OLD_PASSWORD });
    let asked = answered(&mut phone, "/api/v1/sign-in", given.clone()).await;
    assert_eq!(
        short(asked),
        refused(StatusCode::UNAUTHORIZED, "authenticator_setup_needed")
    );
    for (name, value) in new_app(&instance).as_object().expect("fields") {
        given[name] = value.clone();
    }
    let done = answered(&mut phone, "/api/v1/sign-in", given).await;
    assert_eq!(done.0, StatusCode::OK);
    // On the device they always use: no device of theirs did this.
    let notices = phone.page().await["notices"].clone();
    assert_eq!(notices.as_array().map(Vec::len), Some(1), "{notices}");
    assert_eq!(notices[0]["what"], "authenticator_removed");
    assert_eq!(notices[0]["by"], FIRST_ADMIN);
    for theirs in ["device", "address", "place"] {
        assert_eq!(notices[0][theirs], Value::Null, "where the admin was");
    }
    instance.stop().await;
}

#[tokio::test]
async fn a_link_for_someone_without_a_code_asks_none_and_has_them_add_one() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    // Made while they had one, which they then turn out to have lost too.
    let code = link_for(&mut admin, &instance, &tomas).await;
    let (status, proved) = prove(&mut phone, &instance, &code, KEY).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        admin
            .change("POST", &losing_the_app(&tomas), json!({}))
            .await,
        made()
    );
    let page = json!({ "sign_in_name": "tomas", "authenticator_code_needed": false, "code_optional": false });
    assert_eq!(open(&mut phone, &code).await, (StatusCode::OK, page));
    let needed = refused(StatusCode::UNAUTHORIZED, "authenticator_setup_needed");
    assert_eq!(
        short(prove(&mut phone, &instance, &code, KEY).await),
        needed
    );
    let without = json!({ "proof": proved["proof"] });
    assert_eq!(short(choose(&mut phone, &code, without).await), needed);
    let with_app = new_app(&instance);
    assert_eq!(choose(&mut phone, &code, with_app).await.0, StatusCode::OK);
    assert_eq!(
        last_entries(&data, 2)
            .iter()
            .map(|entry| entry["action"].clone())
            .collect::<Vec<_>>(),
        ["reset_link_used", "authenticator_added"]
    );
    let mut laptop = Browser::at(&instance, "192.168.1.31", FIREFOX);
    assert_eq!(
        sign_in(&mut laptop, &instance, "tomas", PASSWORD, NEW_KEY).await,
        is_in()
    );
    instance.stop().await;
}

/// The proof is of the app that was on file, within 15 minutes, for one link.
#[tokio::test]
async fn a_proof_ends_with_its_time_its_link_and_the_app_it_came_from() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let unproved = refused(StatusCode::FORBIDDEN, "reset_proof_needed");
    let proof_of = |(status, given): (StatusCode, Value)| {
        assert_eq!(status, StatusCode::OK, "{given}");
        json!({ "proof": given["proof"] })
    };
    let mut laptop = Browser::at(&instance, "192.168.1.31", FIREFOX);

    let first = link_for(&mut admin, &instance, &tomas).await;
    let late = proof_of(prove(&mut laptop, &instance, &first, KEY).await);
    clock.advance(15 * MINUTE);
    assert_eq!(
        short(choose(&mut laptop, &first, late).await),
        unproved,
        "15 minutes on"
    );

    let of_first = proof_of(prove(&mut laptop, &instance, &first, KEY).await);
    let second = link_for(&mut admin, &instance, &tomas).await;
    assert_eq!(
        short(choose(&mut laptop, &second, of_first).await),
        unproved
    );

    let of_old_app = proof_of(prove(&mut laptop, &instance, &second, KEY).await);
    // They sign in with another app meanwhile, on their own page.
    instance.next_code();
    let proof = json!({ "proof": code_shown(KEY, instance.now()) });
    assert_eq!(
        phone.change("POST", "/api/v1/me/proof", proof).await,
        made()
    );
    let app = new_app(&instance);
    let changed = phone.change("PUT", "/api/v1/me/authenticator", app).await;
    assert_eq!(changed, made());
    assert_eq!(
        short(choose(&mut laptop, &second, of_old_app).await),
        unproved
    );
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_gets_nobody_but_others_back_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let robin = own_id(&mut admin).await;
    let before = std::fs::read(state_file(&data, "people.json")).expect("people");
    let proof = json!({ "proof": instance.next_code() });
    for uri in [reset_link(&robin), losing_the_app(&robin)] {
        assert_eq!(
            admin.change("POST", &uri, proof.clone()).await,
            refused(StatusCode::FORBIDDEN, "not_yourself"),
            "{uri}"
        );
    }
    let after = std::fs::read(state_file(&data, "people.json")).expect("people");
    assert!(before == after, "not even the code was used up");

    // Another admin is somebody else, and one who never joined has an invite.
    let (tomas, _) = joined(&instance, &mut admin, "tomas").await;
    let to_admin = json!({ "admin": true, "proof": instance.next_code() });
    assert_eq!(admin.change("PUT", &role(&tomas), to_admin).await, made());
    let (status, _) = answered(&mut admin, &reset_link(&tomas), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let (lotte, _) = invite(&mut admin, "lotte").await;
    assert_eq!(
        admin.change("POST", &reset_link(&lotte), json!({})).await,
        refused(StatusCode::CONFLICT, "not_joined")
    );
    instance.stop().await;
}

#[tokio::test]
async fn every_dead_reset_link_gets_the_same_words() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let mut dead_ones = vec!["no-such-code".to_string(), String::new()];

    let replaced = link_for(&mut admin, &instance, &tomas).await;
    let cancelled = link_for(&mut admin, &instance, &tomas).await;
    assert_eq!(open(&mut phone, &cancelled).await.0, StatusCode::OK);
    assert_eq!(
        admin.change("POST", &cancelling(&tomas), json!({})).await,
        made()
    );
    assert_eq!(
        last_entries(&data, 1),
        [json!({"action": "reset_link_cancelled", "actor": FIRST_ADMIN, "person": "tomas"})]
    );
    // With nothing to cancel, nothing happened.
    let entries = activity(&data).len();
    assert_eq!(
        admin.change("POST", &cancelling(&tomas), json!({})).await,
        made()
    );
    assert_eq!(activity(&data).len(), entries);
    dead_ones.extend([replaced, cancelled]);

    let used = link_for(&mut admin, &instance, &tomas).await;
    let (_, proved) = prove(&mut phone, &instance, &used, KEY).await;
    let proof = json!({ "proof": proved["proof"] });
    assert_eq!(choose(&mut phone, &used, proof).await.0, StatusCode::OK);
    dead_ones.push(used);

    let (wim, _) = joined(&instance, &mut admin, "wim").await;
    let of_removed = link_for(&mut admin, &instance, &wim).await;
    let removed = admin.change("POST", &removal(&wim), json!({})).await;
    assert_eq!(removed, made());
    dead_ones.push(of_removed);

    let expired = link_for(&mut admin, &instance, &tomas).await;
    clock.advance(DAY - Duration::from_secs(1));
    assert_eq!(open(&mut phone, &expired).await.0, StatusCode::OK);
    clock.advance(Duration::from_secs(1));
    dead_ones.push(expired);
    // A day without use ended the admin's sign-in.
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    assert_eq!(
        sign_in(
            &mut admin,
            &instance,
            FIRST_ADMIN,
            FIRST_PASSWORD,
            FIRST_KEY
        )
        .await,
        is_in()
    );
    assert_eq!(people(&mut admin).await[1].get("reset_link"), None);

    let mut words = Vec::new();
    for code in dead_ones {
        words.push(open(&mut phone, &code).await);
        words.push(choose(&mut phone, &code, new_app(&instance)).await);
        words.push(prove(&mut phone, &instance, &code, KEY).await);
    }
    assert_eq!(short(words[0].clone()), dead());
    assert!(
        words.windows(2).all(|pair| pair[0] == pair[1]),
        "{words:#?}"
    );
    instance.stop().await;
}

/// The command reads the machine's own clock, so these run on it too.
#[tokio::test]
async fn the_command_lets_an_admin_back_in_and_changes_nothing_before() {
    let data = data_folder();
    let clock = Clock::default();
    let environment = environment(data.path(), &[]);
    let command = |name: &str| crate::server::reset_link(&environment, name);
    let error = command(FIRST_ADMIN).expect_err("no instance here yet");
    assert!(error.contains("Start Hatchdoor first"), "{error}");
    assert!(!data.path().join("state").exists(), "nothing was written");
    let instance = start(&data, &clock).await;
    let error = command(FIRST_ADMIN).expect_err("nobody is on file");
    assert!(error.contains("--setup-link"), "{error}");
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let set_up = json!({
        "code": setup_code(data.path(), "setup-link.txt"),
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_key": FIRST_KEY,
        "authenticator_code": instance.code(),
    });
    let (status, _) = answered(&mut laptop, "/api/v1/setup", set_up).await;
    assert_eq!(status, StatusCode::OK);
    let error = command("nobody").expect_err("not on file");
    assert!(error.contains("'nobody'"), "{error}");

    let files = ["people.json", "sign-ins.json", "activity.jsonl"];
    let on_file = || files.map(|name| std::fs::read(state_file(&data, name)).expect(name));
    let before = on_file();
    let first = from_the_server(&data, " ROBIN ");
    let code = from_the_server(&data, FIRST_ADMIN);
    assert!(before == on_file(), "the command only prints");
    assert!(laptop.is_in().await);
    assert_eq!(short(open(&mut laptop, &first).await), dead());
    let ours = &people(&mut laptop).await[0]["reset_link"];
    assert_eq!(ours["made_on_server"], true);

    // Neither the old password nor the old code: a new one of each.
    let mut elsewhere = Browser::at(&instance, "192.168.1.31", CHROME);
    let page = json!({ "sign_in_name": FIRST_ADMIN, "authenticator_code_needed": false, "code_optional": false });
    assert_eq!(open(&mut elsewhere, &code).await, (StatusCode::OK, page));
    assert_eq!(
        short(choose(&mut elsewhere, &code, json!({})).await),
        refused(StatusCode::UNAUTHORIZED, "authenticator_setup_needed")
    );
    assert!(laptop.is_in().await, "not used yet");
    let (status, session) = choose(&mut elsewhere, &code, new_app(&instance)).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["person"]["admin"], true);
    assert!(elsewhere.is_in().await && !laptop.is_in().await);
    assert_eq!(
        short(choose(&mut elsewhere, &code, new_app(&instance)).await),
        dead()
    );
    assert_eq!(people(&mut elsewhere).await[0].get("reset_link"), None);

    let entries = activity(&data);
    let [reset, app] = &entries[entries.len() - 2..] else {
        panic!("{entries:?}");
    };
    assert_eq!(reset["action"], "reset_link_used");
    assert_eq!(reset["actor"], json!({ "server": true }));
    assert_eq!(reset["way_in"], "server");
    assert_eq!(reset["person"]["sign_in_name"], FIRST_ADMIN);
    assert_eq!(reset["signed_out"].as_array().map(Vec::len), Some(1));
    assert_eq!(app["action"], "authenticator_replaced");
    assert_eq!(app["actor"]["sign_in_name"], FIRST_ADMIN);
    instance.stop().await;
    for (path, contents) in contents_under(data.path()) {
        assert!(!holds(&contents, &code), "{}", path.display());
    }
}

/// A stopped clock at the machine's own time, so that the command's link and
/// the codes of an app both work.
#[tokio::test]
async fn the_newest_link_counts_whoever_made_it() {
    let data = data_folder();
    let clock = Clock::stopped_at(std::time::SystemTime::now());
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let is_live = refused(StatusCode::OK, "");

    let by_admin = link_for(&mut admin, &instance, &tomas).await;
    let by_server = from_the_server(&data, "tomas");
    assert_eq!(short(open(&mut phone, &by_admin).await), dead());
    assert_eq!(short(open(&mut phone, &by_server).await), is_live);
    let (_, newer) = answered(&mut admin, &reset_link(&tomas), json!({})).await;
    let newer = newer["code"].as_str().expect("code").to_string();
    assert_eq!(short(open(&mut phone, &by_server).await), dead());
    assert_eq!(short(open(&mut phone, &newer).await), is_live);

    let again = from_the_server(&data, "tomas");
    // One for somebody else leaves theirs alone.
    from_the_server(&data, FIRST_ADMIN);
    assert_eq!(short(open(&mut phone, &again).await), is_live);
    let cancelled = admin.change("POST", &cancelling(&tomas), json!({})).await;
    assert_eq!(cancelled, made());
    for code in [&again, &newer] {
        assert_eq!(short(open(&mut phone, code).await), dead());
    }

    // Used, it says who was behind it: nobody but the server.
    let used = from_the_server(&data, "tomas");
    let mut laptop = Browser::at(&instance, "192.168.1.31", FIREFOX);
    let done = choose(&mut laptop, &used, new_app(&instance)).await;
    assert_eq!(done.0, StatusCode::OK);
    clock.advance(STEP);
    assert_eq!(
        sign_in(&mut phone, &instance, "tomas", PASSWORD, NEW_KEY).await,
        is_in()
    );
    let of_laptop = |what: &str| said(what, "Firefox on Linux");
    assert_eq!(
        phone.news().await,
        [
            of_laptop("new_device"),
            of_laptop("password_reset_from_server"),
            of_laptop("authenticator_replaced"),
        ]
    );
    // A file of the command that cannot be read makes no link work, and stops
    // nobody.
    std::fs::write(state_file(&data, "reset-links.json"), "{").expect("write");
    assert_eq!(people(&mut admin).await.len(), 2);
    assert_eq!(short(open(&mut phone, &used).await), dead());
    let fresh = from_the_server(&data, "tomas");
    assert_eq!(short(open(&mut phone, &fresh).await), is_live);
    instance.stop().await;
}

/// The command also helps someone whose invite nobody can find.
#[tokio::test]
async fn the_command_lets_an_invited_person_in_and_ends_their_invite() {
    let data = data_folder();
    let clock = Clock::stopped_at(std::time::SystemTime::now());
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, invited) = invite(&mut admin, "lotte").await;
    let code = from_the_server(&data, "lotte");
    let mut phone = Browser::at(&instance, "192.168.1.30", CHROME);
    let done = choose(&mut phone, &code, new_app(&instance)).await;
    assert_eq!(done.0, StatusCode::OK);
    assert_eq!(people(&mut admin).await[1].get("invite"), None);
    assert_eq!(
        finish(&mut phone, &instance, &invited).await.0,
        StatusCode::GONE
    );
    instance.stop().await;
}

/// Somebody renamed while the page was open signs in under a name they know.
#[tokio::test]
async fn someone_renamed_during_a_reset_is_told() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, mut phone) = joined(&instance, &mut admin, "tomas").await;
    let code = link_for(&mut admin, &instance, &tomas).await;
    let (_, proved) = prove(&mut phone, &instance, &code, KEY).await;
    let uri = super::managing::name_of(&tomas);
    let renamed = json!({ "sign_in_name": "thomas" });
    assert_eq!(admin.change("PUT", &uri, renamed).await, made());
    let as_name = |name: &str| json!({ "proof": proved["proof"], "sign_in_name": name });
    let (status, told) = choose(&mut phone, &code, as_name("tomas")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(told["code"], "sign_in_name_changed");
    let words = told["error"].as_str().expect("error");
    assert!(words.contains("to thomas."), "{words}");
    let done = choose(&mut phone, &code, as_name("thomas")).await;
    assert_eq!(done.0, StatusCode::OK);
    instance.stop().await;
}

/// Two people with the same link, or one who pressed twice: it works once.
#[tokio::test]
async fn a_link_used_twice_at_once_works_once() {
    let data = data_folder();
    let clock = Clock::stopped_at(std::time::SystemTime::now());
    let (instance, mut admin) = begun(&data, &clock).await;
    joined(&instance, &mut admin, "tomas").await;
    let code = from_the_server(&data, "tomas");
    let mut one = Browser::at(&instance, "192.168.1.30", CHROME);
    let mut other = Browser::at(&instance, "203.0.113.40", FIREFOX);
    let (first, second) = tokio::join!(
        choose(&mut one, &code, new_app(&instance)),
        choose(&mut other, &code, new_app(&instance)),
    );
    let mut came_to = [first.0, second.0];
    came_to.sort();
    assert_eq!(came_to, [StatusCode::OK, StatusCode::GONE]);
    instance.stop().await;
}

/// What a crash between two writes leaves: the change was cut at `people.json`,
/// which nothing can replace while it is a folder with a file in it.
#[tokio::test]
async fn a_change_that_is_cut_short_leaves_nobody_signed_in_who_should_not_be() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (tomas, _) = joined(&instance, &mut admin, "tomas").await;
    instance.stop().await;
    let Loaded::Usable(before) = files::load(&data.path().join("state")) else {
        panic!("usable");
    };
    let mut after = before.clone();
    after
        .person_mut(&tomas)
        .expect("tomas")
        .use_authenticator(None);
    let theirs = after.sign_out(&tomas, |_| true);
    assert_eq!(theirs.len(), 1);
    let mut begins = before.sign_ins[0].clone();
    begins.fingerprint = "one that begins".to_string();
    after.sign_ins.push(begins);

    let people_file = state_file(&data, "people.json");
    std::fs::remove_file(&people_file).expect("remove");
    std::fs::create_dir_all(people_file.join("in the way")).expect("folder");
    save_change(&data.path().join("state"), &before, &after).expect_err("cut");

    let text = std::fs::read_to_string(state_file(&data, "sign-ins.json")).expect("sign-ins");
    assert!(!text.contains(&tomas), "the lost phone is signed out");
    assert!(!text.contains("one that begins"));
    assert!(text.contains(&before.sign_ins[0].fingerprint));
}

/// ADR-61 decision 8 holds for the commands too.
#[tokio::test]
async fn the_commands_take_lost_people_files_for_damage() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    instance.stop().await;
    let command = environment(data.path(), &[]);
    for file in ["people.json", "sign-ins.json"] {
        std::fs::remove_file(state_file(&data, file)).expect("remove");
    }
    for answer in [
        crate::server::reset_link(&command, FIRST_ADMIN),
        fresh_setup_link(&command),
    ] {
        let why = answer.expect_err("no link");
        assert!(
            why.contains("people.json") && why.contains("backup"),
            "{why}"
        );
    }
}

#[tokio::test]
async fn commands_at_the_same_time_keep_each_others_links() {
    let data = data_folder();
    // The command goes by the real time.
    let (instance, mut admin) = begun(&data, &Clock::default()).await;
    let mut names = Vec::new();
    for name in ["tomas", "lotte", "bram", "nora"] {
        invite(&mut admin, name).await;
        names.push(name);
    }
    let links: Vec<String> = std::thread::scope(|scope| {
        let runs: Vec<_> = names
            .iter()
            .map(|name| scope.spawn(|| from_the_server(&data, name)))
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });
    for (name, code) in names.iter().zip(links) {
        let mut browser = Browser::at(&instance, "203.0.113.9", FIREFOX);
        assert_eq!(open(&mut browser, &code).await.0, StatusCode::OK, "{name}");
    }
    instance.stop().await;
}
