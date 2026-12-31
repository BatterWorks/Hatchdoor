//! Agent keys, from making one to the refused call after it ended, through the
//! assembled router, whose web API and `/mcp` share one set of people.

use super::managing::{joined, last_entries, own_id, people, removal};
use super::own_page::{Browser, FIREFOX, SECOND_KEY};
use super::vault_access::{came_to, set_up_at, set_up_with, share, stop_sharing, with_vaults};
use super::*;
use crate::mcp::limits::TOOL_CALLS_PER_MINUTE;
use crate::people::files::{self, Loaded};
use crate::people::{Level, Records, code_shown, save_change};
use crate::server::test_instance::mcp_tool_call;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

pub(super) const CONNECT: &str = "HATCHDOOR_MCP_ENABLED";
pub(super) const CHANGE_NOTES: &str = "HATCHDOOR_MCP_WRITE_ENABLED";
pub(super) const KEYS: &str = "/api/v1/me/agent-keys";
/// A Vault that is nowhere.
pub(super) const NONE: &str = "00000000-0000-4000-8000-000000000000";
pub(super) const MINUTE: Duration = Duration::from_secs(60);
pub(super) const DAY: Duration = Duration::from_secs(24 * 60 * 60);
pub(super) const DONE: (u16, String) = (204, String::new());

pub(super) fn key_at(id: &str) -> String {
    format!("{KEYS}/{id}")
}

pub(super) fn keys_of(person: &str) -> String {
    format!("/api/v1/people/{person}/agent-keys")
}

pub(super) fn no(status: u16, code: &str) -> (u16, String) {
    (status, code.to_string())
}

/// A key as somebody asks for it, on every Vault they reach.
pub(super) fn asked(name: &str, level: &str) -> Value {
    json!({ "name": name, "level": level, "vaults": "every" })
}

pub(super) fn only(vaults: &[&str]) -> Value {
    json!({ "picked": vaults })
}

/// Make a key at `uri` with the code of the app holding `app`. Its ID and its
/// secret.
pub(super) async fn make_at(
    browser: &mut Browser,
    instance: &TestInstance,
    app: &str,
    uri: &str,
    mut asked: Value,
) -> (String, String) {
    instance.next_code();
    asked["proof"] = json!(code_shown(app, instance.now()));
    let answer = browser.ask("POST", uri, Some(asked)).await;
    let status = answer.status();
    assert_eq!(answer.headers()["cache-control"], "no-store");
    let made = body(answer).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let text = |value: &Value| value.as_str().expect("text").to_string();
    (text(&made["id"]), text(&made["key"]))
}

/// The admin's Vaults, and Ann, who has "Family" to read and write and "Work"
/// to read. "Diary" is the admin's alone.
pub(super) struct Shared {
    pub data: TempDir,
    pub instance: TestInstance,
    pub family: String,
    pub work: String,
    pub diary: String,
    pub admin: Browser,
    pub ann: Browser,
    pub ann_id: String,
}

pub(super) async fn shared() -> Shared {
    shared_from(with_vaults(&["Family", "Work", "Diary"]), &stopped_clock()).await
}

/// The same with a people folder, so that everyone has a home folder.
pub(super) async fn shared_with_homes() -> Shared {
    shared_with_homes_at(&stopped_clock()).await
}

pub(super) async fn shared_with_homes_at(clock: &Clock) -> Shared {
    let listed = with_vaults(&["Family", "Work", "Diary"]);
    std::fs::create_dir(listed.0.path().join("people")).expect("people folder");
    shared_from(listed, clock).await
}

async fn shared_from((data, ids): (TempDir, Vec<String>), clock: &Clock) -> Shared {
    let (instance, mut admin) = set_up_at(&data, &[], clock).await;
    flip(&mut admin, &instance, CONNECT, "true").await;
    let (ann_id, ann) = joined(&instance, &mut admin, "Ann").await;
    for (vault, level) in [(&ids[0], "read_write"), (&ids[1], "read")] {
        let shared = share(&mut admin, vault, &ann_id, level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    Shared {
        data,
        instance,
        family: ids[0].clone(),
        work: ids[1].clone(),
        diary: ids[2].clone(),
        admin,
        ann,
        ann_id,
    }
}

/// Save a setting, as the admin with proof.
pub(super) async fn flip(admin: &mut Browser, instance: &TestInstance, key: &str, value: &str) {
    let sent = json!({ "updates": { key: value }, "proof": instance.next_code() });
    let answer = admin.ask("PATCH", "/api/settings", Some(sent)).await;
    assert_eq!(answer.status(), StatusCode::OK, "{key}={value}");
}

impl Shared {
    /// The server stops and starts with these settings.
    pub async fn starts_again(mut self, settings: &[(&'static str, String)]) -> Self {
        let clock = self.instance.clock().clone();
        self.instance.stop().await;
        let settings: Vec<_> = settings
            .iter()
            .map(|(key, it)| (*key, it.as_str()))
            .collect();
        let started = TestInstance::start(self.data.path(), &settings, &clock).await;
        self.instance = started.expect("start");
        self.admin.moves_to(&self.instance);
        self.ann.moves_to(&self.instance);
        self
    }

    /// A key Ann makes for herself.
    pub async fn anns(&mut self, asked: Value) -> (String, String) {
        make_at(&mut self.ann, &self.instance, SECOND_KEY, KEYS, asked).await
    }

    pub async fn admins(&mut self, asked: Value) -> (String, String) {
        make_at(&mut self.admin, &self.instance, FIRST_KEY, KEYS, asked).await
    }

    pub async fn set(&mut self, key: &str, value: &str) {
        flip(&mut self.admin, &self.instance, key, value).await;
    }

    pub async fn call(&self, secret: &str, tool: &str, arguments: Value) -> Value {
        mcp_tool_call(&self.instance.app, secret, tool, arguments).await
    }

    /// What reading the note of a Vault comes to with this key.
    pub async fn reads(&self, secret: &str, vault: &str) -> String {
        let note = json!({ "vault_id": vault, "slug": "home" });
        came(&self.call(secret, "get_note", note).await)
    }

    /// What adding a line to it comes to.
    pub async fn writes(&self, secret: &str, vault: &str) -> String {
        let answer = self.adds_a_line(secret, vault).await;
        came(&answer)
    }

    async fn adds_a_line(&self, secret: &str, vault: &str) -> Value {
        let note = json!({ "vault_id": vault, "slug": "home" });
        let read = self.call(secret, "get_note", note.clone()).await;
        let hash = found(&read, "content_hash").expect("the note's hash");
        let mut adding = note;
        adding["content"] = json!("One more line.");
        adding["expected_content_hash"] = json!(hash);
        self.call(secret, "append_to_note", adding).await
    }

    pub fn on_file(&self) -> String {
        std::fs::read_to_string(state_file(&self.data, "agent-keys.json")).expect("the keys")
    }
}

/// "ok", or the code of a refusal.
pub(super) fn came(answer: &Value) -> String {
    let result = &answer["result"];
    if result["isError"] == false {
        return "ok".to_string();
    }
    result["structuredContent"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("neither an answer nor a coded refusal: {answer}"))
        .to_string()
}

/// How `/mcp` receives a client with this key.
pub(super) async fn received(app: &Router, secret: &str) -> StatusCode {
    let request = to_mcp(
        secret,
        "server/discover",
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "server/discover",
            "params": { "_meta": modern() },
        }),
    );
    send(app, request).await.status()
}

pub(super) fn modern() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

pub(super) fn to_mcp(secret: &str, method: &str, sent: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {secret}"))
        .header("mcp-protocol-version", "2026-07-28")
        .header("mcp-method", method)
        .header("mcp-name", method)
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .body(Body::from(sent.to_string()))
        .expect("request")
}

/// The tools an agent with this key is shown.
pub(super) async fn listed_tools(app: &Router, secret: &str) -> Vec<Value> {
    let listed = to_mcp(
        secret,
        "tools/list",
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": modern() },
        }),
    );
    let answer = send(app, listed).await;
    let bytes = to_bytes(answer.into_body(), usize::MAX)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("text");
    let json = text.lines().find_map(|line| line.strip_prefix("data:"));
    let listed: Value = serde_json::from_str(json.unwrap_or(&text)).expect("tools");
    let tools = listed["result"]["tools"].as_array();
    tools.expect("tools").clone()
}

