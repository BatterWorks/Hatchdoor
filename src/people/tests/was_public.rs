//! After a public demo (ADR-63 decision 13): the same state folder started as
//! a demo, stopped, and started without the switch.

use super::managing::{joined, role};
use super::own_page::{Browser, CHROME, begun};
use super::vault_access::{came_to, set_up, with_vaults};
use super::*;
use crate::server::test_instance::TestInstance;

const DEMO: (&str, &str) = ("HATCHDOOR_DEMO_MODE", "true");
const NAMED: &str = crate::people::DEMO_PERSON;
const SECURITY: &str = "/api/v1/security";
const NEWS: &str = "/api/v1/security/news";
const PAGE: &str = "/api/v1/security/demo";
const LOOKED: &str = "/api/v1/security/demo/seen";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

async fn on(data: &TempDir, settings: &[(&str, &str)], clock: &Clock) -> TestInstance {
    let mut settings = settings.to_vec();
    settings.push(WITH_A_PROXY);
    let started = TestInstance::start(data.path(), &settings, clock).await;
    started.expect("start")
}

/// A demo that runs for `days`, stopped as a signal does.
async fn a_demo(data: &TempDir, person: Option<&str>, clock: &Clock, days: u32) {
    let mut settings = vec![DEMO];
    settings.extend(person.map(|name| (NAMED, name)));
    let demo = on(data, &settings, clock).await;
    clock.advance(DAY * days);
    demo.stop().await;
}

async fn read(browser: &mut Browser, uri: &str) -> Value {
    let answer = browser.ask("GET", uri, None).await;
    assert_eq!(answer.status(), StatusCode::OK, "{uri}");
    body(answer).await
}

/// The times their "Since you were last here" tells of.
async fn told(browser: &mut Browser) -> Vec<Value> {
    let page = browser.page().await;
    let notices = page["notices"].as_array().expect("notices").iter();
    notices
        .filter(|notice| notice["what"] == "public_demo")
        .map(|notice| notice["public_demo"].clone())
        .collect()
}

/// The time the line on top of Security is about.
async fn line(browser: &mut Browser) -> Value {
    read(browser, SECURITY).await["public_demo"]["look_at"].clone()
}

async fn settle_all(browser: &mut Browser) {
    let page = browser.page().await;
    let notices = page["notices"].as_array().expect("notices").iter();
    let ids: Vec<&Value> = notices.map(|notice| &notice["id"]).collect();
    let sent = json!({ "ids": ids, "mine": true });
    let settled = came_to(browser, "POST", "/api/v1/me/notices/settle", Some(sent)).await;
    assert_eq!(settled.0, 204, "{settled:?}");
}

fn time(from: &str, to: &str, person: Option<&str>, vaults: Option<u32>) -> Value {
    json!({ "from": from, "to": to, "person": person, "vaults": vaults })
}

/// When a clock says, as an answer writes it.
fn moment(clock: &Clock) -> String {
    crate::people::written_time(clock.now())
}

