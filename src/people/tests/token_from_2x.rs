//! The MCP token of 2.x as a key that works for 30 days (ADR-59 decision 11),
//! over the records the released 2.x programs left, through the assembled
//! router.

use super::agent_keys::{
    CHANGE_NOTES, CONNECT, DAY, DONE, KEYS, MINUTE, asked, asset, attachments, came, flip, found,
    key_at, link, modern, no, only, received, refusal_of, to_mcp, upload,
};
use super::managing::{joined, role};
use super::own_page::Browser;
use super::own_vaults::{adding, from_git};
use super::update_from_2x::{
    OLD_MCP_TOKEN, RECORDS, Record, WITH_THE_TOKEN, browser_with, copies, latest, left_by,
    put_back, read_json, revision,
};
use super::vault_access::came_to;
use super::*;
use crate::server::test_instance::mcp_tool_call;

const NAME: &str = "Shared token from 2.x";
/// 30 days after the clock of the tests.
const LAST_MOMENT: &str = "2027-02-14T08:00:00Z";

/// Start over `data` with a search model, without which no tool works.
async fn start_with(data: &TempDir, settings: &[(&str, &str)], clock: &Clock) -> TestInstance {
    let started = TestInstance::start_indexed(data.path(), settings, clock).await;
    started.expect("start")
}

/// Settings saved on 2.x, by name and value.
type Lines = &'static [(&'static str, &'static str)];

/// What an install of 2.x can have had for its two switches, and the level the
/// token gets.
const SWITCHES: [(Lines, Option<&str>); 4] = [
    // As the records are: nobody ever saved the second one, which was off.
    (&[], Some("read")),
    (&[(CHANGE_NOTES, "true")], Some("manage")),
    (&[(CHANGE_NOTES, "false")], Some("read")),
    (&[(CONNECT, "false"), (CHANGE_NOTES, "true")], None),
];

/// The data folder of `record`, with these settings saved on 2.x too.
fn left_with(record: &Record, saved: &[(&str, &str)]) -> TempDir {
    let data = left_by(record);
    let file = data.path().join("cache/settings.json");
    let mut settings: Value =
        serde_json::from_slice(&std::fs::read(&file).expect("settings")).expect("json");
    for (key, value) in saved {
        settings["values"][*key] = json!(value);
    }
    std::fs::write(file, settings.to_string()).expect("settings");
    data
}

/// The ID of the Vault with this name on the list.
fn vault(data: &TempDir, name: &str) -> String {
    let list = read_json(state_file(data, "vaults.json"));
    let vaults = list["vaults"].as_object().expect("Vaults").clone();
    let found = (vaults.into_iter()).find(|(_, vault)| {
        vault["name"]
            .as_str()
            .is_some_and(|it| it.eq_ignore_ascii_case(name))
    });
    found.expect("the Vault").0
}

/// What reading a note, writing one and managing the Vault come to.
async fn does(app: &Router, data: &TempDir, note: &str) -> [String; 3] {
    let family = vault(data, "Family");
    let revision = revision(data);
    let mut came_to = Vec::new();
    for (tool, arguments) in [
        ("get_note", json!({ "vault_id": family, "slug": "welcome" })),
        (
            "create_note",
            json!({ "vault_id": family, "relative_path": note, "content": "Hello." }),
        ),
        (
            "enable_vault",
            json!({ "vault_id": family, "expected_registry_revision": revision }),
        ),
    ] {
        let answer = mcp_tool_call(app, OLD_MCP_TOKEN, tool, arguments).await;
        // While "Let assistants change notes" is off no key does more than read.
        let is_off = answer["error"]["message"]
            .as_str()
            .is_some_and(|said| said.contains(CHANGE_NOTES));
        came_to.push(if is_off {
            "switched off".to_string()
        } else {
            came(&answer)
        });
    }
    came_to.try_into().expect("three")
}

#[tokio::test]
async fn the_mcp_token_of_2x_goes_on_working_before_and_after_the_setup() {
    for record in &RECORDS {
        for (saved, level) in SWITCHES {
            let what = format!("{} with {saved:?}", record.version);
            let data = left_with(record, saved);
            let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
            let app = &instance.app;
            if level.is_none() {
                let keys = std::fs::read_to_string(state_file(&data, "agent-keys.json"));
                assert!(!keys.expect("keys").contains("2.x"), "{what}");
                instance.stop().await;
                continue;
            }
            let expected = match level {
                Some("manage") => ["ok", "ok", "ok"],
                _ => ["ok", "switched off", "switched off"],
            };
            assert_eq!(does(app, &data, "Before.md").await, expected, "{what}");
            let cookie = instance.set_up(data.path()).await;
            assert_eq!(does(app, &data, "After.md").await, expected, "{what}");
            instance.advance(DAY);
            assert_eq!(does(app, &data, "Later.md").await, expected, "{what}");
            if level == Some("read") {
                // The switch raises no key: this one keeps the level it got.
                let mut admin = browser_with(&instance, &cookie);
                flip(&mut admin, &instance, CHANGE_NOTES, "true").await;
                let low = "vault_access_too_low";
                assert_eq!(does(app, &data, "On.md").await, ["ok", low, low], "{what}");
            }
            instance.stop().await;
        }
    }
}

