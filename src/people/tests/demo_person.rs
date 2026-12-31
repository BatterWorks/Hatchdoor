//! A public demo (ADR-63): an ordinary instance fills a state folder, and a
//! second start over the same folder is the demo a visitor looks around in.

use super::agent_keys::{CONNECT, asked, no, refusal_of, shared_with_homes, to_mcp};
use super::home_folders::with_a_people_folder;
use super::managing::{invite, joined, last_entries, own_id, people, removal};
use super::own_page::{Browser, CHROME, FIREFOX, begun};
use super::own_vaults::{adding, list_revision, vault_uri};
use super::vault_access::{came_to, listing, names, set_up, share, with_vaults};
use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::demo_answers::HIDDEN;
use crate::demo_answers::test_support::{shown, unmarked_in};
use crate::embed::external::fake_server::FakeServer;
use crate::server::StartRefused;

const DEMO: (&str, &str) = ("HATCHDOOR_DEMO_MODE", "true");
const NAMED: &str = crate::people::DEMO_PERSON;
const PICK: &str = "/api/v1/security/demo";

/// The addresses only this server knows. None may reach a visitor.
const GIT_ADDRESS: &str = "https://git.example.invalid/notes.git";
const SERVICE_ADDRESS: &str = "https://login.example.invalid";
const PUBLIC_ADDRESS: &str = "https://notes.example.invalid";
const OTHER_ORIGIN: &str = "https://assistant.example.invalid";

/// Every answer about the instance itself.
const SETTINGS_ANSWERS: [&str; 9] = [
    "/api/v1/session",
    "/api/settings",
    "/api/v1/security",
    "/api/v1/security/news",
    PICK,
    "/api/v1/me",
    "/api/v1/people",
    "/api/v1/vaults",
    "/api/v1/removed-vaults",
];

fn with_an_address_everywhere() -> Vec<(&'static str, &'static str)> {
    vec![
        WITH_A_PROXY,
        ("HATCHDOOR_SIGN_IN_SERVICE_NAME", "Pocket ID"),
        ("HATCHDOOR_SIGN_IN_SERVICE_URL", SERVICE_ADDRESS),
        ("HATCHDOOR_SIGN_IN_SERVICE_CLIENT_ID", "hatchdoor"),
        ("HATCHDOOR_SIGN_IN_SERVICE_CLIENT_SECRET", "a-long-secret"),
        ("HATCHDOOR_PUBLIC_URL", PUBLIC_ADDRESS),
        ("HATCHDOOR_MCP_ALLOWED_ORIGINS", OTHER_ORIGIN),
        (CONNECT, "true"),
    ]
}

/// A start an hour after the one that filled the folder, so that no code is
/// used twice.
async fn start_with(data: &TempDir, settings: &[(&str, &str)]) -> TestInstance {
    let clock = stopped_clock();
    clock.advance(HOUR);
    TestInstance::start_indexed(data.path(), settings, &clock)
        .await
        .expect("start")
}