/// Ask the web API with a key and nothing else.
pub(super) async fn over_the_web(
    app: &Router,
    secret: &str,
    method: &str,
    uri: &str,
) -> StatusCode {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("authorization", format!("Bearer {secret}"))
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .expect("request");
    send(app, request).await.status()
}

/// Send a small file with a key, or with nothing but what `uri` holds.
pub(super) async fn upload(
    app: &Router,
    secret: Option<&str>,
    uri: &str,
    name: &str,
) -> (u16, String) {
    let form = format!(
        "--form\r\nContent-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
         {name}\r\n--form\r\nContent-Disposition: form-data; name=\"file\"; \
         filename=\"{name}\"\r\n\r\nbytes\r\n--form--\r\n"
    );
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "multipart/form-data; boundary=form");
    if let Some(secret) = secret {
        request = request.header("authorization", format!("Bearer {secret}"));
    }
    let answer = send(app, request.body(Body::from(form)).expect("request")).await;
    refusal_of(answer).await
}

pub(super) async fn refusal_of(answer: Response) -> (u16, String) {
    let status = answer.status();
    if status.is_success() {
        return (status.as_u16(), String::new());
    }
    let code = body(answer).await["code"].as_str().map(str::to_string);
    (status.as_u16(), code.unwrap_or_default())
}

pub(super) fn attachments(vault: &str) -> String {
    format!("/api/v1/vaults/{vault}/attachments")
}

pub(super) fn asset(vault: &str, name: &str) -> String {
    format!("/api/v1/vaults/{vault}/assets/{name}")
}

/// The text `field` holds, wherever in `value` it is.
pub(super) fn found<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    let fields = value.as_object()?;
    let here = fields.get(field).and_then(Value::as_str);
    here.or_else(|| fields.values().find_map(|value| found(value, field)))
}

/// The path of a link in a tool's answer.
pub(super) fn link(answer: &Value, field: &str) -> String {
    found(answer, field)
        .and_then(|url| url.strip_prefix("http://localhost"))
        .unwrap_or_else(|| panic!("{field} in {answer:#}"))
        .to_string()
}

#[tokio::test]
async fn a_key_does_the_lower_of_its_own_level_and_its_persons() {
    let mut here = shared().await;
    let (_, reading) = here.anns(asked("Reader", "read")).await;
    let (_, writing) = here.anns(asked("Writer", "read_write")).await;
    let (family, work) = (here.family.clone(), here.work.clone());

    assert_eq!(here.reads(&reading, &family).await, "ok");
    let refused = here.adds_a_line(&reading, &family).await;
    assert_eq!(came(&refused), "vault_access_too_low");
    let said = refused.to_string();
    assert!(said.contains("This agent key has read"), "{said}");
    assert!(said.contains("needs read and write"), "{said}");

    assert_eq!(here.writes(&writing, &family).await, "ok");
    assert_eq!(here.reads(&writing, &work).await, "ok");
    let refused = here.adds_a_line(&writing, &work).await;
    assert_eq!(came(&refused), "vault_access_too_low");
    let said = refused.to_string();
    assert!(said.contains("its person has only read"), "{said}");

    // The files say the same.
    let note = |name: &str| {
        let file = here.data.path().join("vault").join(name).join("Home.md");
        std::fs::read_to_string(file).expect("note")
    };
    assert_eq!(note("family").matches("One more line.").count(), 1);
    assert!(!note("work").contains("One more line."));

    // Whoever owns the Vault manages it. Their key does not.
    let (_, owners) = here.admins(asked("Owner's", "read_write")).await;
    let turning_off = json!({ "vault_id": family, "expected_registry_revision": 1 });
    let refused = here.call(&owners, "disable_vault", turning_off).await;
    let said = refused.to_string();
    assert!(said.contains("This agent key has read and write"), "{said}");
    assert!(said.contains("needs manage"), "{said}");
    here.instance.stop().await;
}