/// An instance that ran 2.x with "Let assistants change notes" on, started and
/// set up, with the browser of its first admin.
async fn updated(clock: &Clock) -> (TempDir, TestInstance, Browser) {
    let data = left_with(latest(), &[(CHANGE_NOTES, "true")]);
    let instance = start_with(&data, WITH_THE_TOKEN, clock).await;
    let cookie = instance.set_up(data.path()).await;
    let admin = browser_with(&instance, &cookie);
    (data, instance, admin)
}

async fn call(app: &Router, tool: &str, arguments: Value) -> Value {
    mcp_tool_call(app, OLD_MCP_TOKEN, tool, arguments).await
}

/// The key as the admin's page lists it.
async fn listed_key(admin: &mut Browser) -> Value {
    let page = admin.page().await;
    let keys = page["agent_keys"].as_array().expect("keys");
    let mut found = keys.iter().filter(|key| key["name"] == NAME);
    let key = found.next().expect("the key").clone();
    assert!(found.next().is_none());
    key
}

fn keys_on_file(data: &TempDir) -> Value {
    read_json(state_file(data, "agent-keys.json"))["keys"].clone()
}

/// What `/mcp` says to an agent it refuses.
async fn refused_words(app: &Router) -> (u16, String) {
    let opening = json!({
        "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": { "_meta": modern() },
    });
    let answer = send(app, to_mcp(OLD_MCP_TOKEN, "server/discover", opening)).await;
    let status = answer.status().as_u16();
    (status, body(answer).await["error"].to_string())
}

#[tokio::test]
async fn it_works_on_day_30_and_a_later_refusal_says_what_happened() {
    let clock = stopped_clock();
    let (data, instance, mut admin) = updated(&clock).await;
    let app = instance.app.clone();
    let family = vault(&data, "Family");
    assert_eq!(listed_key(&mut admin).await["ends_at"], LAST_MOMENT);
    let scan = json!({ "vault_id": family, "relative_path": "scan.png" });
    let sent = upload(&app, Some(OLD_MCP_TOKEN), &attachments(&family), "scan.png").await;
    assert_eq!(sent.0, 200, "{sent:?}");

    clock.advance(DAY * 30 - MINUTE);
    assert_eq!(received(&app, OLD_MCP_TOKEN).await, StatusCode::OK);
    let made = call(&app, "get_attachment", scan).await;
    let download = link(&made, "download_url");
    let fetch = async |uri: &str, secret: Option<&str>| {
        let mut request = Request::builder().uri(uri).header("host", "localhost");
        if let Some(secret) = secret {
            request = request.header("authorization", format!("Bearer {secret}"));
        }
        let request = request.body(Body::empty()).expect("request");
        refusal_of(send(&app, request).await).await
    };
    assert_eq!(fetch(&download, None).await.0, 200);
    let direct = asset(&family, "scan.png");
    assert_eq!(fetch(&direct, Some(OLD_MCP_TOKEN)).await.0, 200);

    clock.advance(MINUTE);
    // Far more often than a wrong guess may be made.
    for _ in 0..20 {
        let (status, said) = refused_words(&app).await;
        assert_eq!(status, 401);
        for words in [
            "The shared token from Hatchdoor 2.x stopped working on 14 February 2027 (08:00 UTC).",
            "Ask the person you work for to make one for you, on their own page",
        ] {
            assert!(said.contains(words), "{said}");
        }
    }
    let ended = no(401, "agent_key_ended");
    assert_eq!(fetch(&direct, Some(OLD_MCP_TOKEN)).await, ended);
    let sent = upload(&app, Some(OLD_MCP_TOKEN), &attachments(&family), "two.png").await;
    assert_eq!(sent, ended);
    assert_eq!(
        fetch(&download, None).await,
        no(403, "transfer_link_invalid")
    );
    // Their own sign-in lasted as long.
    admin.sign_in(&instance).await;
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["wrong_tries"]["agent_keys"], 0);
    assert_eq!(report["token_from_2x"], Value::Null);
    assert_eq!(admin.page().await["notices"], json!([]));
    instance.stop().await;
}

/// The 30 days count from the first start of 3.0, and nothing makes the key a
/// second time.
#[tokio::test]
async fn a_trip_back_to_2x_moves_no_date_and_makes_no_second_key() {
    for before_the_setup in [true, false] {
        let clock = stopped_clock();
        let data = left_with(latest(), &[(CHANGE_NOTES, "true")]);
        let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
        if !before_the_setup {
            instance.set_up(data.path()).await;
        }
        instance.stop().await;
        let mut before = keys_on_file(&data);
        before[0]["last_used_at"] = Value::Null;
        assert_eq!(before.as_array().expect("keys").len(), 1);

        put_back(&data, &copies(&data)[0]);
        clock.advance(DAY * 10);
        // 2.x can have run with another token meanwhile.
        let other = [WITH_THE_TOKEN, &[("HATCHDOOR_MCP_BEARER_TOKEN", "another")]].concat();
        for settings in [WITH_THE_TOKEN, &other] {
            let instance = start_with(&data, settings, &clock).await;
            assert_eq!(received(&instance.app, OLD_MCP_TOKEN).await, StatusCode::OK);
            let another = received(&instance.app, "another").await;
            assert_eq!(another, StatusCode::UNAUTHORIZED);
            instance.stop().await;
            let mut after = keys_on_file(&data);
            after[0]["last_used_at"] = Value::Null;
            if before_the_setup {
                assert_eq!(after, before);
            } else {
                assert_eq!(after[0]["ends_at"], LAST_MOMENT);
                assert_eq!(after.as_array().expect("keys").len(), 1);
            }
        }
        clock.advance(DAY * 20);
        let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
        assert_eq!(refused_words(&instance.app).await.0, 401);
        assert_eq!(keys_on_file(&data)[0]["ends_at"], LAST_MOMENT);
        instance.stop().await;
    }

    // Agents were off at the first start, and on when 2.x ran again.
    let clock = stopped_clock();
    let data = left_with(latest(), &[(CONNECT, "false")]);
    start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
    put_back(&data, &copies(&data)[0]);
    let agents_on = [WITH_THE_TOKEN, &[(CONNECT, "true")]].concat();
    let instance = start_with(&data, &agents_on, &clock).await;
    let refused = received(&instance.app, OLD_MCP_TOKEN).await;
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    assert_eq!(keys_on_file(&data), json!([]));
    instance.stop().await;
}