/// Until every Vault this browser reads can be searched. "Cloned" never is.
async fn are_indexed(browser: &mut Browser) {
    let started = std::time::Instant::now();
    loop {
        let mut waits = false;
        for read in ["tree", "search?q=porridge"] {
            let uri = format!("/api/v1/vaults/all/{read}");
            let answer = body(browser.ask("GET", &uri, None).await).await;
            let vaults = answer["participants"].as_array();
            waits |= vaults.is_none_or(|vaults| {
                let mut vaults = vaults.iter();
                vaults.any(|vault| vault["state"] != "fresh" && vault["vault_name"] != "Cloned")
            });
        }
        if !waits {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "not indexed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A demo over `data`, with these settings besides.
async fn demo(data: &TempDir, settings: &[(&str, &str)]) -> TestInstance {
    let mut settings = settings.to_vec();
    settings.push(DEMO);
    start_with(data, &settings).await
}

async fn no_demo(data: &TempDir, settings: &[(&str, &str)]) -> StartRefused {
    let mut settings = settings.to_vec();
    settings.push(DEMO);
    TestInstance::start(data.path(), &settings, &stopped_clock())
        .await
        .err()
        .expect("a refused start")
}

/// Somebody on the internet who never signed in anywhere.
fn visitor(instance: &TestInstance) -> Browser {
    Browser::at(instance, "203.0.113.9", CHROME)
}

async fn answer_of(browser: &mut Browser, uri: &str) -> Value {
    let answer = browser.ask("GET", uri, None).await;
    assert_eq!(answer.status(), StatusCode::OK, "{uri}");
    body(answer).await
}

async fn pick(admin: &mut Browser, instance: &TestInstance, id: Option<&str>) -> (u16, String) {
    let sent = json!({ "person_id": id, "proof": instance.next_code() });
    came_to(admin, "PUT", PICK, Some(sent)).await
}

/// The files that say who is here and what they did.
fn people_files(data: &TempDir) -> Vec<(String, Option<Vec<u8>>)> {
    [
        "people.json",
        "sign-ins.json",
        "vault-access.json",
        "agent-keys.json",
        "sign-in-service.json",
        "activity.jsonl",
        "setup-link.txt",
        "settings.json",
    ]
    .map(|name| (name.to_string(), std::fs::read(state_file(data, name)).ok()))
    .to_vec()
}

/// An instance with something on every page, left as its admin left it.
struct Filled {
    data: TempDir,
    robin: String,
    ann: String,
    diary: String,
    work: String,
    /// The secret of an agent key of Robin's.
    key: String,
    /// What the signed-in pages answered before the demo: Robin's, then Ann's.
    robins: Vec<(String, Value)>,
    anns: Vec<(String, Value)>,
}

/// What both of them get from every route that reads notes.
fn reads_of(vaults: &[&str]) -> Vec<String> {
    let mut reads: Vec<String> = ["tree", "recent", "stats", "graph", "search?q=porridge"]
        .iter()
        .map(|read| format!("/api/v1/vaults/all/{read}"))
        .collect();
    for vault in vaults {
        for read in [
            "tree",
            "stats/detail",
            "notes/home",
            "notes/home/links",
            "resolve?wikilink=Home",
        ] {
            reads.push(format!("/api/v1/vaults/{vault}/{read}"));
        }
    }
    reads
}

async fn everything_of(browser: &mut Browser, vaults: &[&str]) -> Vec<(String, Value)> {
    let mut all = Vec::new();
    for uri in reads_of(vaults) {
        let answer = browser.ask("GET", &uri, None).await;
        let status = answer.status().as_u16();
        let mut answer = body(answer).await;
        if let Some(answer) = answer.as_object_mut() {
            // It counts what happened to the Vaults since the start.
            answer.remove("collection_revision");
        }
        // Why a Vault sat out can name a folder, which a demo does not say.
        for vault in (answer["participants"].as_array_mut())
            .into_iter()
            .flatten()
        {
            if let Some(error) = vault["error"].as_object_mut() {
                error.remove("message");
            }
        }
        all.push((uri, json!([status, answer])));
    }
    all
}

async fn filled() -> Filled {
    let (data, ids) = with_vaults(&["Family", "Work", "Diary"]);
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    let demoted = data.path().join("vault/work/raw");
    std::fs::create_dir(&demoted).expect("folder");
    std::fs::write(demoted.join(".hatchdoor-layer"), "raw\n").expect("marker");
    std::fs::write(demoted.join("Sources.md"), "# Sources\n\nporridge\n").expect("note");

    let settings = with_an_address_everywhere();
    let instance = TestInstance::start_indexed(data.path(), &settings, &stopped_clock())
        .await
        .expect("start");
    let cookie = instance.set_up(data.path()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("cookie");
    admin.cookies.push((name.to_string(), value.to_string()));
    let (ann, mut anns_phone) = joined(&instance, &mut admin, "Ann").await;
    invite(&mut admin, "Tom").await;
    assert_eq!(
        share(&mut admin, &ids[1], &ann, "read_write").await,
        StatusCode::NO_CONTENT
    );
    let mut key = asked("Laptop", "read");
    key["proof"] = json!(instance.next_code());
    let made = admin.ask("POST", "/api/v1/me/agent-keys", Some(key)).await;
    let key = body(made).await["key"].as_str().expect("key").to_string();
    // One Vault from a Git server, and one that was removed.
    let from_git = json!({
        "type": "managed_git", "repository_url": GIT_ADDRESS, "mode": "pull_only",
    });
    for (name, source) in [
        ("Cloned", from_git),
        ("Gone", json!({ "type": "new_folder" })),
    ] {
        let sent = adding(&data, name, source);
        let added = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
        assert_eq!(added.status(), StatusCode::CREATED, "{name}");
        if name == "Gone" {
            let gone = body(added).await["vault"]["vault_id"].clone();
            let uri = format!(
                "{}?expected_registry_revision={}",
                vault_uri(gone.as_str().expect("id")),
                list_revision(&data)
            );
            let removed = admin.ask("DELETE", &uri, None).await;
            assert!(removed.status().is_success(), "{}", removed.status());
        }
    }
    let robin = own_id(&mut admin).await;
    assert_eq!(pick(&mut admin, &instance, Some(&ann)).await, no(204, ""));
    let vaults: Vec<&str> = ids.iter().map(String::as_str).collect();
    are_indexed(&mut admin).await;
    let robins = everything_of(&mut admin, &vaults).await;
    let anns = everything_of(&mut anns_phone, &vaults).await;
    // Every field there is has its mark, or a visitor would miss it.
    for uri in SETTINGS_ANSWERS {
        let answer = answer_of(&mut admin, uri).await;
        let unmarked = unmarked_in(uri, &answer);
        assert_eq!(unmarked, Vec::<String>::new(), "{uri}");
    }
    instance.stop().await;
    Filled {
        data,
        robin,
        ann,
        work: ids[1].clone(),
        diary: ids[2].clone(),
        key,
        robins,
        anns,
    }
}

/// ADR-63 decision 3, over the folder of an instance that has people.
#[tokio::test]
async fn a_demo_with_nobody_picked_is_the_one_of_2x() {
    let here = filled().await;
    // The same folder with nobody in it, as 2.x left it.
    let people = state_file(&here.data, "people.json");
    let mut on_file: Value =
        serde_json::from_slice(&std::fs::read(&people).expect("file")).expect("json");
    on_file.as_object_mut().expect("file").remove("demo_person");
    std::fs::write(&people, on_file.to_string()).expect("write");
    let before = people_files(&here.data);

    let vaults = [here.work.as_str(), here.diary.as_str()];
    let mut seen = Vec::new();
    for with_people in [true, false] {
        if !with_people {
            for (name, _) in &before {
                let _ = std::fs::remove_file(state_file(&here.data, name));
            }
            // It says that there were people here.
            std::fs::remove_file(state_file(&here.data, "instance.json")).expect("remove");
        }
        let instance = demo(&here.data, &[]).await;
        let mut someone = visitor(&instance);
        are_indexed(&mut someone).await;
        let mut answers = everything_of(&mut someone, &vaults).await;
        answers.push((GUARDED.to_string(), listing(&mut someone).await));
        for uri in SETTINGS_ANSWERS {
            let status = someone.ask("GET", uri, None).await.status();
            answers.push((uri.to_string(), json!(status.as_u16())));
        }
        let agent = to_mcp(&here.key, "tools/list", json!({}));
        let agent = send(&instance.app, agent).await.status();
        answers.push(("/mcp".to_string(), json!(agent.as_u16())));
        instance.stop().await;
        if with_people {
            assert_eq!(people_files(&here.data), before);
        }
        seen.push(answers);
    }
    let without = seen.pop().expect("two demos");
    let with = seen.pop().expect("two demos");
    for (with, without) in with.iter().zip(&without) {
        assert_eq!(with, without);
    }
    let of = |uri: &str| {
        let answer = with.iter().find(|(asked, _)| asked == uri);
        answer.expect("asked").1.clone()
    };
    assert!(
        !of("/api/v1/vaults/all/tree")
            .to_string()
            .contains("Sources")
    );
    assert_eq!(of("/api/settings"), json!(404));
    // Which 2.x answered with a bare 404 (ADR-63 decision 8).
    assert_eq!(of("/mcp"), json!(403));
}

/// The first criterion about the demo person: what they read, and no trace of
/// the rest.
#[tokio::test]
async fn a_visitor_reads_what_the_demo_person_does_and_nothing_of_the_rest() {
    let here = filled().await;
    let before = people_files(&here.data);
    let vaults: Vec<&str> = vec![&here.work, &here.diary];
    let same = |then: &[(String, Value)], now: &[(String, Value)]| {
        for (uri, now) in now {
            let then = then.iter().find(|(asked, _)| asked == uri);
            assert_eq!(&then.expect("asked").1, now, "{uri}");
        }
    };

    let instance = demo(&here.data, &with_an_address_everywhere()).await;
    let mut someone = visitor(&instance);
    are_indexed(&mut someone).await;
    let now = everything_of(&mut someone, &vaults).await;
    same(&here.anns, &now);
    // A demoted note is in the tree, and ordinary search leaves it out.
    let text = |uri: &str| {
        let answer = now.iter().find(|(asked, _)| asked == uri);
        answer.expect("asked").1.to_string()
    };
    assert!(text("/api/v1/vaults/all/tree").contains("Sources"));
    assert!(!text("/api/v1/vaults/all/search?q=porridge").contains("Sources"));
    let listed = listing(&mut someone).await;
    assert_eq!(names(&listed["vaults"]), ["Work"]);
    assert_eq!(listed["demo_mode"], true);
    let mut all = listed.to_string();
    for uri in ["/api/v1/session", "/api/v1/me", "/api/v1/people"] {
        all.push_str(&answer_of(&mut someone, uri).await.to_string());
    }
    for (_, answer) in &now {
        all.push_str(&answer.to_string());
    }
    for unreachable in ["Diary", "Family", "Cloned", "Gone", &here.diary] {
        // The address that was asked for is in the refusal of it.
        let named = all.replace(&format!("\"vault_id\":\"{}\"", here.diary), "");
        assert!(!named.contains(unreachable), "{unreachable}: {named}");
    }
    // Ann is no admin, so visitors have none of these pages either.
    for uri in ["/api/settings", "/api/v1/security", PICK] {
        let refused = came_to(&mut someone, "GET", uri, None).await;
        assert_eq!(refused.0, 403, "{uri}");
    }
    instance.stop().await;
    assert_eq!(people_files(&here.data), before);

    // The name in the environment wins over the pick, in any case.
    let mut settings = with_an_address_everywhere();
    settings.push((NAMED, "robin"));
    let instance = demo(&here.data, &settings).await;
    let mut someone = visitor(&instance);
    are_indexed(&mut someone).await;
    same(&here.robins, &everything_of(&mut someone, &vaults).await);
    assert_eq!(
        answer_of(&mut someone, "/api/v1/session").await["person"],
        json!({ "id": here.robin, "sign_in_name": FIRST_ADMIN, "admin": true })
    );
    instance.stop().await;
    assert_eq!(people_files(&here.data), before);
}

#[tokio::test]
async fn no_answer_carries_a_folder_or_an_address_and_each_says_so() {
    let here = filled().await;
    let mut settings = with_an_address_everywhere();
    settings.push((NAMED, FIRST_ADMIN));
    let instance = demo(&here.data, &settings).await;
    let mut someone = visitor(&instance);
    let mut answers = Vec::new();
    for uri in SETTINGS_ANSWERS {
        answers.push((uri, answer_of(&mut someone, uri).await));
    }
    let vaults = [here.work.as_str(), here.diary.as_str()];
    let mut reads = reads_of(&vaults);
    reads.push("/api/startup-status".to_string());
    for uri in &reads {
        let answer = someone.ask("GET", uri, None).await;
        answers.push((uri.as_str(), body(answer).await));
    }
    let folder = here.data.path().display().to_string();
    let model = "http://127.0.0.1:";
    for (uri, answer) in &answers {
        let answer = answer.to_string();
        for secret in [
            folder.as_str(),
            GIT_ADDRESS,
            SERVICE_ADDRESS,
            PUBLIC_ADDRESS,
            OTHER_ORIGIN,
            PROXY,
            model,
            // The devices of Robin and Ann.
            "192.168.1.",
            "127.0.0.1",
        ] {
            assert!(!answer.contains(secret), "{uri} has {secret}: {answer}");
        }
    }
    let of = |uri: &str| {
        &answers
            .iter()
            .find(|(asked, _)| *asked == uri)
            .expect("it")
            .1
    };
    let hidden = |value: &Value| value[HIDDEN].clone();
    let me = of("/api/v1/me");
    for sign_in in me["sign_ins"].as_array().expect("sign-ins") {
        assert_eq!(hidden(sign_in), json!(["address"]), "{sign_in}");
        assert_eq!(sign_in["this_device"], false);
    }
    assert_eq!(me["proved_until"], Value::Null);
    let vaults = of("/api/v1/vaults")["vaults"].as_array().expect("vaults");
    let source = |name: &str| {
        let vault = vaults.iter().find(|vault| vault["name"] == name);
        vault.expect("a Vault")["source"].clone()
    };
    assert_eq!(hidden(&source("Family")), json!(["path"]));
    let mut of_the_clone: Vec<String> =
        serde_json::from_value(hidden(&source("Cloned"))).expect("names");
    of_the_clone.sort();
    assert!(of_the_clone.contains(&"repository_url".to_string()));
    let gone = &of("/api/v1/removed-vaults")["vaults"][0];
    assert_eq!(
        (gone["name"].as_str(), hidden(gone)),
        (Some("Gone"), json!(["folder"]))
    );
    let security = of("/api/v1/security");
    assert_eq!(hidden(&security["service"]), json!(["address"]));
    assert_eq!(hidden(&security["arrival"]), json!(["proxy"]));
    // Their own address they do read.
    assert_eq!(security["arrival"]["address"], "203.0.113.9");
    let settings = of("/api/settings");
    assert_eq!(
        hidden(&settings["external_search_model"]),
        json!(["address"])
    );
    let proxy = settings["settings"].as_array().expect("settings").iter();
    let proxy = proxy.clone().find(|each| each["key"] == WITH_A_PROXY.0);
    assert_eq!(hidden(proxy.expect("its row")), json!(["value"]));
    // Agent access shows as it is set.
    assert_eq!(me["agents"]["connect"], true);
    assert_eq!(me["agent_keys"][0]["name"], "Laptop");
    instance.stop().await;
}

/// The search model's own failure names its address, on a demo of either kind.
#[tokio::test]
async fn a_failed_search_does_not_say_where_the_search_model_is() {
    let here = filled().await;
    let is_broken = Arc::new(AtomicBool::new(false));
    let breaks = is_broken.clone();
    let model = FakeServer::start(Box::new(move |asked| {
        if breaks.load(Ordering::Relaxed) {
            return (400, "no".to_string());
        }
        let texts = asked["input"].as_array().map_or(0, Vec::len);
        let vector = |index| json!({ "index": index, "embedding": [1.0, 1.0, 1.0] });
        let data: Vec<Value> = (0..texts).map(vector).collect();
        (200, json!({ "data": data }).to_string())
    }));
    let clock = stopped_clock();
    clock.advance(HOUR);
    let settings = [
        DEMO,
        ("HATCHDOOR_SEARCH_MODEL_URL", model.url.as_str()),
        ("HATCHDOOR_SEARCH_MODEL_NAME", "stand-in"),
    ];
    for person in [None, Some((NAMED, FIRST_ADMIN))] {
        let settings: Vec<_> = settings.into_iter().chain(person).collect();
        is_broken.store(false, Ordering::Relaxed);
        let instance = TestInstance::start(here.data.path(), &settings, &clock);
        let instance = instance.await.expect("a demo");
        let mut someone = visitor(&instance);
        are_indexed(&mut someone).await;
        is_broken.store(true, Ordering::Relaxed);
        let uri = "/api/v1/vaults/all/search?q=something+else";
        let answer = someone.ask("GET", uri, None).await;
        assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE);
        let answer = body(answer).await;
        assert_eq!(answer["code"], "search_unavailable");
        assert_eq!(answer["message"], "This can't be read right now.");
        instance.stop().await;
    }
}

/// Behind a proxy nobody named, the address Hatchdoor sees is the proxy's.
#[tokio::test]
async fn a_visitor_is_not_told_the_address_of_a_proxy_nobody_named() {
    let here = filled().await;
    let instance = demo(&here.data, &[(NAMED, FIRST_ADMIN)]).await;
    let security = answer_of(&mut visitor(&instance), "/api/v1/security").await;
    assert_eq!(security["arrival"]["address"], "203.0.113.9");
    assert_eq!(security["arrival"]["at_home"], false);
    assert!(!security.to_string().contains(PROXY), "{security}");
    instance.stop().await;
}

/// ADR-63 decision 7: whatever is added to a Settings answer stays out of a
/// visitor's until somebody marks it.
#[tokio::test]
async fn a_new_field_in_any_settings_answer_is_absent_until_it_is_marked() {
    /// Add a field to every object of an answer.
    fn grown(value: &Value) -> Value {
        match value {
            Value::Object(fields) => {
                let mut fields: serde_json::Map<_, _> = fields
                    .iter()
                    .map(|(name, value)| (name.clone(), grown(value)))
                    .collect();
                fields.insert("added_later".to_string(), json!("/srv/new"));
                Value::Object(fields)
            }
            Value::Array(items) => items.iter().map(grown).collect(),
            other => other.clone(),
        }
    }
    let here = filled().await;
    let settings = with_an_address_everywhere();
    let instance = start_with(&here.data, &settings).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.sign_in(&instance).await;
    for uri in SETTINGS_ANSWERS {
        let answer = answer_of(&mut admin, uri).await;
        let marked = shown(uri, &grown(&answer));
        assert_eq!(marked, shown(uri, &answer), "{uri}");
        assert!(!marked.to_string().contains("added_later"), "{uri}");
    }
    instance.stop().await;
}

/// Every address the router knows, from its own source, so that one added
/// later is asked too.
fn every_route() -> Vec<String> {
    let source = include_str!("../../server.rs");
    let (router, _) = source.split_once("\nmod tests {").expect("the tests");
    let mut routes: Vec<String> = router
        .split('"')
        .filter(|text| text.starts_with("/api/") && !text.contains(char::is_whitespace))
        .map(str::to_string)
        .collect();
    routes.push(crate::handlers::SIGNED_OUT_PATH.to_string());
    routes.sort();
    routes.dedup();
    routes
}

#[tokio::test]
async fn a_demo_refuses_every_change_before_it_asks_for_a_proof() {
    let here = filled().await;
    let before = people_files(&here.data);
    let routes = every_route();
    assert!(routes.len() > 80, "{routes:?}");
    // Robin's own sign-in opens nothing here either.
    let instance = start_with(&here.data, &with_an_address_everywhere()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.sign_in(&instance).await;
    instance.stop().await;
    let after_the_sign_in = people_files(&here.data);
    assert_ne!(after_the_sign_in, before);

    let mut settings = with_an_address_everywhere();
    settings.push((NAMED, FIRST_ADMIN));
    let instance = demo(&here.data, &settings).await;
    admin.moves_to(&instance);
    for route in &routes {
        let uri = route
            .replace("{vault_id}", &here.work)
            .replace("{person_id}", &here.ann)
            .replace("{slug}", "home")
            .replace("{*path}", "resolve-batch")
            .replace(['{', '}'], "");
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            let answer = admin.ask(method, &uri, None).await;
            let status = answer.status().as_u16();
            if route.starts_with("/api/model/") || route == "/api/v1/demo/analytics" {
                assert!([403, 404].contains(&status), "{method} {route}: {status}");
            } else if (method, route.as_str())
                == ("POST", "/api/v1/vaults/{vault_id}/resolve-batch")
            {
                // It reads, and this is no question it can answer.
                assert_ne!(status, 403, "{route}");
            } else {
                let refused = refusal_of(answer).await;
                assert_eq!(refused, no(403, "demo_read_only"), "{method} {route}");
            }
        }
    }
    let told = body(admin.ask("POST", "/api/v1/sign-out", None).await).await;
    assert_eq!(told["message"], crate::people::DEMO_CHANGES_NOTHING);
    // Nor does anything below the door, should a route ever be let through.
    let someone = instance.people().visitor().expect("a demo person");
    let caller = crate::people::Caller::default();
    let picked = instance
        .people()
        .pick_demo_person(&someone, None, None, caller)
        .await;
    assert!(picked.is_err(), "{picked:?}");
    instance.stop().await;
    assert_eq!(people_files(&here.data), after_the_sign_in);
}

#[tokio::test]
async fn an_agent_is_told_why_its_key_does_nothing_here() {
    let here = filled().await;
    let robin = (NAMED, FIRST_ADMIN);
    let nobody = {
        let people = state_file(&here.data, "people.json");
        let on_file = std::fs::read(&people).expect("file");
        let mut on_file: Value = serde_json::from_slice(&on_file).expect("json");
        on_file.as_object_mut().expect("file").remove("demo_person");
        std::fs::write(&people, on_file.to_string()).expect("write");
        vec![(CONNECT, "false")]
    };
    for settings in [
        vec![robin, (CONNECT, "true")],
        vec![robin, (CONNECT, "false")],
        nobody,
    ] {
        let instance = demo(&here.data, &settings).await;
        let answer = send(&instance.app, to_mcp(&here.key, "tools/list", json!({}))).await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        let told = body(answer).await["error"]["message"].to_string();
        assert!(told.contains("public demo"), "{told}");
        instance.stop().await;
    }
}

#[tokio::test]
async fn a_demo_that_would_be_unsafe_does_not_start_and_the_page_says_it_before() {
    let mut here = shared_with_homes().await;
    let page = answer_of(&mut here.admin, PICK).await;
    assert_eq!(page["demo"], false);
    assert_eq!(page["person_id"], Value::Null);
    assert_eq!(page["agents_can_connect"], true);
    assert_eq!(page["two_way_vaults"], json!([]));
    let from_git = json!({
        "type": "managed_git", "repository_url": GIT_ADDRESS, "mode": "two_way",
    });
    let sent = adding(&here.data, "Cloned", from_git);
    let added = here.admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let cloned = body(added).await["vault"]["vault_id"].clone();
    let page = answer_of(&mut here.admin, PICK).await;
    let blocks = json!([{ "vault_id": cloned, "name": "Cloned" }]);
    assert_eq!(page["two_way_vaults"], blocks);
    let vaults = page["vaults"].as_array().expect("vaults");
    let family = vaults.iter().find(|vault| vault["name"] == "Family");
    assert_eq!(family.expect("Family")["notes"], 1);
    here.instance.stop().await;

    let agents = (CONNECT, "true");
    let why = no_demo(&here.data, &[agents]).await.reason;
    assert!(why.contains(CONNECT) && why.contains(NAMED), "{why}");
    let ann = (NAMED, "Ann");
    let why = no_demo(&here.data, &[agents, ann]).await.reason;
    assert!(why.contains("two-way Git"), "{why}");
    let why = no_demo(&here.data, &[(NAMED, "Nobody")]).await.reason;
    assert!(why.contains("Nobody") && why.contains(NAMED), "{why}");
    std::fs::write(state_file(&here.data, "people.json"), "{").expect("damage");
    let why = no_demo(&here.data, &[(CONNECT, "false")]).await.reason;
    assert!(why.contains("damaged"), "{why}");
    std::fs::remove_file(state_file(&here.data, "people.json")).expect("remove");
    let why = no_demo(&here.data, &[(CONNECT, "false")]).await.reason;
    assert!(why.contains("missing"), "{why}");
}

/// With the switch off, a name nobody has stops nothing. The page says it.
#[tokio::test]
async fn a_name_on_the_server_that_nobody_has_is_told_and_cannot_be_changed_here() {
    let data = with_a_people_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    instance.stop().await;
    let clock = stopped_clock();
    let instance = TestInstance::start(data.path(), &[(NAMED, "Nobody")], &clock)
        .await
        .expect("start");
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.sign_in(&instance).await;
    let page = answer_of(&mut admin, PICK).await;
    assert_eq!(page["nobody_has_that_name"], true);
    assert_eq!(page["named_on_server"], "Nobody");
    let refused = pick(&mut admin, &instance, None).await;
    assert_eq!(refused, no(409, "demo_person_set_on_server"));
    instance.stop().await;

    let instance = start_with(&data, &[(NAMED, FIRST_ADMIN)]).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.sign_in(&instance).await;
    let listed = people(&mut admin).await;
    assert_eq!(listed[0]["demo_person"], "on_server");
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_picks_with_a_proof_and_a_removal_leaves_nobody() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut admin) = set_up(&data).await;
    let (ann, mut anns_phone) = joined(&instance, &mut admin, "Ann").await;
    let asked = json!({ "person_id": ann });
    let without = came_to(&mut admin, "PUT", PICK, Some(asked.clone())).await;
    assert_eq!(without, no(403, "proof_needed"));
    assert_eq!(
        came_to(&mut anns_phone, "PUT", PICK, Some(asked)).await.0,
        403
    );
    assert_eq!(came_to(&mut anns_phone, "GET", PICK, None).await.0, 403);
    assert_eq!(pick(&mut admin, &instance, Some("gone")).await.0, 404);

    assert_eq!(pick(&mut admin, &instance, Some(&ann)).await, no(204, ""));
    let entry = last_entries(&data, 1).remove(0);
    assert_eq!(entry["action"], "demo_person_picked");
    assert_eq!(entry["person"], "Ann");
    assert_eq!(entry["actor"], FIRST_ADMIN);
    // The same again changes nothing.
    assert_eq!(pick(&mut admin, &instance, Some(&ann)).await, no(204, ""));
    assert_eq!(activity(&data).len(), 4);
    let listed = people(&mut admin).await;
    let marks: Vec<&Value> = listed.iter().map(|each| &each["demo_person"]).collect();
    assert_eq!(marks, [&Value::Null, &json!("here")]);
    // Ann is no admin, so she is not told.
    let listed = json!(people(&mut anns_phone).await);
    assert!(!listed.to_string().contains("demo_person"), "{listed}");

    let removed = came_to(&mut admin, "POST", &removal(&ann), Some(json!({}))).await;
    assert_eq!(removed, no(204, ""));
    let entries = last_entries(&data, 2);
    assert_eq!(entries[0]["action"], "person_removed");
    assert_eq!(entries[1]["action"], "demo_person_unpicked");
    assert_eq!(answer_of(&mut admin, PICK).await["person_id"], Value::Null);
    instance.stop().await;
    // It reads the notes of every Vault, and no Settings.
    let instance = demo(&data, &[]).await;
    let mut someone = visitor(&instance);
    assert_eq!(names(&listing(&mut someone).await["vaults"]), ["Family"]);
    let settings = someone.ask("GET", "/api/settings", None).await;
    assert_eq!(settings.status(), StatusCode::NOT_FOUND);
    instance.stop().await;
}

/// An agent key at admin removes people, and not this one: a demo would then
/// show the notes of every Vault.
#[tokio::test]
async fn no_agent_key_removes_the_demo_person() {
    let mut here = shared_with_homes().await;
    let mut wanted = asked("Keeper", "admin");
    wanted["ends_at"] = json!("2027-02-01T00:00:00Z");
    let (_, keeper) = super::agent_keys::make_at(
        &mut here.admin,
        &here.instance,
        FIRST_KEY,
        super::agent_keys::KEYS,
        wanted,
    )
    .await;
    let ann = here.ann_id.clone();
    assert_eq!(
        pick(&mut here.admin, &here.instance, Some(&ann)).await,
        no(204, "")
    );
    let asked = json!({ "person_id": ann });
    let refused = here.call(&keeper, "remove_person", asked.clone()).await;
    assert_eq!(super::agent_keys::came(&refused), "not_for_an_agent_key");
    // Nor while the environment names another, which can end any day.
    here.instance.stop().await;
    here.instance = start_with(&here.data, &[(NAMED, FIRST_ADMIN)]).await;
    let refused = here.call(&keeper, "remove_person", asked.clone()).await;
    assert_eq!(super::agent_keys::came(&refused), "not_for_an_agent_key");
    here.instance.stop().await;
    here.instance = start_with(&here.data, &[]).await;
    here.admin.moves_to(&here.instance);
    assert_eq!(
        pick(&mut here.admin, &here.instance, None).await,
        no(204, "")
    );
    let removed = here.call(&keeper, "remove_person", asked).await;
    assert_eq!(super::agent_keys::came(&removed), "ok", "{removed:#}");
    here.instance.stop().await;
}

/// ADR-63 decision 9.
#[tokio::test]
async fn a_visitor_over_plain_http_is_let_in_until_https_only_is_on() {
    let here = filled().await;
    for (https_only, expected) in [("false", 200), ("true", 403)] {
        let settings = [
            (NAMED, FIRST_ADMIN),
            (crate::arrival::HTTPS_ONLY, https_only),
        ];
        let instance = demo(&here.data, &settings).await;
        let outside = instance.app_from("203.0.113.9:50001".parse().expect("address"));
        let answer = status(&outside, "/api/v1/people", None).await;
        assert_eq!(answer.as_u16(), expected, "{https_only}");
        instance.stop().await;
    }
}

/// Someone changed Ann's Vault access and an admin made her a key, which she
/// hears of when she is back. Visitors look around as her and do not.
#[tokio::test]
async fn a_visitor_gets_no_news_of_the_demo_person() {
    let mut here = shared_with_homes().await;
    let ann = here.ann_id.clone();
    let uri = super::agent_keys::keys_of(&ann);
    let mut key = asked("Helper", "read");
    key["proof"] = json!(here.instance.next_code());
    let made = here.admin.ask("POST", &uri, Some(key)).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    assert_ne!(here.ann.page().await["notices"], json!([]));
    here.instance.stop().await;
    let instance = demo(&here.data, &[(NAMED, "ann")]).await;
    let page = answer_of(&mut visitor(&instance), "/api/v1/me").await;
    assert_eq!(page["sign_in_name"], "Ann");
    assert_eq!(page["notices"], json!([]));
    instance.stop().await;
}

/// ADR-63 decision 10: an address previews what its visitor opens.
#[tokio::test]
async fn a_link_preview_shows_what_a_visitor_can_open() {
    let here = filled().await;
    let page = "<html><head><title>Hatchdoor</title></head><body></body></html>";
    crate::handlers::serve_test_index(page);
    let instance = demo(&here.data, &[(NAMED, "Ann")]).await;
    let mut someone = visitor(&instance);
    are_indexed(&mut someone).await;
    for (vault, slug, title) in [
        (&here.work, "home", "Home"),
        // On a demoted layer, which Ann opens too.
        (&here.work, "sources", "Sources"),
        // Robin's.
        (&here.diary, "home", "Hatchdoor"),
    ] {
        let uri = format!("/v/{vault}/n/{slug}");
        let answer = someone.ask("GET", &uri, None).await;
        let sent = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
        let sent = String::from_utf8(sent.expect("page").to_vec()).expect("text");
        let tag = format!("<meta property=\"og:title\" content=\"{title}\" />");
        assert!(sent.contains(&tag), "{uri}: {sent}");
    }
    instance.stop().await;
}