/// What a call of a tool takes at least, with `vault` in every place a Vault
/// goes.
pub(super) fn least(tool: &Value, vault: &str) -> Value {
    let schema = &tool["inputSchema"];
    let mut arguments = json!({});
    let needed = schema["required"].as_array().cloned().unwrap_or_default();
    let mut names: Vec<&str> = needed.iter().filter_map(Value::as_str).collect();
    for optional in ["vault_id", "scope"] {
        if schema["properties"].get(optional).is_some() && !names.contains(&optional) {
            names.push(optional);
        }
    }
    for name in names {
        arguments[name] = match name {
            "vault_id" | "scope" => json!(vault),
            "slug" => json!("home"),
            "expected_content_hash" => json!("0".repeat(64)),
            "expected_registry_revision" => json!(1),
            "content" | "new_content" => json!("# New"),
            "relative_path" | "new_relative_path" | "target_relative_path" => json!("New.png"),
            "content_base64" => json!("Ynl0ZXM="),
            "where" | "conditions" => json!([{ "type": "tag", "tag": "home" }]),
            "edits" => json!([{ "old_text": "porridge", "new_text": "soup" }]),
            "updates" | "set" => json!({ "status": "done" }),
            "operations" => json!([
                { "op": "get_note", "arguments": { "vault_id": vault, "slug": "home" } }
            ]),
            _ => match &schema["properties"][name] {
                kind if kind["enum"].is_array() => kind["enum"][0].clone(),
                kind if kind["type"] == "integer" => json!(1),
                kind if kind["type"] == "boolean" => json!(false),
                kind if kind["type"] == "array" => json!(["home"]),
                kind if kind["type"] == "object" => json!({}),
                _ => json!("home"),
            },
        };
    }
    arguments
}

#[tokio::test]
async fn a_vault_out_of_a_keys_reach_is_answered_like_one_that_does_not_exist() {
    let mut here = shared().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let mut picked = asked("Picked", "read_write");
    picked["vaults"] = only(&[&here.family]);
    let (_, picked) = here.anns(picked).await;
    let (_, every) = here.anns(asked("Every", "read_write")).await;

    let tools = listed_tools(&here.instance.app, &picked).await;
    let about_a_vault: Vec<&Value> = tools
        .iter()
        .filter(|tool| {
            let takes = &tool["inputSchema"]["properties"];
            takes.get("vault_id").is_some()
                || takes.get("scope").is_some()
                || tool["name"] == "batch"
        })
        .collect();
    assert!(about_a_vault.len() > 30, "{}", about_a_vault.len());

    // Ann reads "Work", and one of these keys does not. Nor does she read
    // "Diary", so neither does the other.
    for (secret, theirs) in [(&picked, &here.work), (&every, &here.diary)] {
        for tool in &about_a_vault {
            let name = tool["name"].as_str().expect("name");
            let real = here.call(secret, name, least(tool, theirs)).await;
            let made_up = here.call(secret, name, least(tool, NONE)).await;
            let real = real.to_string().replace(theirs.as_str(), NONE);
            assert_eq!(real, made_up.to_string(), "{name}");
            assert!(real.contains("vault_not_found"), "{name}: {real}");
        }
    }

    // A batch that writes, too.
    for (secret, theirs) in [(&picked, &here.work), (&every, &here.diary)] {
        let write = async |vault: &str| {
            let item = json!({ "vault_id": vault, "slug": "home", "content": "more" });
            let items = json!({ "operations": [{ "op": "append_to_note", "arguments": item }] });
            here.call(secret, "batch", items).await.to_string()
        };
        let real = write(theirs).await.replace(theirs.as_str(), NONE);
        assert_eq!(real, write(NONE).await);
        assert!(real.contains("vault_not_found"), "{real}");
    }

    // What goes over every Vault leaves it out without a word.
    for (secret, hidden) in [(&picked, vec!["Work", "Diary"]), (&every, vec!["Diary"])] {
        for tool in &about_a_vault {
            if tool["inputSchema"]["properties"].get("scope").is_none() {
                continue;
            }
            let name = tool["name"].as_str().expect("name");
            let mut arguments = least(tool, "all");
            if arguments.get("query").is_some() && name != "query_notes" {
                arguments["query"] = json!("porridge");
            }
            let said = here.call(secret, name, arguments).await;
            assert_ne!(said["result"]["isError"], true, "{name}: {said}");
            assert!(said["result"].is_object(), "{name}: {said}");
            let said = said.to_string();
            for vault in &hidden {
                assert!(!said.contains(vault), "{name}: {said}");
            }
        }
        let listed = here.call(secret, "list_vaults", json!({})).await;
        let listed = listed.to_string();
        assert!(listed.contains("Family"), "{listed}");
        for (name, id) in [("Work", &here.work), ("Diary", &here.diary)] {
            let shown = !hidden.contains(&name);
            assert_eq!(listed.contains(name), shown, "{name}: {listed}");
            assert_eq!(listed.contains(id.as_str()), shown, "{name}: {listed}");
        }
    }
    here.instance.stop().await;
}