#[tokio::test]
async fn the_key_only_ever_gets_less() {
    let clock = stopped_clock();
    let (data, instance, mut admin) = updated(&clock).await;
    admin.prove(&instance).await;
    let family = vault(&data, "Family");
    let recipes = vault(&data, "Recipes");
    let id = found(&listed_key(&mut admin).await, "id")
        .expect("ID")
        .to_string();
    let uri = key_at(&id);
    let before = keys_on_file(&data);
    let mut change = async |sent: Value| came_to(&mut admin, "PATCH", &uri, Some(sent)).await;
    let cannot = no(422, "unusable");
    for more in [
        json!({ "ends_at": "2027-02-14T08:00:01Z" }),
        json!({ "ends_at": null }),
        json!({ "level": "admin" }),
        json!({ "name": "Laptop" }),
        json!({ "level": "read", "ends_at": "2028-01-01T00:00:00Z" }),
    ] {
        assert_eq!(change(more.clone()).await, cannot, "{more}");
    }
    assert_eq!(keys_on_file(&data)[0]["ends_at"], before[0]["ends_at"]);
    assert_eq!(keys_on_file(&data)[0]["level"], "manage");

    // What it has now is no change, and each step down is one way.
    let as_it_is = json!({
        "name": NAME, "level": "manage", "vaults": "every", "ends_at": LAST_MOMENT,
    });
    assert_eq!(change(as_it_is).await, DONE);
    for (less, more) in [
        (
            json!({ "level": "read_write" }),
            json!({ "level": "manage" }),
        ),
        (json!({ "level": "read" }), json!({ "level": "read_write" })),
        (
            json!({ "vaults": only(&[&family]) }),
            json!({ "vaults": "every" }),
        ),
        (
            json!({ "vaults": only(&[&family]) }),
            json!({ "vaults": only(&[&family, &recipes]) }),
        ),
        (
            json!({ "ends_at": "2027-01-20T08:00:00Z" }),
            json!({ "ends_at": LAST_MOMENT }),
        ),
    ] {
        assert_eq!(change(less.clone()).await, DONE, "{less}");
        assert_eq!(change(more.clone()).await, cannot, "{more}");
    }
    let now = listed_key(&mut admin).await;
    assert_eq!(now["level"], "read");
    assert_eq!(now["vaults"], only(&[&family]));
    assert_eq!(now["ends_at"], "2027-01-20T08:00:00Z");
    assert_eq!(now["from_2x"], true);

    // Cancelled, it is a secret like any other that opens nothing, also after
    // a start with the old settings still there.
    assert_eq!(came_to(&mut admin, "DELETE", &uri, None).await, DONE);
    let (status, said) = refused_words(&instance.app).await;
    assert_eq!(status, 401);
    assert!(said.contains("Missing or unknown agent key"), "{said}");
    instance.stop().await;
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    assert_eq!(refused_words(&instance.app).await.0, 401);
    assert!(!keys_on_file(&data).to_string().contains(NAME));
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_key_of_its_person_only_ever_takes_away_from_it_too() {
    let (data, instance, mut admin) = updated(&stopped_clock()).await;
    let family = vault(&data, "Family");
    let recipes = vault(&data, "Recipes");
    let id = listed_key(&mut admin).await["id"].clone();
    let mut asking = asked("House keeper", "admin");
    asking["ends_at"] = json!("2027-03-20T08:00:00Z");
    let made = super::agent_keys::make_at(&mut admin, &instance, FIRST_KEY, KEYS, asking);
    let (_, secret) = made.await;
    let me = super::managing::own_id(&mut admin).await;
    let asks = async |tool: &str, more: Value| {
        let mut arguments = json!({ "person_id": me, "key_id": id });
        for (name, value) in more.as_object().expect("an object") {
            arguments[name] = value.clone();
        }
        came(&mcp_tool_call(&instance.app, &secret, tool, arguments).await)
    };
    for (less, more) in [
        (
            json!({ "level": "read_write" }),
            json!({ "level": "manage" }),
        ),
        (
            json!({ "vaults": only(&[&family]) }),
            json!({ "vaults": only(&[&family, &recipes]) }),
        ),
        (
            json!({ "ends_at": "2027-01-20T08:00:00Z" }),
            json!({ "ends_at": LAST_MOMENT }),
        ),
        (json!({ "level": "read" }), json!({ "ends_at": null })),
    ] {
        assert_eq!(asks("change_agent_key", less.clone()).await, "ok", "{less}");
        let came = asks("change_agent_key", more.clone()).await;
        assert_eq!(came, "unusable", "{more}");
    }
    // No agent makes an admin key, and nobody one of this.
    let raised = asks("change_agent_key", json!({ "level": "admin" })).await;
    assert_eq!(raised, "not_for_an_agent_key");
    let now = listed_key(&mut admin).await;
    assert_eq!(now["level"], "read");
    assert_eq!(now["vaults"], only(&[&family]));
    assert_eq!(now["ends_at"], "2027-01-20T08:00:00Z");

    assert_eq!(asks("cancel_agent_key", json!({})).await, "ok");
    assert_eq!(refused_words(&instance.app).await.0, 401);
    assert!(!keys_on_file(&data).to_string().contains(NAME));
    instance.stop().await;
}

#[tokio::test]
async fn an_agent_hears_when_the_token_stops_as_it_connects() {
    let clock = stopped_clock();
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    let app = instance.app.clone();
    let opening = async |secret: &str, method: &str, params: Value| {
        let sent = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut request = to_mcp(secret, method, sent);
        if method == "initialize" {
            let headers = request.headers_mut();
            for name in ["mcp-protocol-version", "mcp-method", "mcp-name"] {
                headers.remove(name);
            }
        }
        let answer = send(&app, request).await;
        let bytes = to_bytes(answer.into_body(), usize::MAX).await;
        let text = String::from_utf8(bytes.expect("body").to_vec()).expect("text");
        let json = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .find(|data| !data.trim().is_empty());
        let answer: Value = serde_json::from_str(json.unwrap_or(&text)).expect("json");
        found(&answer, "instructions").expect("words").to_string()
    };
    let handshake = json!({
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": "an-agent", "version": "1" },
    });
    let note = "This Hatchdoor now uses agent keys, one for each agent. The shared token you \
        connected with stops working on 14 February 2027 (08:00 UTC). Ask the person you work \
        for to make a key of your own for you";
    for (method, params) in [
        ("server/discover", json!({ "_meta": modern() })),
        ("initialize", handshake.clone()),
    ] {
        let said = opening(OLD_MCP_TOKEN, method, params).await;
        assert!(said.starts_with(note), "{method}: {said}");
        assert!(said.contains("Start with list_vaults"), "{method}: {said}");
    }

    // An agent with a key of its own has nothing to hear.
    let cookie = instance.set_up(data.path()).await;
    let mut admin = browser_with(&instance, &cookie);
    let own = asked("Laptop", "read");
    let (_, secret) = super::agent_keys::make_at(&mut admin, &instance, FIRST_KEY, KEYS, own).await;
    let said = opening(&secret, "initialize", handshake).await;
    assert!(!said.contains("shared token"), "{said}");
    instance.stop().await;
}

/// Connecting a folder that is on the server takes an admin key otherwise.
#[tokio::test]
async fn at_manage_it_connects_folders_inside_the_mount_and_takes_attachments() {
    for set_up in [false, true] {
        for (switch, manages) in [("true", true), ("false", false)] {
            let what = format!("set up: {set_up}, may change notes: {switch}");
            let data = left_with(latest(), &[(CHANGE_NOTES, switch)]);
            std::fs::create_dir(data.path().join("elsewhere")).expect("folder");
            for name in ["garden", "shed"] {
                std::fs::create_dir(data.path().join("vault").join(name)).expect("folder");
            }
            let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
            let app = &instance.app;
            if set_up {
                let cookie = instance.set_up(data.path()).await;
                // On, so that the level of the key is all that is in the way.
                let mut admin = browser_with(&instance, &cookie);
                flip(&mut admin, &instance, CHANGE_NOTES, "true").await;
            }
            let family = vault(&data, "Family");
            let sent = upload(app, Some(OLD_MCP_TOKEN), &attachments(&family), "a.png").await;
            let folder = |name: &str| json!({ "type": "local", "path": data.path().join(name) });
            if !manages {
                assert_eq!(sent.0, 403, "{what}: {sent:?}");
                let garden = adding(&data, "Garden", folder("vault/garden"));
                let refused = call(app, "create_vault", garden).await;
                if set_up {
                    assert_eq!(came(&refused), "vault_access_too_low", "{what}");
                } else {
                    let said = refused["error"]["message"].as_str().expect("words");
                    assert!(said.contains(CHANGE_NOTES), "{what}: {said}");
                }
                instance.stop().await;
                continue;
            }
            assert_eq!(sent.0, 200, "{what}: {sent:?}");
            let outside = adding(&data, "Elsewhere", folder("elsewhere"));
            let refused = call(app, "create_vault", outside).await;
            assert_ne!(came(&refused), "ok", "{what}");
            let mut garden = adding(&data, "Garden", folder("vault/garden"));
            garden["enabled"] = json!(false);
            let made = call(app, "create_vault", garden).await;
            assert_eq!(came(&made), "ok", "{what}: {made:#}");
            let id = vault(&data, "Garden");
            // And points it at another one.
            let mut moved = adding(&data, "Garden", folder("vault/shed"));
            moved["vault_id"] = json!(id);
            moved["confirm_identity_change"] = json!(true);
            let edited = call(app, "edit_vault", moved).await;
            assert_eq!(came(&edited), "ok", "{what}: {edited:#}");
            let on_list = &read_json(state_file(&data, "vaults.json"))["vaults"][&id];
            assert!(on_list["source"].to_string().contains("shed"), "{what}");

            // Whoever sets the instance up owns it with the others.
            if !set_up {
                instance.set_up(data.path()).await;
            }
            let access = read_json(state_file(&data, "vault-access.json"));
            let vaults = access["vaults"].as_array().expect("vaults");
            let garden = vaults.iter().find(|vault| vault["vault_id"] == id);
            let people = read_json(state_file(&data, "people.json"));
            let owner = &garden.expect("on file")["owner"];
            assert_eq!(*owner, people["people"][0]["id"], "{what}");
            instance.stop().await;
        }
    }
}

/// Before the setup there is no home folder for what comes from Git, so it goes
/// where 2.x put it.
#[tokio::test]
async fn before_the_setup_a_git_vault_goes_to_the_state_folder_and_none_starts_empty() {
    let data = left_with(latest(), &[(CHANGE_NOTES, "true")]);
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let app = &instance.app;
    let mut from_git = adding(
        &data,
        "Notes",
        from_git("https://example.invalid/notes.git"),
    );
    from_git["enabled"] = json!(false);
    let made = call(app, "create_vault", from_git).await;
    assert_eq!(came(&made), "ok", "{made:#}");
    let on_list = &read_json(state_file(&data, "vaults.json"))["vaults"][vault(&data, "Notes")];
    assert_eq!(on_list["source"]["type"], "managed_git");
    let people = std::fs::read_dir(data.path().join("people")).expect("folder");
    assert_eq!(people.count(), 0);

    let by_name = adding(&data, "Diary", json!({ "type": "new_folder" }));
    let refused = call(app, "create_vault", by_name).await;
    assert_eq!(refused["result"]["isError"], true, "{refused:#}");
    instance.stop().await;
}

/// Limited to some Vaults, it gets no other one by adding it or by pointing one
/// it has at another folder. An admin who is one no longer lends it nothing.
#[tokio::test]
async fn limited_or_of_somebody_who_is_no_admin_it_connects_no_folder() {
    let clock = stopped_clock();
    let (data, instance, mut admin) = updated(&clock).await;
    let app = instance.app.clone();
    std::fs::create_dir(data.path().join("vault/garden")).expect("folder");
    let folder = json!({ "type": "local", "path": data.path().join("vault/garden") });
    let (family, id) = (
        vault(&data, "Family"),
        listed_key(&mut admin).await["id"].clone(),
    );
    // A Vault that is on stays where it is, whoever asks.
    let off = json!({ "vault_id": family, "expected_registry_revision": revision(&data) });
    assert_eq!(came(&call(&app, "disable_vault", off).await), "ok");
    let tries = async |data: &TempDir| {
        let garden = adding(data, "Garden", folder.clone());
        let mut moved = adding(data, "Family", folder.clone());
        moved["vault_id"] = json!(family);
        moved["confirm_identity_change"] = json!(true);
        let mut came_out = Vec::new();
        for (tool, sent) in [("create_vault", garden), ("edit_vault", moved)] {
            came_out.push(came(&call(&app, tool, sent).await));
        }
        came_out
    };
    let list = read_json(state_file(&data, "vaults.json"));

    let (bob, mut other) = joined(&instance, &mut admin, "Bob").await;
    let raised = json!({ "admin": true, "proof": instance.next_code() });
    let raised = came_to(&mut admin, "PUT", &role(&bob), Some(raised)).await;
    assert_eq!(raised.0, 204, "{raised:?}");
    let people = body(other.ask("GET", "/api/v1/people", None).await).await;
    let first = people["people"].as_array().expect("people").iter();
    let first = first
        .clone()
        .find(|person| person["sign_in_name"] == FIRST_ADMIN);
    let first = first.expect("the first admin")["id"].as_str().expect("ID");
    let proof = crate::people::code_shown(super::own_page::SECOND_KEY, instance.now());
    let lowered = json!({ "admin": false, "proof": proof });
    let lowered = came_to(&mut other, "PUT", &role(first), Some(lowered)).await;
    assert_eq!(lowered.0, 204, "{lowered:?}");
    assert_eq!(tries(&data).await, ["vault_folder_needs_admin"; 2]);
    let proof = crate::people::code_shown(super::own_page::SECOND_KEY, {
        clock.advance(MINUTE);
        instance.now()
    });
    let back = json!({ "admin": true, "proof": proof });
    let back = came_to(&mut other, "PUT", &role(first), Some(back)).await;
    assert_eq!(back.0, 204, "{back:?}");

    let uri = key_at(id.as_str().expect("ID"));
    let narrowed = json!({ "vaults": only(&[&family]) });
    assert_eq!(
        came_to(&mut admin, "PATCH", &uri, Some(narrowed)).await,
        DONE
    );
    assert_eq!(tries(&data).await, ["vault_access_too_low"; 2]);

    // Nor another Vault in place of the one it has.
    let recipes = vault(&data, "Recipes");
    let narrowed = json!({ "vaults": only(&[&recipes]) });
    let widened = came_to(&mut admin, "PATCH", &uri, Some(narrowed)).await;
    assert_eq!(widened.0, 422, "{widened:?}");
    assert_eq!(read_json(state_file(&data, "vaults.json")), list);
    instance.stop().await;
}

/// Another repository, branch or subfolder could hold notes it was kept from.
#[tokio::test]
async fn limited_to_a_git_vault_it_gets_no_other_repository_with_it() {
    let (data, instance, mut admin) = updated(&stopped_clock()).await;
    let app = instance.app.clone();
    let recipes = vault(&data, "Recipes");
    let id = listed_key(&mut admin).await["id"].clone();
    let uri = key_at(id.as_str().expect("ID"));
    let narrowed = json!({ "vaults": only(&[&recipes]) });
    assert_eq!(
        came_to(&mut admin, "PATCH", &uri, Some(narrowed)).await,
        DONE
    );
    let source = read_json(state_file(&data, "vaults.json"))["vaults"][&recipes]["source"].clone();
    let edit = async |field: &str, value: Value| {
        let mut source = source.clone();
        source[field] = value;
        let mut sent = adding(&data, "Recipes", source);
        sent["vault_id"] = json!(recipes);
        sent["confirm_identity_change"] = json!(true);
        came(&call(&app, "edit_vault", sent).await)
    };
    let others = [
        ("repository_url", json!("https://127.0.0.1:9/diary.git")),
        ("branch", json!("private")),
        ("vault_subdirectory", json!("elsewhere")),
    ];
    // Also while the Vault is on, or an agent would turn it off for nothing.
    for (field, value) in others.clone() {
        assert_eq!(edit(field, value).await, "vault_access_too_low", "{field}");
    }
    let off = json!({ "vault_id": recipes, "expected_registry_revision": revision(&data) });
    assert_eq!(came(&call(&app, "disable_vault", off).await), "ok");
    for (field, value) in others {
        assert_eq!(edit(field, value).await, "vault_access_too_low", "{field}");
    }
    // Spelled another way it is the same one, so this changes nothing else.
    assert_eq!(edit("branch", json!(" main ")).await, "ok");
    assert_eq!(edit("poll_interval_secs", json!(900)).await, "ok");
    // Whoever read the list too long ago hears that, and not a refusal.
    let mut late = adding(&data, "Recipes", source.clone());
    late["vault_id"] = json!(recipes);
    late["source"]["branch"] = json!("private");
    late["confirm_identity_change"] = json!(true);
    late["expected_registry_revision"] = json!(1);
    let late = came(&call(&app, "edit_vault", late).await);
    assert_eq!(late, "registry_revision_conflict");
    instance.stop().await;
}

/// An edit waits for the last change to the notes, and the token can be limited
/// meanwhile.
#[tokio::test]
async fn limited_while_its_edit_waits_it_gets_no_other_branch() {
    let (data, instance, mut admin) = updated(&stopped_clock()).await;
    let app = instance.app.clone();
    let family = vault(&data, "Family");
    let id = listed_key(&mut admin).await["id"].clone();
    let uri = key_at(id.as_str().expect("ID"));
    let running = instance.running_vault(family.parse().expect("an ID"));
    let changing = running.acquire_mutation().await.expect("the Vault runs");
    let before = revision(&data);
    let off = json!({ "vault_id": family, "expected_registry_revision": before });
    let turning_off = tokio::spawn({
        let app = app.clone();
        async move { came(&call(&app, "disable_vault", off).await) }
    });
    let is_off = async {
        while revision(&data) == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let is_off = tokio::time::timeout(Duration::from_secs(20), is_off).await;
    is_off.expect("the Vault is turned off");

    let mut sent = adding(
        &data,
        "Family",
        json!({ "type": "existing_git", "mode": "local_history", "branch": "private" }),
    );
    sent["vault_id"] = json!(family);
    sent["confirm_identity_change"] = json!(true);
    let mut edit = Box::pin(call(&app, "edit_vault", sent));
    let waits = tokio::time::timeout(Duration::from_millis(500), &mut edit).await;
    assert!(waits.is_err(), "it did not wait: {waits:?}");
    let narrowed = json!({ "vaults": only(&[&family]) });
    assert_eq!(
        came_to(&mut admin, "PATCH", &uri, Some(narrowed)).await,
        DONE
    );
    drop(changing);
    assert_eq!(came(&edit.await), "vault_access_too_low");
    assert_eq!(turning_off.await.expect("the call ends"), "ok");
    instance.stop().await;
}

/// The notes stay the same, so this is no other Vault.
#[tokio::test]
async fn limited_to_a_folder_it_turns_local_history_on_and_off() {
    let (data, instance, mut admin) = updated(&stopped_clock()).await;
    let app = instance.app.clone();
    let family = vault(&data, "Family");
    let id = listed_key(&mut admin).await["id"].clone();
    let uri = key_at(id.as_str().expect("ID"));
    let narrowed = json!({ "vaults": only(&[&family]) });
    assert_eq!(
        came_to(&mut admin, "PATCH", &uri, Some(narrowed)).await,
        DONE
    );
    let off = json!({ "vault_id": family, "expected_registry_revision": revision(&data) });
    assert_eq!(came(&call(&app, "disable_vault", off).await), "ok");
    let edit = async |source: Value| {
        let mut sent = adding(&data, "Family", source);
        sent["vault_id"] = json!(family);
        sent["confirm_identity_change"] = json!(true);
        came(&call(&app, "edit_vault", sent).await)
    };
    // It names no folder, so the Vault keeps its own.
    let history = json!({ "type": "existing_git", "mode": "local_history" });
    let mut other_branch = history.clone();
    other_branch["branch"] = json!("private");
    assert_eq!(edit(other_branch).await, "vault_access_too_low");
    assert_eq!(edit(history).await, "ok");
    assert_eq!(edit(json!({ "type": "local" })).await, "ok");
    instance.stop().await;
}

/// Every agent of 2.x had it, so nobody can say whose one of them is.
#[tokio::test]
async fn what_it_does_is_kept_under_the_name_of_the_key_alone() {
    let data = left_with(latest(), &[(CHANGE_NOTES, "true")]);
    std::fs::create_dir(data.path().join("vault/garden")).expect("folder");
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let app = instance.app.clone();
    let made = &activity(&data)[0];
    assert_eq!(made["action"], "key_made");
    assert_eq!(made["key"]["name"], NAME);
    assert_eq!(made["actor"], json!({ "server": true }));

    let family = vault(&data, "Family");
    let ledger = instance
        .running_vault(family.parse().expect("an ID"))
        .write_ledger();
    let lines = || {
        let message = crate::git::build_commit_message(&ledger.take(), false);
        let lines = message.lines().filter(|line| line.starts_with("- "));
        lines.map(str::to_string).collect::<Vec<_>>()
    };
    let folder = json!({ "type": "local", "path": data.path().join("vault/garden") });
    let garden = adding(&data, "Garden", folder);
    assert_eq!(came(&call(&app, "create_vault", garden).await), "ok");
    for (note, set_up) in [("Before", false), ("After", true)] {
        if set_up {
            instance.set_up(data.path()).await;
        }
        let note_to_make = json!({
            "vault_id": family, "relative_path": format!("{note}.md"), "content": "Hello.",
        });
        assert_eq!(came(&call(&app, "create_note", note_to_make).await), "ok");
        assert_eq!(lines(), [format!("- create \"{note}\": key \"{NAME}\"")]);
        let (now, to) = if set_up {
            ("enable", "enabled")
        } else {
            ("disable", "disabled")
        };
        let of_garden = json!({
            "vault_id": vault(&data, "Garden"), "expected_registry_revision": revision(&data),
        });
        let turned = call(&app, &format!("{now}_vault"), of_garden).await;
        assert_eq!(came(&turned), "ok", "{to}: {turned:#}");
        let entries = activity(&data);
        let entry = entries
            .iter()
            .rfind(|entry| entry["vault"]["name"] == "Garden");
        let actor = &entry.expect("an entry")["actor"];
        assert_eq!(actor["key"]["name"], NAME, "{actor}");
        assert_eq!(actor.as_object().expect("actor").len(), 1, "{actor}");
    }

    // An upload through a link of its making says no name either.
    let wanted = json!({ "vault_id": family, "target_relative_path": "scan.png" });
    let made = call(&app, "create_upload_link", wanted).await;
    let uri = link(&made, "upload_url");
    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
    let sent = upload(&app, None, &uri, "scan.png").await;
    drop(guard);
    assert_eq!(sent.0, 200, "{sent:?}");
    let logged = logs.lines().join("\n");
    assert!(
        logged.contains(NAME) && !logged.contains(FIRST_ADMIN),
        "{logged}"
    );
    assert_eq!(
        lines(),
        [format!("- import attachment \"scan.png\": key \"{NAME}\"")]
    );
    instance.stop().await;
}

#[tokio::test]
async fn the_admin_is_told_after_an_update_and_not_on_a_fresh_install() {
    let clock = stopped_clock();
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    let waiting = session(&instance.app, None).await;
    assert_eq!(waiting["agents_of_2x_until"], LAST_MOMENT);
    let cookie = instance.set_up(data.path()).await;
    let mut admin = browser_with(&instance, &cookie);
    let signed_out = session(&instance.app, None).await;
    assert_eq!(signed_out["agents_of_2x_until"], Value::Null);
    let page = admin.page().await;
    let [notice] = page["notices"].as_array().expect("notices").as_slice() else {
        panic!("one notice: {page:#}");
    };
    assert_eq!(notice["what"], "key_from_2x");
    assert_eq!(notice["key"]["name"], NAME);
    assert_eq!(notice["key"]["ends_at"], LAST_MOMENT);

    let (_, mut bob) = joined(&instance, &mut admin, "Bob").await;
    assert!(!bob.page().await.to_string().contains(NAME));
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(
        report["token_from_2x"],
        json!({ "ends_at": LAST_MOMENT, "yours": true })
    );
    assert_eq!(report["home_folders"]["ready"], false);
    assert!(report["home_folders"]["to_add"]["volume"].is_string());

    // Shortened, the notice has the day it ends now. Cancelled, it is gone.
    let id = listed_key(&mut admin).await["id"].clone();
    let uri = key_at(id.as_str().expect("ID"));
    let sooner = json!({ "ends_at": "2027-01-20T08:00:00Z" });
    assert_eq!(came_to(&mut admin, "PATCH", &uri, Some(sooner)).await, DONE);
    let notices = admin.page().await["notices"].clone();
    assert_eq!(notices[0]["key"]["ends_at"], "2027-01-20T08:00:00Z");
    assert_eq!(came_to(&mut admin, "DELETE", &uri, None).await, DONE);
    assert_eq!(admin.page().await["notices"], json!([]));
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["token_from_2x"], Value::Null);
    instance.stop().await;

    let data = data_folder();
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    let (instance, mut admin) = super::own_page::begun(&data, &clock).await;
    assert_eq!(admin.page().await["notices"], json!([]));
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["token_from_2x"], Value::Null);
    assert_eq!(report["home_folders"], json!({ "ready": true }));
    instance.stop().await;
}