#[tokio::test]
async fn each_admin_is_told_once_and_the_line_stays_until_they_open_public_demo() {
    let (data, _) = with_vaults(&["Family", "Work"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    let (ann_id, mut ann) = joined(&instance, &mut robin, "Ann").await;
    let (_, mut bob) = joined(&instance, &mut robin, "Bob").await;
    let made_admin = json!({ "admin": true, "proof": instance.next_code() });
    let made = came_to(&mut robin, "PUT", &role(&ann_id), Some(made_admin)).await;
    assert_eq!(made.0, 204, "{made:?}");
    settle_all(&mut robin).await;
    settle_all(&mut ann).await;
    assert_eq!(line(&mut robin).await, Value::Null);
    assert_eq!(read(&mut robin, PAGE).await["last_time"], Value::Null);
    instance.stop().await;

    let from = moment(&clock);
    a_demo(&data, Some("ann"), &clock, 3).await;
    let to = moment(&clock);
    clock.advance(DAY);
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    ann.moves_to(&instance);
    bob.moves_to(&instance);
    // Their browsers were away longer than a sign-in lasts unused, or not.
    robin.sign_in(&instance).await;
    let it = time(&from, &to, Some("Ann"), None);
    assert_eq!(told(&mut robin).await, std::slice::from_ref(&it));
    assert_eq!(line(&mut robin).await, it);
    assert_eq!(read(&mut robin, NEWS).await["news"], true);

    settle_all(&mut robin).await;
    assert_eq!(told(&mut robin).await, Vec::<Value>::new());
    // The line has its own end, and looking at Security is not it.
    let seen = json!({ "as_of": read(&mut robin, SECURITY).await["as_of"] });
    let uri = "/api/v1/security/seen";
    assert_eq!(came_to(&mut robin, "POST", uri, Some(seen)).await.0, 204);
    assert_eq!(line(&mut robin).await, it);
    assert_eq!(read(&mut robin, NEWS).await["news"], true);
    let looked = came_to(&mut robin, "POST", LOOKED, None).await;
    assert_eq!(looked.0, 204, "{looked:?}");
    assert_eq!(line(&mut robin).await, Value::Null);
    assert_eq!(read(&mut robin, NEWS).await["news"], false);
    // The page goes on saying when it was.
    assert_eq!(read(&mut robin, PAGE).await["last_time"], it);
    instance.stop().await;

    // A later start tells nobody again.
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    assert_eq!(told(&mut robin).await, Vec::<Value>::new());
    assert_eq!(line(&mut robin).await, Value::Null);
    instance.stop().await;

    // The other admin still has both, and somebody who is none has neither.
    let people: Value =
        serde_json::from_slice(&std::fs::read(state_file(&data, "people.json")).expect("people"))
            .expect("json");
    let has = |name: &str| {
        let mut people = people["people"].as_array().expect("people").iter();
        let person = people.find(|person| person["sign_in_name"] == name);
        let person = person.expect("person");
        let is_told = person["notices"].to_string().contains("\"public_demo\"");
        (is_told, person["demo_to_look_at"].is_object())
    };
    assert_eq!(has("Ann"), (true, true));
    assert_eq!(has("Bob"), (false, false));
    assert_eq!(has(FIRST_ADMIN), (false, false));
}

#[tokio::test]
async fn with_nobody_picked_it_says_how_many_vaults_were_open() {
    let (data, _) = with_vaults(&["Family", "Work"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    let from = moment(&clock);
    a_demo(&data, None, &clock, 1).await;
    let to = moment(&clock);
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    robin.sign_in(&instance).await;
    let it = time(&from, &to, None, Some(2));
    assert_eq!(told(&mut robin).await, std::slice::from_ref(&it));
    assert_eq!(line(&mut robin).await, it);
    instance.stop().await;
}

/// A demo that is restarted is one time, as long as visitors see the same.
#[tokio::test]
async fn restarts_are_one_time_and_another_person_begins_the_next() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    let first = moment(&clock);
    a_demo(&data, None, &clock, 1).await;
    clock.advance(DAY);
    a_demo(&data, None, &clock, 1).await;
    let first_ended = moment(&clock);
    clock.advance(DAY);
    let second = moment(&clock);
    a_demo(&data, Some(FIRST_ADMIN), &clock, 1).await;
    let second_ended = moment(&clock);
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    robin.sign_in(&instance).await;
    let as_robin = time(&second, &second_ended, Some(FIRST_ADMIN), None);
    let both = [time(&first, &first_ended, None, Some(1)), as_robin.clone()];
    assert_eq!(told(&mut robin).await, both);
    assert_eq!(line(&mut robin).await, as_robin);
    instance.stop().await;
}

/// Cut off, it left no word of when. It counts as public until the start that
/// ends it, never as private while it was not.
#[tokio::test]
async fn a_demo_that_was_cut_off_ends_at_the_next_start() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    let from = moment(&clock);
    let instance_file = state_file(&data, "instance.json");
    let demo = on(&data, &[DEMO], &clock).await;
    let as_it_ran = std::fs::read(&instance_file).expect("instance file");
    demo.stop().await;
    std::fs::write(&instance_file, as_it_ran).expect("put back");
    clock.advance(DAY);
    let instance = on(&data, &[], &clock).await;
    let to = moment(&clock);
    robin.moves_to(&instance);
    robin.sign_in(&instance).await;
    assert_eq!(told(&mut robin).await, [time(&from, &to, None, Some(1))]);
    instance.stop().await;
}

#[tokio::test]
async fn whoever_sets_the_instance_up_is_told_of_a_demo_before_there_was_anybody() {
    let (data, _) = with_vaults(&["Family"]);
    let clock = stopped_clock();
    let from = moment(&clock);
    a_demo(&data, None, &clock, 1).await;
    let to = moment(&clock);
    // Started once with nobody setting it up.
    on(&data, &[], &clock).await.stop().await;
    clock.advance(DAY);
    let (instance, mut robin) = begun(&data, &clock).await;
    let it = time(&from, &to, None, Some(1));
    assert_eq!(told(&mut robin).await, std::slice::from_ref(&it));
    assert_eq!(line(&mut robin).await, it);
    instance.stop().await;
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    assert_eq!(told(&mut robin).await, [it]);
    instance.stop().await;
}

/// People files that cannot be read tell nobody. The start that can does.
#[tokio::test]
async fn a_start_with_damaged_people_files_keeps_it_for_the_next() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    let from = moment(&clock);
    a_demo(&data, None, &clock, 1).await;
    let to = moment(&clock);
    let people = state_file(&data, "people.json");
    let whole = std::fs::read(&people).expect("people");
    std::fs::write(&people, b"{").expect("damage");
    on(&data, &[], &clock).await.stop().await;
    std::fs::write(&people, whole).expect("mend");
    clock.advance(DAY);
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    robin.sign_in(&instance).await;
    assert_eq!(told(&mut robin).await, [time(&from, &to, None, Some(1))]);
    instance.stop().await;
}

/// A demo that was refused opened nothing, and one that runs says nothing of
/// an earlier one.
#[tokio::test]
async fn a_refused_start_was_never_public_and_a_visitor_hears_of_no_earlier_time() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut robin) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    let refused = [DEMO, (NAMED, "nobody-here")];
    let refused = TestInstance::start(data.path(), &refused, &clock).await;
    assert!(refused.is_err());
    let instance = on(&data, &[], &clock).await;
    robin.moves_to(&instance);
    assert_eq!(told(&mut robin).await, Vec::<Value>::new());
    instance.stop().await;

    a_demo(&data, Some(FIRST_ADMIN), &clock, 1).await;
    on(&data, &[], &clock).await.stop().await;
    let demo = on(&data, &[DEMO, (NAMED, FIRST_ADMIN)], &clock).await;
    let mut visitor = Browser::at(&demo, "203.0.113.9", CHROME);
    assert_eq!(told(&mut visitor).await, Vec::<Value>::new());
    assert_eq!(line(&mut visitor).await, Value::Null);
    assert_eq!(read(&mut visitor, NEWS).await["news"], false);
    let page = read(&mut visitor, PAGE).await;
    assert_eq!(page["last_time"], Value::Null);
    let looked = came_to(&mut visitor, "POST", LOOKED, None).await;
    assert_eq!(looked, (403, "demo_read_only".to_string()));
    demo.stop().await;
}