#[tokio::test]
async fn reach_that_ends_is_gone_at_the_next_call() {
    let mut here = shared().await;
    let (_, key) = here.anns(asked("Laptop", "read_write")).await;
    let (family, diary) = (here.family.clone(), here.diary.clone());
    assert_eq!(here.reads(&key, &family).await, "ok");
    let ended = stop_sharing(&mut here.admin, &family, &here.ann_id).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(here.reads(&key, &family).await, "vault_not_found");

    // Through a group, for as long as she is in it.
    let group = json!({ "name": "Writers", "person_ids": [here.ann_id] });
    let group = here.admin.ask("POST", "/api/v1/groups", Some(group)).await;
    let group = body(group).await["id"].as_str().expect("id").to_string();
    let holder = format!("groups/{group}");
    let shared = share(&mut here.admin, &diary, &holder, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    assert_eq!(here.reads(&key, &diary).await, "ok");
    let place = format!("/api/v1/groups/{group}/people/{}", here.ann_id);
    let taken_out = came_to(&mut here.admin, "DELETE", &place, None).await;
    assert_eq!(taken_out, DONE);
    assert_eq!(here.reads(&key, &diary).await, "vault_not_found");

    assert_eq!(received(&here.instance.app, &key).await, StatusCode::OK);
    let proof = json!({ "proof": here.instance.next_code() });
    let removed = came_to(&mut here.admin, "POST", &removal(&here.ann_id), Some(proof)).await;
    assert_eq!(removed, DONE);
    let refused = received(&here.instance.app, &key).await;
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    let entries = last_entries(&here.data, 6);
    let ended = entries
        .iter()
        .find(|entry| entry["action"] == "key_cancelled")
        .expect("the key of someone removed ends");
    assert_eq!(ended["key"]["name"], "Laptop");
    assert_eq!(ended["person"], "Ann");
    assert!(!here.on_file().contains("Laptop"));
    here.instance.stop().await;
}

#[tokio::test]
async fn an_ended_and_a_cancelled_key_are_refused_and_no_secret_is_kept() {
    let mut here = shared().await;
    let (cancelled_id, cancelled) = here.anns(asked("Old laptop", "read")).await;
    let mut ending = asked("For half an hour", "read");
    let end = here.instance.now() + 30 * MINUTE;
    ending["ends_at"] = json!(crate::people::written_time(end));
    let (ending_id, ending) = here.anns(ending).await;
    let app = here.instance.app.clone();
    for key in [&cancelled, &ending] {
        assert_eq!(received(&app, key).await, StatusCode::OK);
        assert!(!here.on_file().contains(key.as_str()));
        for entry in walk(here.data.path()) {
            let held = std::fs::read(&entry).unwrap_or_default();
            assert!(!holds(&held, key), "{} holds a secret", entry.display());
        }
    }
    let gone = came_to(&mut here.ann, "DELETE", &key_at(&cancelled_id), None).await;
    assert_eq!(gone, DONE);
    let refused = StatusCode::UNAUTHORIZED;
    assert_eq!(received(&app, &cancelled).await, refused);

    here.instance.advance(30 * MINUTE);
    assert_eq!(received(&app, &ending).await, refused);
    let page = here.ann.page().await;
    assert_eq!(page["agent_keys"][0]["ended"], true, "{page}");

    // It stays on the list, says so, and changes no more.
    let later = json!({ "name": "For a month" });
    let changed = came_to(&mut here.ann, "PATCH", &key_at(&ending_id), Some(later)).await;
    assert_eq!(changed, no(409, "agent_key_ended"));
    let cleared = came_to(&mut here.ann, "DELETE", &key_at(&ending_id), None).await;
    assert_eq!(cleared, DONE);
    assert_eq!(last_entries(&here.data, 1)[0]["action"], "key_cleared");
    assert_eq!(here.ann.page().await["agent_keys"], json!([]));
    here.instance.stop().await;
}

/// Every file under `folder`.
fn walk(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).expect("folder") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[tokio::test]
async fn a_key_is_accepted_on_the_two_attachment_routes_and_no_other() {
    let mut here = shared().await;
    let (_, reading) = here.anns(asked("Reader", "read")).await;
    let (_, writing) = here.anns(asked("Writer", "read_write")).await;
    let (family, work, diary) = (&here.family, &here.work, &here.diary);
    let app = &here.instance.app;

    let sent = upload(app, Some(&writing), &attachments(family), "scan.png").await;
    assert_eq!(sent.0, 200, "{sent:?}");
    let too_low = no(403, "vault_access_too_low");
    let sent = upload(app, Some(&reading), &attachments(family), "two.png").await;
    assert_eq!(sent, too_low);
    let sent = upload(app, Some(&writing), &attachments(work), "two.png").await;
    assert_eq!(sent, too_low);
    for vault in [diary.as_str(), NONE] {
        let sent = upload(app, Some(&writing), &attachments(vault), "two.png").await;
        assert_eq!(sent, no(404, "vault_not_found"), "{vault}");
        let read = over_the_web(app, &writing, "GET", &asset(vault, "scan.png")).await;
        assert_eq!(read, StatusCode::NOT_FOUND, "{vault}");
    }
    for key in [&reading, &writing] {
        let read = over_the_web(app, key, "GET", &asset(family, "scan.png")).await;
        assert_eq!(read, StatusCode::OK);
    }

    // Every other address of the web API, taken from the router.
    let source = include_str!("../../server.rs");
    let router = &source[source.find("pub fn build_router(").expect("the router")..];
    let router = &router[..router.find("\n}\n").expect("its end")];
    let mut refused = 0;
    for route in router.split('"').filter(|text| text.starts_with("/api/")) {
        // What anyone asks before they are signed in, and a link's own.
        let open = [
            "/session",
            "/setup",
            "/sign-in",
            "/sign-out",
            "/invite",
            "/reset",
        ]
        .iter()
        .any(|open| route.starts_with(&format!("/api/v1{open}")));
        // What `/health` tells too, and what only a demo has.
        let open = open || route == "/api/startup-status";
        if open || route.contains("/transfers/") || route.contains("/demo/") {
            continue;
        }
        let uri = route
            .replace("{vault_id}", family)
            .replace("{slug}", "home")
            .replace("{person_id}", &here.ann_id)
            .replace("{*path}", "scan.png");
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let takes_a_key = (method == "GET" && route.ends_with("/assets/{*path}"))
                || (method == "POST" && route.ends_with("/attachments"));
            if takes_a_key {
                continue;
            }
            let came = over_the_web(app, &writing, method, &uri).await;
            let fits = [StatusCode::UNAUTHORIZED, StatusCode::METHOD_NOT_ALLOWED];
            assert!(fits.contains(&came), "{method} {route}: {came}");
            refused += usize::from(came == StatusCode::UNAUTHORIZED);
        }
    }
    assert!(refused > 40, "{refused}");
    here.instance.stop().await;
}