/// Unlike the key Hatchdoor makes, an operator chose this one.
#[tokio::test]
async fn guesses_at_the_token_are_slowed_and_the_right_one_goes_on() {
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let from = |last: u8| instance.app_from(([192, 168, 1, last], 50_000).into());
    let (agent, guesser) = (from(20), from(66));
    for guess in 0..10 {
        let answer = received(&guesser, &format!("guess {guess}")).await;
        assert_eq!(answer, StatusCode::UNAUTHORIZED);
    }
    // Not even the right one gets in from there now, or the answer would tell.
    let slowed = received(&guesser, OLD_MCP_TOKEN).await;
    assert_eq!(slowed, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(received(&agent, OLD_MCP_TOKEN).await, StatusCode::OK);
    for guess in 0..12 {
        received(&agent, &format!("guess {guess}")).await;
    }
    assert_eq!(received(&agent, OLD_MCP_TOKEN).await, StatusCode::OK);
    let slowed = received(&guesser, OLD_MCP_TOKEN).await;
    assert_eq!(slowed, StatusCode::TOO_MANY_REQUESTS);
    let keys = std::fs::read(state_file(&data, "agent-keys.json")).expect("keys");
    assert!(!holds(&keys, OLD_MCP_TOKEN), "only a fingerprint is kept");
    instance.stop().await;
}

/// An agent whose key was cancelled asks several things at once.
#[tokio::test]
async fn the_same_wrong_token_sent_together_is_one_guess() {
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let app = &instance.app;
    let send = || received(app, "an older key");
    let answers = tokio::join!(send(), send(), send(), send());
    let no = StatusCode::UNAUTHORIZED;
    assert_eq!(answers, (no, no, no, no));
    let mut admin = browser_with(&instance, &instance.set_up(data.path()).await);
    let report = body(admin.ask("GET", "/api/v1/security", None).await).await;
    assert_eq!(report["wrong_tries"]["agent_keys"], 1);
    instance.stop().await;
}

/// A guess is slow to look at, and whoever hangs up meanwhile made it all the
/// same.
#[tokio::test]
async fn a_guess_counts_when_the_guesser_hangs_up() {
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let people = instance.people();
    let address = Some([192, 168, 1, 66].into());
    for guess in 0..10 {
        let guess = format!("guess {guess}");
        // Asked once, which begins the slow work, and then dropped.
        let asked = people.agent_behind(&guess, address);
        let answer = tokio::time::timeout(Duration::ZERO, asked).await;
        assert!(answer.is_err(), "{guess} was waited for");
        let sent = crate::people::fingerprint::of_code(&guess);
        let looked_at = async {
            while people.seen_before(&sent, address).is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let done = tokio::time::timeout(Duration::from_secs(20), looked_at).await;
        done.unwrap_or_else(|_| panic!("{guess} was never looked at"));
    }
    let next = people.agent_behind("guess 10", address).await;
    assert!(
        matches!(next, Err(crate::people::Refused::TooManyTries(_))),
        "{next:?}"
    );
    instance.stop().await;
}

/// The settings file is written after the people files, so a start or a setup
/// that stops halfway leaves less than usual. The next start makes it whole.
#[tokio::test]
async fn a_start_or_a_setup_cut_short_loses_no_key() {
    let clock = stopped_clock();
    let data = left_with(latest(), &[]);
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    let cookie = instance.set_up(data.path()).await;
    let mut admin = browser_with(&instance, &cookie);
    let whole = listed_key(&mut admin).await;
    instance.stop().await;
    let mut keys = read_json(state_file(&data, "agent-keys.json"));
    keys["keys"][0]
        .as_object_mut()
        .expect("key")
        .remove("person_id");
    std::fs::write(state_file(&data, "agent-keys.json"), keys.to_string()).expect("keys");
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    admin.moves_to(&instance);
    assert_eq!(listed_key(&mut admin).await["id"], whole["id"]);
    instance.stop().await;

    let data = left_with(latest(), &[]);
    let first = std::fs::read(state_file(&data, "instance.json")).expect("instance.json");
    start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
    for file in ["people.json", "sign-ins.json", "vault-access.json"] {
        std::fs::remove_file(state_file(&data, file)).expect(file);
    }
    std::fs::write(state_file(&data, "instance.json"), first).expect("instance.json");
    let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
    assert_eq!(received(&instance.app, OLD_MCP_TOKEN).await, StatusCode::OK);
    assert_eq!(keys_on_file(&data).as_array().expect("keys").len(), 1);
    instance.stop().await;
}

/// 2.x took the token from the environment before the one saved in Settings.
#[tokio::test]
async fn a_token_in_the_environment_is_the_one_that_goes_on() {
    let data = left_with(latest(), &[]);
    let token = [WITH_THE_TOKEN, &[("HATCHDOOR_MCP_BEARER_TOKEN", " short ")]].concat();
    let instance = start_with(&data, &token, &stopped_clock()).await;
    assert_eq!(received(&instance.app, "short").await, StatusCode::OK);
    let saved = received(&instance.app, OLD_MCP_TOKEN).await;
    assert_eq!(saved, StatusCode::UNAUTHORIZED);
    instance.stop().await;
}