/// Word about a sign-in matters more than one more time as a demo.
#[tokio::test]
async fn it_pushes_out_no_notice_about_a_sign_in() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, _) = set_up(&data).await;
    let clock = instance.clock().clone();
    instance.stop().await;
    a_demo(&data, None, &clock, 1).await;
    on(&data, &[], &clock).await.stop().await;
    // As many new devices as a person is told of at once.
    let file = state_file(&data, "people.json");
    let mut people: Value =
        serde_json::from_slice(&std::fs::read(&file).expect("people")).expect("json");
    let notices = people["people"][0]["notices"].as_array_mut().expect("list");
    let mut about_a_device = notices.pop().expect("the one about the demo");
    about_a_device["what"] = json!("new_device");
    about_a_device["public_demo"] = Value::Null;
    *notices = (0..crate::people::NOTICES_KEPT)
        .map(|number| {
            let mut one = about_a_device.clone();
            one["id"] = json!(format!("device-{number}"));
            one
        })
        .collect();
    std::fs::write(&file, people.to_string()).expect("write");

    for _ in 0..2 {
        a_demo(&data, None, &clock, 1).await;
        on(&data, &[], &clock).await.stop().await;
        clock.advance(DAY);
    }
    let people: Value =
        serde_json::from_slice(&std::fs::read(&file).expect("people")).expect("json");
    let notices = people["people"][0]["notices"].as_array().expect("list");
    let about = |what: &str| notices.iter().filter(|one| one["what"] == what).count();
    assert_eq!(about("public_demo"), 2);
    assert_eq!(about("new_device"), crate::people::NOTICES_KEPT);
}