#[tokio::test]
async fn one_keys_calls_never_use_up_the_budget_of_another() {
    let mut here = shared().await;
    let (_, busy) = here.anns(asked("Busy", "read_write")).await;
    let (_, calm) = here.anns(asked("Calm", "read")).await;
    let (app, family) = (here.instance.app.clone(), here.family.clone());
    let sent = upload(&app, Some(&busy), &attachments(&family), "scan.png").await;
    assert_eq!(sent.0, 200, "{sent:?}");
    let scan = asset(&family, "scan.png");
    let mut last = StatusCode::OK;
    for _ in 0..=TOOL_CALLS_PER_MINUTE {
        last = over_the_web(&app, &busy, "GET", &scan).await;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let other = over_the_web(&app, &calm, "GET", &scan).await;
    assert_eq!(other, StatusCode::OK);
    assert_eq!(here.reads(&calm, &family).await, "ok");
    here.instance.stop().await;
}

#[tokio::test]
async fn the_two_switches_decide_over_every_key() {
    let mut here = shared().await;
    let (_, key) = here.anns(asked("Laptop", "read_write")).await;
    let family = here.family.clone();
    let app = here.instance.app.clone();
    let switches = |connect: bool, change_notes: bool| json!({ "connect": connect, "change_notes": change_notes });
    assert_eq!(here.ann.page().await["agents"], switches(true, true));
    assert_eq!(here.writes(&key, &family).await, "ok");

    // Flipping either takes proof, once the last one is over.
    here.instance.advance(15 * MINUTE + MINUTE);
    for (setting, value) in [(CHANGE_NOTES, "false"), (CONNECT, "false")] {
        let sent = json!({ "updates": { setting: value } });
        let refused = came_to(&mut here.admin, "PATCH", "/api/settings", Some(sent)).await;
        assert_eq!(refused, no(403, "proof_needed"), "{setting}");
    }
    // Back on, just as well.
    here.set(CONNECT, "false").await;
    here.instance.advance(15 * MINUTE + MINUTE);
    let sent = json!({ "updates": { CONNECT: "true" } });
    let refused = came_to(&mut here.admin, "PATCH", "/api/settings", Some(sent)).await;
    assert_eq!(refused, no(403, "proof_needed"));
    here.set(CONNECT, "true").await;
    // Nothing else in Settings does.
    let sent = json!({ "updates": { "HATCHDOOR_MCP_RATE_LIMITS_ENABLED": "true" } });
    let saved = came_to(&mut here.admin, "PATCH", "/api/settings", Some(sent)).await;
    assert_eq!(saved.0, 200, "{saved:?}");
    assert_eq!(here.ann.page().await["agents"], switches(true, true));

    here.set(CHANGE_NOTES, "false").await;
    assert_eq!(here.reads(&key, &family).await, "ok");
    let refused = here.adds_a_line(&key, &family).await.to_string();
    assert!(refused.contains("write tools are disabled"), "{refused}");
    let sent = upload(&app, Some(&key), &attachments(&family), "scan.png").await;
    assert_eq!(sent.0, 403, "{sent:?}");
    assert_eq!(here.ann.page().await["agents"], switches(true, false));

    here.set(CONNECT, "false").await;
    let refused = received(&app, &key).await;
    assert_ne!(refused, StatusCode::OK);
    let read = over_the_web(&app, &key, "GET", &asset(&family, "Home.md")).await;
    assert_eq!(read, StatusCode::UNAUTHORIZED);
    assert_eq!(here.ann.page().await["agents"], switches(false, false));

    here.set(CONNECT, "true").await;
    here.set(CHANGE_NOTES, "true").await;
    assert_eq!(here.writes(&key, &family).await, "ok");
    here.instance.stop().await;
}

/// An upload can take minutes. One that is under way when an admin stops agents
/// is not written.
#[tokio::test]
async fn an_upload_under_way_stops_with_the_switches() {
    let mut here = shared().await;
    let (_, key) = here.anns(asked("Laptop", "read_write")).await;
    let family = here.family.clone();
    for setting in [CHANGE_NOTES, CONNECT] {
        let (body, chunks) = tokio::sync::mpsc::channel::<Result<&str, std::io::Error>>(1);
        let start = "--form\r\nContent-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
                     slow.png\r\n--form\r\nContent-Disposition: form-data; name=\"file\"; \
                     filename=\"slow.png\"\r\n\r\nby";
        body.send(Ok(start)).await.expect("room for one");
        let request = Request::builder()
            .method("POST")
            .uri(attachments(&family))
            .header("host", "localhost")
            .header("content-type", "multipart/form-data; boundary=form")
            .header("authorization", format!("Bearer {key}"))
            .body(Body::from_stream(ReceiverStream::new(chunks)))
            .expect("request");
        let app = here.instance.app.clone();
        let upload = tokio::spawn(async move { send(&app, request).await });
        // There is room again once the start is read.
        let rest = body.reserve_owned().await.expect("read");
        here.set(setting, "false").await;
        drop(rest.send(Ok("tes\r\n--form--\r\n")));
        let refused = refusal_of(upload.await.expect("upload")).await;
        assert_eq!(refused, no(403, "mcp_write_disabled"), "{setting}");
        here.set(setting, "true").await;
    }
    let app = here.instance.app.clone();
    let written = over_the_web(&app, &key, "GET", &asset(&family, "slow.png")).await;
    assert_eq!(written, StatusCode::NOT_FOUND);
    here.instance.stop().await;
}

#[tokio::test]
async fn a_fresh_install_lets_agents_change_notes_once_they_may_connect() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut admin) = set_up_with(&data, &[]).await;
    let settings = body(admin.ask("GET", "/api/settings", None).await).await;
    let value = |key: &str| {
        let all = settings["settings"].as_array().expect("settings");
        let setting = all.iter().find(|setting| setting["key"] == key);
        setting.map(|setting| setting["value"].clone())
    };
    assert_eq!(value(CONNECT), Some(json!("false")));
    assert_eq!(value(CHANGE_NOTES), Some(json!("true")));
    assert_eq!(value("HATCHDOOR_MCP_BEARER_TOKEN"), None);
    instance.stop().await;
}

/// A token of 2.x, from `.env` or saved in Settings, stops no start and opens
/// nothing.
#[tokio::test]
async fn the_shared_token_of_2_x_opens_nothing() {
    let (data, _) = with_vaults(&["Family"]);
    let settings = [
        (CONNECT, "true"),
        ("HATCHDOOR_MCP_BEARER_TOKEN", "the-shared-token"),
    ];
    let (instance, _) = set_up_with(&data, &settings).await;
    let refused = received(&instance.app, "the-shared-token").await;
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    instance.stop().await;
}

/// The answer that makes a key says where to use it, as far as the server
/// knows.
#[tokio::test]
async fn a_new_key_comes_with_the_public_address() {
    for (settings, address) in [
        (vec![], Value::Null),
        (
            vec![("HATCHDOOR_PUBLIC_URL", "https://notes.example.com/")],
            json!("https://notes.example.com/mcp"),
        ),
    ] {
        let (data, _) = with_vaults(&["Family"]);
        let (instance, mut admin) = set_up_with(&data, &settings).await;
        let mut key = asked("Laptop", "read");
        key["proof"] = json!(instance.next_code());
        let made = body(admin.ask("POST", KEYS, Some(key)).await).await;
        assert_eq!(made["address"], address, "{settings:?}");
        instance.stop().await;
    }
}

#[tokio::test]
async fn a_transfer_link_stops_with_its_key_and_its_vault() {
    let mut here = shared().await;
    let (id, key) = here.anns(asked("Laptop", "read_write")).await;
    let app = here.instance.app.clone();
    let family = here.family.clone();
    let sent = upload(&app, Some(&key), &attachments(&family), "scan.png").await;
    assert_eq!(sent.0, 200, "{sent:?}");
    let fetch = async |url: String| {
        let request = Request::builder().uri(url).body(Body::empty());
        refusal_of(send(&app, request.expect("request")).await).await
    };
    let scan = json!({ "vault_id": family, "relative_path": "scan.png" });
    let download = here.call(&key, "get_attachment", scan).await;
    let download = link(&download, "download_url");
    let wanted = |name: &str| json!({ "vault_id": family, "target_relative_path": name });
    let mut uploads = Vec::new();
    for name in ["one.png", "two.png", "three.png"] {
        let made = here.call(&key, "create_upload_link", wanted(name)).await;
        uploads.push(link(&made, "upload_url"));
    }

    // It works for whoever holds it, and the log says whose it was.
    assert_eq!(fetch(download.clone()).await.0, 200);
    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
    let sent = upload(&app, None, &uploads[0], "one.png").await;
    drop(guard);
    assert_eq!(sent.0, 200, "{sent:?}");
    let logged = logs.lines().join("\n");
    assert!(logged.contains("Ann uploaded 'one.png'"), "{logged}");
    assert!(logged.contains("the agent key 'Laptop'"), "{logged}");

    // Without the Vault, both are answered as if it did not exist.
    let ended = stop_sharing(&mut here.admin, &family, &here.ann_id).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    let nowhere = no(404, "vault_not_found");
    assert_eq!(fetch(download.clone()).await, nowhere);
    assert_eq!(upload(&app, None, &uploads[1], "two.png").await, nowhere);

    let shared = share(&mut here.admin, &family, &here.ann_id, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    assert_eq!(fetch(download.clone()).await.0, 200);
    let gone = came_to(&mut here.ann, "DELETE", &key_at(&id), None).await;
    assert_eq!(gone, DONE);
    let invalid = no(403, "transfer_link_invalid");
    assert_eq!(fetch(download).await, invalid);
    assert_eq!(upload(&app, None, &uploads[2], "three.png").await, invalid);
    for (name, there) in [("one.png", true), ("two.png", false), ("three.png", false)] {
        let file = here.data.path().join("vault/family").join(name);
        assert_eq!(file.exists(), there, "{name}");
    }
    here.instance.stop().await;
}

#[tokio::test]
async fn an_open_subscription_closes_with_its_key() {
    let mut here = shared().await;
    let (id, key) = here.anns(asked("Laptop", "read")).await;
    let sent = json!({
        "jsonrpc": "2.0", "id": 9, "method": "subscriptions/listen",
        "params": { "_meta": modern(), "notifications": { "toolsListChanged": true } },
    });
    let request = to_mcp(&key, "subscriptions/listen", sent);
    let stream = send(&here.instance.app, request).await;
    assert_eq!(stream.status(), StatusCode::OK);
    let mut stream = stream.into_body().into_data_stream();
    let first = stream.next().await.expect("open").expect("event");
    assert!(!first.is_empty());
    let gone = came_to(&mut here.ann, "DELETE", &key_at(&id), None).await;
    assert_eq!(gone, DONE);
    let rest = async { while stream.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(10), rest)
        .await
        .expect("the stream ends with the key");
    here.instance.stop().await;
}

#[tokio::test]
async fn an_admin_sees_and_cancels_every_key_and_makes_one_for_somebody() {
    let mut here = shared().await;
    let (_, admins) = here.admins(asked("Desktop", "read")).await;
    let (own_key, anns) = here.anns(asked("Laptop", "read_write")).await;
    let ann_id = here.ann_id.clone();
    let mut helper = asked("Garden helper", "read");
    helper["vaults"] = only(&[&here.family]);
    let uri = keys_of(&ann_id);
    let made = make_at(&mut here.admin, &here.instance, FIRST_KEY, &uri, helper);
    let (helper_id, helper) = made.await;
    assert_eq!(last_entries(&here.data, 1)[0]["person"], "Ann");
    // It works as Ann, so the admin's own Vault is not there for it.
    assert_eq!(here.reads(&helper, &here.family).await, "ok");
    assert_eq!(here.reads(&helper, &here.diary).await, "vault_not_found");

    let listed = body(here.admin.ask("GET", "/api/v1/people", None).await).await;
    let text = listed.to_string();
    for secret in [&admins, &anns, &helper] {
        assert!(!text.contains(secret.as_str()), "{text}");
    }
    assert!(!text.contains("fingerprint"), "{text}");
    let everyone = people(&mut here.admin).await;
    let keys: Vec<_> = everyone
        .iter()
        .flat_map(|person| person["agent_keys"].as_array().expect("keys").clone())
        .map(|key| (key["name"].clone(), key["made_by"].clone()))
        .collect();
    let by_admin = json!(FIRST_ADMIN);
    assert_eq!(
        keys,
        [
            (json!("Desktop"), Value::Null),
            (json!("Laptop"), Value::Null),
            (json!("Garden helper"), by_admin.clone()),
        ]
    );

    // She hears of it, and of nothing she did on this device herself.
    let page = here.ann.page().await;
    let told = page["notices"].as_array().expect("notices");
    assert_eq!(told.len(), 1, "{page}");
    assert_eq!(told[0]["what"], "key_made");
    assert_eq!(told[0]["by"], by_admin);
    assert_eq!(told[0]["key"]["name"], "Garden helper");
    assert_eq!(told[0]["key"]["vaults"], only(&[&here.family]));

    // Somebody who is no admin sees no other person's keys and touches none.
    let hers = body(here.ann.ask("GET", "/api/v1/people", None).await).await;
    assert!(!hers.to_string().contains("Desktop"), "{hers}");
    let admin_id = own_id(&mut here.admin).await;
    let mut asking = asked("Mine", "read");
    asking["proof"] = json!(code_shown(SECOND_KEY, here.instance.now()));
    let made = came_to(&mut here.ann, "POST", &keys_of(&admin_id), Some(asking)).await;
    assert_eq!(made.0, 403, "{made:?}");
    let desktop = body(here.admin.ask("GET", "/api/v1/me", None).await).await;
    let desktop = desktop["agent_keys"][0]["id"].as_str().expect("id");
    let uri = format!("{}/{desktop}", keys_of(&admin_id));
    let cancelled = came_to(&mut here.ann, "DELETE", &uri, None).await;
    assert_eq!(cancelled.0, 403, "{cancelled:?}");
    let own_route = came_to(&mut here.ann, "DELETE", &key_at(desktop), None).await;
    assert_eq!(own_route, no(404, "agent_key_not_found"));

    for id in [own_key, helper_id] {
        let uri = format!("{}/{id}", keys_of(&ann_id));
        let cancelled = came_to(&mut here.admin, "DELETE", &uri, None).await;
        assert_eq!(cancelled, DONE);
    }
    let app = &here.instance.app;
    for key in [&anns, &helper] {
        assert_eq!(received(app, key).await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(received(app, &admins).await, StatusCode::OK);
    here.instance.stop().await;
}

#[tokio::test]
async fn proof_is_asked_for_whatever_gives_a_key_more_and_nothing_else() {
    let mut here = shared().await;
    let mut narrow = asked("Laptop", "read");
    narrow["vaults"] = only(&[&here.family]);
    let (id, _) = here.anns(narrow).await;
    here.instance.advance(16 * MINUTE);
    let needed = no(403, "proof_needed");

    let made = came_to(&mut here.ann, "POST", KEYS, Some(asked("Two", "read"))).await;
    assert_eq!(made, needed);
    for more in [
        json!({ "level": "read_write" }),
        json!({ "vaults": "every" }),
        json!({ "vaults": only(&[&here.family, &here.work]) }),
    ] {
        let changed = came_to(&mut here.ann, "PATCH", &key_at(&id), Some(more.clone())).await;
        assert_eq!(changed, needed, "{more}");
    }
    let end = |days: u32| {
        let end = here.instance.now() + days * DAY;
        json!({ "ends_at": crate::people::written_time(end) })
    };
    for same_or_less in [
        json!({ "name": "Old laptop" }),
        end(1),
        end(30),
        json!({ "ends_at": null }),
        json!({ "level": "read", "vaults": only(&[&here.family]) }),
    ] {
        let sent = Some(same_or_less.clone());
        let changed = came_to(&mut here.ann, "PATCH", &key_at(&id), sent).await;
        assert_eq!(changed, DONE, "{same_or_less}");
    }
    let page = here.ann.page().await;
    assert_eq!(page["agent_keys"][0]["name"], "Old laptop", "{page}");
    assert_eq!(page["agent_keys"][0]["ends_at"], Value::Null, "{page}");

    // A Vault she does not reach is not hers to pick.
    here.instance.next_code();
    let proof = code_shown(SECOND_KEY, here.instance.now());
    let more = json!({ "vaults": only(&[&here.diary]), "proof": proof });
    let changed = came_to(&mut here.ann, "PATCH", &key_at(&id), Some(more)).await;
    assert_eq!(changed, no(404, "vault_not_found"));
    for (unusable, code) in [
        (json!({ "name": "  " }), 422),
        (json!({ "vaults": only(&[]) }), 422),
        (json!({ "ends_at": "2020-01-01T00:00:00Z" }), 422),
    ] {
        let sent = Some(unusable.clone());
        let changed = came_to(&mut here.ann, "PATCH", &key_at(&id), sent).await;
        assert_eq!(changed.0, code, "{unusable}: {changed:?}");
    }
    let gone = came_to(&mut here.ann, "DELETE", &key_at(&id), None).await;
    assert_eq!(gone, DONE);
    here.instance.stop().await;
}

#[tokio::test]
async fn each_change_to_a_key_is_recorded_and_told_on_the_persons_other_devices() {
    let mut here = shared().await;
    let mut phone = Browser::at(&here.instance, "192.168.1.40", FIREFOX);
    here.instance.next_code();
    let signing_in = json!({
        "sign_in_name": "Ann",
        "password": super::own_page::NEW_PASSWORD,
        "authenticator_code": code_shown(SECOND_KEY, here.instance.now()),
        "keep_signed_in": true,
    });
    let signed_in = phone.ask("POST", "/api/v1/sign-in", Some(signing_in)).await;
    assert_eq!(signed_in.status(), StatusCode::OK);

    let (id, _) = here.anns(asked("Laptop", "read")).await;
    let changes = [
        json!({ "name": "Desktop" }),
        json!({ "level": "read_write" }),
    ];
    for change in changes {
        let changed = came_to(&mut here.ann, "PATCH", &key_at(&id), Some(change)).await;
        assert_eq!(changed, DONE);
    }
    let gone = came_to(&mut here.ann, "DELETE", &key_at(&id), None).await;
    assert_eq!(gone, DONE);

    let entries = last_entries(&here.data, 4);
    let short: Vec<_> = entries
        .iter()
        .map(|entry| {
            assert_eq!(entry["actor"], "Ann", "{entry}");
            assert_eq!(entry["key"]["key_id"], json!(id), "{entry}");
            let text = |value: &Value| value.as_str().unwrap_or("-").to_string();
            let said = [
                &entry["action"],
                &entry["key"]["name"],
                &entry["level"],
                &entry["new_name"],
                &entry["earlier_level"],
            ];
            said.map(text).join(" ")
        })
        .collect();
    assert_eq!(
        short,
        [
            "key_made Laptop read - -",
            "key_changed Laptop read Desktop -",
            "key_changed Desktop read_write - read",
            "key_cancelled Desktop read_write - -",
        ]
    );

    let told = async |browser: &mut Browser| -> Vec<String> {
        let page = browser.page().await;
        let notices = page["notices"].as_array().expect("notices").clone();
        let about_keys = notices.iter().filter(|notice| !notice["key"].is_null());
        about_keys
            .map(|notice| notice["what"].as_str().expect("what").to_string())
            .collect()
    };
    let on_phone = told(&mut phone).await;
    assert_eq!(on_phone, ["key_made", "key_changed", "key_cancelled"]);
    assert_eq!(told(&mut here.ann).await, Vec::<String>::new());
    here.instance.stop().await;
}

#[tokio::test]
async fn last_use_is_saved_at_most_once_a_minute() {
    let mut here = shared().await;
    let (_, key) = here.anns(asked("Laptop", "read")).await;
    let app = here.instance.app.clone();
    assert_eq!(
        here.ann.page().await["agent_keys"][0]["last_used_at"],
        Value::Null
    );
    let used = async |here: &mut Shared| {
        assert_eq!(received(&app, &key).await, StatusCode::OK);
        let page = here.ann.page().await;
        let shown = page["agent_keys"][0]["last_used_at"].clone();
        shown.as_str().expect("used").to_string()
    };
    let saved = async |here: &Shared, moment: &str| {
        for _ in 0..200 {
            if here.on_file().contains(moment) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    };
    let first = used(&mut here).await;
    assert!(saved(&here, &first).await);

    here.instance.advance(MINUTE / 2);
    let second = used(&mut here).await;
    assert_ne!(first, second);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(here.on_file().contains(&first), "too early to write again");

    here.instance.advance(MINUTE / 2);
    let third = used(&mut here).await;
    assert!(saved(&here, &third).await);
    here.instance.stop().await;
}

#[tokio::test]
async fn keys_outlast_a_restart_and_damaged_people_files_let_no_agent_in() {
    let mut here = shared().await;
    let (_, key) = here.anns(asked("Laptop", "read")).await;
    let Shared { data, instance, .. } = here;
    instance.stop().await;
    let on = [(CONNECT, "true")];
    let start = async || {
        let started = TestInstance::start_indexed(data.path(), &on, &stopped_clock()).await;
        started.expect("start")
    };
    let instance = start().await;
    assert_eq!(received(&instance.app, &key).await, StatusCode::OK);
    instance.stop().await;

    std::fs::write(state_file(&data, "agent-keys.json"), b"{").expect("damage");
    let instance = start().await;
    let refused = received(&instance.app, &key).await;
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    instance.stop().await;
    let left = std::fs::read(state_file(&data, "agent-keys.json")).expect("the keys");
    assert_eq!(left, b"{", "never written over");
}

/// What a crash between two writes leaves: a key that would do more stays as it
/// was while its person is not told, and one that ends is gone already.
#[tokio::test]
async fn a_change_that_is_cut_short_gives_no_key_more() {
    let mut here = shared().await;
    here.anns(asked("Laptop", "read")).await;
    let ann = here.ann_id.clone();
    let data = here.data;
    here.instance.stop().await;
    let state_dir = data.path().join("state");
    let Loaded::Usable(before) = files::load(&state_dir) else {
        panic!("usable");
    };
    let people_file = state_file(&data, "people.json");
    std::fs::remove_file(&people_file).expect("remove");
    std::fs::create_dir_all(people_file.join("in the way")).expect("folder");
    let on_file = || std::fs::read_to_string(state_file(&data, "agent-keys.json")).expect("keys");
    let told =
        |after: &mut Records| after.person_mut(&ann).expect("ann").sign_in_name = "anna".into();

    let mut raised = before.clone();
    raised.keys[0].level = Level::ReadWrite.into();
    told(&mut raised);
    save_change(&state_dir, &before, &raised).expect_err("cut");
    assert!(!on_file().contains("read_write"), "{}", on_file());

    let mut ended = before.clone();
    ended.keys.clear();
    told(&mut ended);
    save_change(&state_dir, &before, &ended).expect_err("cut");
    assert!(!on_file().contains("Laptop"), "{}", on_file());
}
