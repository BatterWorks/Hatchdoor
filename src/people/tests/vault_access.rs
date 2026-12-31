//! Who reaches which Vault, through the assembled router of an instance over a
//! temporary state folder.

use super::managing::{joined, last_entries, own_id, removal, role};
use super::own_page::{Browser, FIREFOX, made};
use super::*;
use crate::vault_registry::{
    NewVaultDefinition, VaultCommitIdentity, VaultRegistryStore, VaultSource,
};

/// The shared MCP token of an instance started [`WITH_AGENTS`].
const AGENT: &str = "the-shared-token";
const WITH_AGENTS: [(&str, &str); 3] = [
    ("HATCHDOOR_MCP_ENABLED", "true"),
    ("HATCHDOOR_MCP_WRITE_ENABLED", "true"),
    ("HATCHDOOR_MCP_BEARER_TOKEN", AGENT),
];
use crate::server::test_instance::mcp_tool_call;

/// A data folder whose registry lists a Vault for each of `names`, holding one
/// note, "Home".
pub(super) fn with_vaults(names: &[&str]) -> (TempDir, Vec<String>) {
    let data = data_folder();
    let registry = VaultRegistryStore::new(state_file(&data, "vaults.json"));
    let mut ids: Vec<String> = Vec::new();
    for (revision, name) in names.iter().enumerate() {
        let folder = data.path().join("vault").join(name.to_lowercase());
        std::fs::create_dir_all(&folder).expect("Vault folder");
        std::fs::write(
            folder.join("Home.md"),
            format!("# Home\n\nThe porridge of {name}.\n"),
        )
        .expect("note");
        let listed = registry
            .add(
                revision as u64,
                NewVaultDefinition {
                    name: name.to_string(),
                    enabled: true,
                    source: VaultSource::Local { path: folder },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: Some("old".to_string()),
                    commit_identity: Some(VaultCommitIdentity {
                        name: "Family notes".to_string(),
                        email: "notes@example.com".to_string(),
                    }),
                },
            )
            .expect("register the Vault");
        let added = listed
            .vault_ids()
            .map(|id| id.to_string())
            .find(|id| !ids.contains(id))
            .expect("the new Vault");
        ids.push(added);
    }
    (data, ids)
}

/// The first admin's browser on an instance over `data`.
pub(super) async fn set_up(data: &TempDir) -> (TestInstance, Browser) {
    set_up_with(data, &[]).await
}

async fn set_up_with(data: &TempDir, settings: &[(&str, &str)]) -> (TestInstance, Browser) {
    let instance = TestInstance::start_indexed(data.path(), settings, &stopped_clock())
        .await
        .expect("start");
    let cookie = instance.set_up(data.path()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("name and value");
    admin.cookies.push((name.to_string(), value.to_string()));
    (instance, admin)
}

pub(super) async fn listing(browser: &mut Browser) -> Value {
    let answer = browser.ask("GET", "/api/v1/vaults", None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    body(answer).await
}

pub(super) fn names(vaults: &Value) -> Vec<&str> {
    vaults
        .as_array()
        .map(|vaults| {
            vaults
                .iter()
                .map(|vault| vault["name"].as_str().expect("name"))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn the_first_admin_owns_the_vaults_already_listed_and_nobody_else_sees_them() {
    let (data, _) = with_vaults(&["Family", "Work"]);
    let (instance, mut admin) = set_up(&data).await;
    let listed = listing(&mut admin).await;
    let mut seen = names(&listed["vaults"]);
    seen.sort_unstable();
    assert_eq!(seen, ["Family", "Work"]);
    for vault in listed["vaults"].as_array().expect("vaults") {
        assert_eq!(vault["access"]["level"], "owner", "{vault}");
        assert_eq!(vault["access"]["owner"]["sign_in_name"], FIRST_ADMIN);
    }

    let (_, mut ann) = joined(&instance, &mut admin, "Ann").await;
    let hers = listing(&mut ann).await;
    assert_eq!(names(&hers["vaults"]), Vec::<&str>::new());
    assert!(!hers.to_string().contains("Family"), "{hers}");
    instance.stop().await;
}

fn access(vault: &str, person: &str) -> String {
    format!("/api/v1/vaults/{vault}/access/{person}")
}

pub(super) async fn share(
    browser: &mut Browser,
    vault: &str,
    person: &str,
    level: &str,
) -> StatusCode {
    let sent = json!({ "level": level });
    let uri = access(vault, person);
    browser.ask("PUT", &uri, Some(sent)).await.status()
}

pub(super) async fn stop_sharing(browser: &mut Browser, vault: &str, person: &str) -> StatusCode {
    let uri = access(vault, person);
    browser.ask("DELETE", &uri, None).await.status()
}

/// The status and, for a refusal, its code.
pub(super) async fn came_to(
    browser: &mut Browser,
    method: &str,
    uri: &str,
    sent: Option<Value>,
) -> (u16, String) {
    let answer = browser.ask(method, uri, sent).await;
    let status = answer.status();
    if status.is_success() {
        return (status.as_u16(), String::new());
    }
    let code = body(answer).await["code"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (status.as_u16(), code)
}

/// The five people of ADR-59's table, on a server that lists one Vault,
/// "Family".
struct Household {
    data: TempDir,
    instance: TestInstance,
    vault: String,
    /// No admin any more, so what they may do comes from owning the Vault.
    owner: Browser,
    owner_id: String,
    /// An admin nobody shared the Vault with.
    admin: Browser,
    admin_id: String,
    writer: Browser,
    writer_id: String,
    reader: Browser,
    reader_id: String,
    stranger: Browser,
}

async fn household() -> Household {
    let (data, ids) = with_vaults(&["Family"]);
    let vault = ids[0].clone();
    let (instance, mut owner) = set_up(&data).await;
    let owner_id = own_id(&mut owner).await;
    let (admin_id, admin) = joined(&instance, &mut owner, "Bo").await;
    let (writer_id, writer) = joined(&instance, &mut owner, "Wim").await;
    let (reader_id, reader) = joined(&instance, &mut owner, "Rita").await;
    let (_, stranger) = joined(&instance, &mut owner, "Sam").await;
    for (person, level) in [(&writer_id, "read_write"), (&reader_id, "read")] {
        let shared = share(&mut owner, &vault, person, level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    owner.prove(&instance).await;
    for (person, admin) in [(&admin_id, true), (&owner_id, false)] {
        let role = role(person);
        let changed = owner.change("PUT", &role, json!({ "admin": admin })).await;
        assert_eq!(changed, made());
    }
    Household {
        data,
        instance,
        vault,
        owner,
        owner_id,
        admin,
        admin_id,
        writer,
        writer_id,
        reader,
        reader_id,
        stranger,
    }
}

impl Household {
    /// Give the Vault this name, on the folder it is on.
    fn renaming(&self, name: &str) -> Value {
        json!({
            "expected_registry_revision": self.list_revision(),
            "name": name,
            "source": { "type": "local" },
        })
    }

    fn list_revision(&self) -> u64 {
        let file = std::fs::read(state_file(&self.data, "vaults.json")).expect("the Vault list");
        let listed: Value = serde_json::from_slice(&file).expect("json");
        listed["revision"].as_u64().expect("revision")
    }
}

/// What the table says of a person and a row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Says {
    /// They get through to the operation, whatever it then finds.
    Yes,
    /// They have a level on the Vault, and it is too low.
    TooLow,
    /// For them there is no such Vault.
    NoVault,
}

#[track_caller]
fn holds((status, code): &(u16, String), says: Says, what: &str) {
    let refused = match says {
        Says::Yes => {
            assert!(![403, 404].contains(status), "{what}: {status} {code}");
            return;
        }
        Says::TooLow => (403, "vault_access_too_low"),
        Says::NoVault => (404, "vault_not_found"),
    };
    assert_eq!((*status, code.as_str()), refused, "{what}");
}

#[tokio::test]
async fn each_row_of_the_access_table_holds_for_each_person() {
    use Says::*;
    let mut here = household().await;
    let vault = here.vault.clone();
    let at = |rest: &str| format!("/api/v1/vaults/{vault}{rest}");

    for read in [
        "/tree",
        "/stats",
        "/graph",
        "/recent",
        "/notes/home",
        "/notes/home/links",
        "/notes/home/saved-queries",
        "/notes/home/download",
        "/resolve?target=Home",
        "/stats/detail",
        "/write-capabilities",
        "/search?q=porridge&mode=keyword",
    ] {
        for (browser, says) in [
            (&mut here.owner, Yes),
            (&mut here.writer, Yes),
            (&mut here.reader, Yes),
            (&mut here.admin, NoVault),
            (&mut here.stranger, NoVault),
        ] {
            let came = came_to(browser, "GET", &at(read), None).await;
            holds(&came, says, read);
            assert!(says != Yes || came.0 == 200, "{read}: {came:?}");
        }
    }

    for (browser, name, says) in [
        (&mut here.owner, "one", Yes),
        (&mut here.writer, "two", Yes),
        (&mut here.reader, "three", TooLow),
        (&mut here.admin, "four", NoVault),
        (&mut here.stranger, "five", NoVault),
    ] {
        let path = format!("{name}.md");
        let note = json!({ "relative_path": path, "content": "# New" });
        let came = came_to(browser, "POST", &at("/notes"), Some(note)).await;
        holds(&came, says, name);
        let written = here.data.path().join("vault/family").join(path);
        assert_eq!(written.exists(), says == Yes, "{name}");
        let index = "/refresh";
        for action in [index, "/sync", "/retry"] {
            let came = came_to(browser, "POST", &at(action), None).await;
            holds(&came, says, &format!("{name} {action}"));
        }
        let can = browser.ask("GET", &at("/write-capabilities"), None).await;
        if can.status() == StatusCode::OK {
            assert_eq!(body(can).await["enabled"], says == Yes, "{name}");
        }
    }

    // Each other way to change something is refused to a reader before the
    // server looks at what they sent. The note is as it was.
    let hash = "0".repeat(64);
    for (method, rest, sent) in [
        ("PUT", "/notes/home", json!({ "content": "# Changed" })),
        ("DELETE", "/notes/home", json!({})),
        ("PATCH", "/notes/home/rename", json!({ "new_title": "New" })),
        (
            "PATCH",
            "/notes/home/move",
            json!({ "target_folder": "Elsewhere" }),
        ),
        (
            "PATCH",
            "/notes/home/move-rename",
            json!({ "target_relative_path": "Elsewhere/New.md" }),
        ),
        ("PATCH", "/notes/home/archive", json!({})),
        (
            "POST",
            "/undo-delete",
            json!({ "trashed_path": ".trash/New.md" }),
        ),
    ] {
        let mut sent = sent;
        if rest != "/undo-delete" {
            sent["expected_content_hash"] = json!(hash);
        }
        let came = came_to(&mut here.reader, method, &at(rest), Some(sent.clone())).await;
        holds(&came, TooLow, rest);
        let came = came_to(&mut here.writer, method, &at(rest), Some(sent)).await;
        assert_ne!(came.1, "vault_access_too_low", "{rest}");
    }
    for (browser, says) in [
        (&mut here.owner, Yes),
        (&mut here.writer, Yes),
        (&mut here.reader, TooLow),
        (&mut here.admin, NoVault),
        (&mut here.stranger, NoVault),
    ] {
        let sent = browser.attach(&at("/attachments"), "scan.png").await;
        let status = sent.status().as_u16();
        let code = match status {
            200..300 => String::new(),
            _ => body(sent).await["code"].as_str().expect("code").to_string(),
        };
        holds(&(status, code), says, "attachments");
        let scan = here.data.path().join("vault/family/scan.png");
        assert_eq!(scan.exists(), says == Yes, "attachments");
        if says == Yes {
            let came = came_to(browser, "GET", &at("/assets/scan.png"), None).await;
            assert_eq!(came.0, 200, "{came:?}");
            std::fs::remove_file(scan).expect("the attachment");
        }
    }

    for says in [
        ("owner", Yes),
        ("admin", Yes),
        ("writer", TooLow),
        ("reader", TooLow),
        ("stranger", NoVault),
    ] {
        let (who, says) = says;
        let renaming = here.renaming(who);
        let reader = access(&vault, &here.reader_id);
        let revision = here.list_revision();
        let turn_off = at(&format!("/disable?expected_registry_revision={revision}"));
        let browser = match who {
            "owner" => &mut here.owner,
            "admin" => &mut here.admin,
            "writer" => &mut here.writer,
            "reader" => &mut here.reader,
            _ => &mut here.stranger,
        };
        let level = json!({ "level": "read" });
        holds(
            &came_to(browser, "PUT", &reader, Some(level)).await,
            says,
            who,
        );
        holds(
            &came_to(browser, "POST", &at("/recovery-branch"), None).await,
            says,
            who,
        );
        holds(
            &came_to(browser, "PATCH", &at(""), Some(renaming)).await,
            says,
            who,
        );
        // The rename moved the list on, so nobody turns the Vault off with
        // this one. Whoever may, hears that.
        let came = came_to(browser, "POST", &turn_off, None).await;
        holds(&came, says, who);
        let removed = turn_off.replace("/disable", "");
        holds(&came_to(browser, "DELETE", &removed, None).await, says, who);
        let named = match says {
            Yes => who,
            _ => "admin",
        };
        let seen = listing(&mut here.owner).await;
        assert_eq!(names(&seen["vaults"]), [named], "after the {who}");
    }

    // The folders of the server are for an admin.
    let elsewhere = here.data.path().join("vault");
    let mut moving = here.renaming("Family");
    moving["source"]["path"] = json!(elsewhere);
    moving["confirm_identity_change"] = json!(true);
    let came = came_to(&mut here.owner, "PATCH", &at(""), Some(moving)).await;
    assert_eq!(came, (403, "vault_folder_needs_admin".to_string()));
    let connecting = json!({
        "expected_registry_revision": here.list_revision(),
        "name": "Mine",
        "source": { "type": "local", "path": elsewhere },
    });
    let came = came_to(&mut here.owner, "POST", "/api/v1/vaults", Some(connecting)).await;
    assert_eq!(came, (403, "vault_folder_needs_admin".to_string()));
    here.instance.stop().await;
}

/// Every address of the web API that names a Vault, taken from the router, so
/// that one added later is in here too.
#[tokio::test]
async fn a_vault_out_of_reach_is_answered_like_one_that_does_not_exist() {
    const NONE: &str = "00000000-0000-4000-8000-000000000000";
    let mut here = household().await;
    let source = include_str!("../../server.rs");
    let router = &source[source.find("pub fn build_router(").expect("the router")..];
    let router = &router[..router.find("\n}\n").expect("its end")];
    let routes: Vec<&str> = router
        .split('"')
        .filter(|text| text.starts_with("/api/") && text.contains("{vault_id}"))
        // Its signature is the credential, not who asks.
        .filter(|text| !text.contains("/transfers/"))
        .collect();
    assert!(routes.len() > 25, "{routes:?}");

    // One body that satisfies every route, for those that refuse no key.
    let hash = "0".repeat(64);
    let every_key = json!({
        "relative_path": "New.md",
        "content": "# New",
        "expected_content_hash": hash,
        "new_title": "New",
        "target_folder": "Elsewhere",
        "target_relative_path": "Elsewhere/New.md",
        "trashed_path": ".trash/New.md",
        "targets": ["Home"],
        "level": "read",
    });
    let mut reached = 0;
    for route in routes {
        let at = |vault: &str| {
            let uri = route
                .replace("{vault_id}", vault)
                .replace("{slug}", "home")
                .replace("{person_id}", &here.reader_id)
                .replace("{*path}", "Home.md");
            format!("{uri}?expected_registry_revision=1&target=Home&q=porridge")
        };
        let (theirs, none) = (at(&here.vault), at(NONE));
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            for sent in [None, Some(every_key.clone()), Some(here.renaming("Taken"))] {
                let real = here.stranger.ask(method, &theirs, sent.clone()).await;
                let made_up = here.stranger.ask(method, &none, sent).await;
                assert_eq!(real.status(), made_up.status(), "{method} {route}");
                if real.status() == StatusCode::NOT_FOUND {
                    reached += 1;
                }
                let said = async |answer: Response| {
                    let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
                        .await
                        .expect("body");
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                let said_of_real = said(real).await.replace(&here.vault, NONE);
                assert_eq!(said_of_real, said(made_up).await, "{method} {route}");
            }
        }
    }
    assert!(reached > 30, "only {reached} answers were about the Vault");
    let form = |vault: &str| format!("/api/v1/vaults/{vault}/attachments");
    let real = here.stranger.attach(&form(&here.vault), "scan.png").await;
    let made_up = here.stranger.attach(&form(NONE), "scan.png").await;
    assert_eq!(real.status(), StatusCode::NOT_FOUND);
    assert_eq!(made_up.status(), StatusCode::NOT_FOUND);
    let real = body(real).await.to_string().replace(&here.vault, NONE);
    assert_eq!(real, body(made_up).await.to_string());

    let everything = listing(&mut here.stranger).await.to_string();
    assert!(!everything.contains(&here.vault), "{everything}");
    for read in ["tree", "stats", "graph", "recent", "search?q=porridge"] {
        let uri = format!("/api/v1/vaults/all/{read}");
        let answer = body(here.stranger.ask("GET", &uri, None).await)
            .await
            .to_string();
        assert!(!answer.contains(&here.vault), "{read}: {answer}");
        assert!(!answer.contains("amily"), "{read}: {answer}");
    }
    here.instance.stop().await;
}

#[tokio::test]
async fn ending_a_grant_counts_from_the_next_request() {
    let mut here = household().await;
    let note = format!("/api/v1/vaults/{}/notes/home", here.vault);
    let gone = (404, "vault_not_found".to_string());

    assert_eq!(came_to(&mut here.reader, "GET", &note, None).await.0, 200);
    let ended = stop_sharing(&mut here.owner, &here.vault, &here.reader_id).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(came_to(&mut here.reader, "GET", &note, None).await, gone);
    assert!(here.reader.is_in().await, "still signed in");

    // Leaving is the same, by the person who holds the grant.
    let left = stop_sharing(&mut here.writer, &here.vault, &here.writer_id).await;
    assert_eq!(left, StatusCode::NO_CONTENT);
    assert_eq!(came_to(&mut here.writer, "GET", &note, None).await, gone);
    assert_eq!(
        last_entries(&here.data, 2),
        [
            json!({
                "action": "vault_sharing_stopped",
                "actor": FIRST_ADMIN,
                "person": "Rita",
                "vault": { "vault_id": here.vault, "name": "Family" },
                "earlier_level": "read",
            }),
            json!({
                "action": "vault_left",
                "actor": "Wim",
                "vault": { "vault_id": here.vault, "name": "Family" },
                "earlier_level": "read_write",
            }),
        ]
    );
    here.instance.stop().await;
}

#[tokio::test]
async fn a_person_who_is_removed_loses_every_grant_and_their_own_vault_has_no_owner() {
    let mut here = household().await;
    here.owner.prove(&here.instance).await;
    let bye = removal(&here.reader_id);
    assert_eq!(here.admin.change("POST", &bye, json!({})).await, made());
    let on_file = |here: &Household| -> Value {
        let file = std::fs::read(state_file(&here.data, "vault-access.json")).expect("the file");
        serde_json::from_slice(&file).expect("json")
    };
    assert!(!on_file(&here).to_string().contains(&here.reader_id));
    let entries = last_entries(&here.data, 2);
    assert_eq!(entries[0]["action"], "person_removed");
    assert_eq!(
        entries[1],
        json!({
            "action": "vault_sharing_stopped",
            "actor": "Bo",
            "person": "Rita",
            "vault": { "vault_id": here.vault, "name": "Family" },
            "earlier_level": "read",
        })
    );

    let bye = removal(&here.owner_id);
    assert_eq!(here.admin.change("POST", &bye, json!({})).await, made());
    let seen = listing(&mut here.admin).await;
    let family = &seen["unreadable_vaults"][0];
    assert_eq!(family["name"], "Family");
    assert_eq!(family["access"]["owner"], Value::Null);
    let shared = &family["access"]["shared_with"];
    assert_eq!(shared.as_array().expect("grants").len(), 1, "{shared}");
    here.instance.stop().await;
}

#[tokio::test]
async fn an_admin_gives_themselves_access_in_a_step_that_shows() {
    let mut here = household().await;
    let found = async |browser: &mut Browser| {
        let uri = "/api/v1/vaults/all/search?q=porridge";
        let answer = body(browser.ask("GET", uri, None).await).await.to_string();
        let tree = browser.ask("GET", "/api/v1/vaults/all/tree", None).await;
        let tree = body(tree).await.to_string();
        (answer.contains(&here.vault), tree.contains(&here.vault))
    };
    assert_eq!(found(&mut here.owner).await, (true, true));
    assert_eq!(found(&mut here.admin).await, (false, false));
    let seen = listing(&mut here.admin).await;
    assert_eq!(names(&seen["vaults"]), Vec::<&str>::new());
    assert_eq!(names(&seen["unreadable_vaults"]), ["Family"]);
    assert_eq!(seen["unreadable_vaults"][0]["access"]["level"], Value::Null);

    let given = share(&mut here.admin, &here.vault, &here.admin_id, "read").await;
    assert_eq!(given, StatusCode::NO_CONTENT);
    assert_eq!(found(&mut here.admin).await, (true, true));
    let seen = listing(&mut here.owner).await;
    let shared = seen["vaults"][0]["access"]["shared_with"].clone();
    let people: Vec<&Value> = shared
        .as_array()
        .expect("grants")
        .iter()
        .map(|grant| &grant["sign_in_name"])
        .collect();
    assert_eq!(people, ["Wim", "Rita", "Bo"]);
    assert_eq!(
        last_entries(&here.data, 1),
        [json!({
            "action": "vault_shared",
            "actor": "Bo",
            "person": "Bo",
            "vault": { "vault_id": here.vault, "name": "Family" },
            "level": "read",
        })]
    );
    here.instance.stop().await;
}

#[tokio::test]
async fn nobody_takes_the_owner_out_and_a_change_of_level_is_on_record() {
    let mut here = household().await;
    let owner = access(&here.vault, &here.owner_id);
    let owns = (409, "owns_the_vault".to_string());
    for browser in [&mut here.owner, &mut here.admin] {
        assert_eq!(came_to(browser, "DELETE", &owner, None).await, owns);
        let lower = json!({ "level": "read" });
        assert_eq!(came_to(browser, "PUT", &owner, Some(lower)).await, owns);
    }
    // Someone it is shared with ends nobody's access but their own.
    let too_low = (403, "vault_access_too_low".to_string());
    for person in [&here.owner_id, &here.reader_id] {
        let uri = access(&here.vault, person);
        assert_eq!(
            came_to(&mut here.writer, "DELETE", &uri, None).await,
            too_low
        );
    }

    let before = activity(&here.data).len();
    for level in ["read_write", "read_write"] {
        let changed = share(&mut here.owner, &here.vault, &here.reader_id, level).await;
        assert_eq!(changed, StatusCode::NO_CONTENT);
    }
    assert_eq!(
        activity(&here.data).len(),
        before + 1,
        "the second changed nothing"
    );
    assert_eq!(
        last_entries(&here.data, 1),
        [json!({
            "action": "vault_access_changed",
            "actor": FIRST_ADMIN,
            "person": "Rita",
            "vault": { "vault_id": here.vault, "name": "Family" },
            "level": "read_write",
            "earlier_level": "read",
        })]
    );
    let nobody = access(&here.vault, "nobody");
    let level = json!({ "level": "read" });
    let came = came_to(&mut here.owner, "PUT", &nobody, Some(level)).await;
    assert_eq!(came, (404, "person_not_found".to_string()));
    let came = came_to(&mut here.owner, "DELETE", &nobody, None).await;
    assert_eq!(came, (404, "vault_not_shared".to_string()));
    here.instance.stop().await;
}

#[tokio::test]
async fn who_is_no_admin_gets_no_setting_of_the_instance() {
    let mut here = household().await;
    for (method, uri) in [
        ("GET", "/api/settings"),
        ("PATCH", "/api/settings"),
        ("POST", "/api/settings/mcp-token/generate"),
        ("POST", "/api/model/accept-gemma"),
        ("POST", "/api/model/decline-gemma"),
        ("POST", "/api/model/retry"),
        ("GET", "/api/v1/folders"),
        ("POST", "/api/v1/folders"),
    ] {
        for browser in [&mut here.owner, &mut here.writer, &mut here.stranger] {
            let sent = (method == "PATCH").then(|| json!({ "updates": {} }));
            let came = came_to(browser, method, uri, sent).await;
            assert_eq!(came, (403, "not_an_admin".to_string()), "{method} {uri}");
        }
    }
    assert_eq!(
        came_to(&mut here.admin, "GET", "/api/settings", None)
            .await
            .0,
        200
    );
    let model = "/api/startup-status";
    assert_eq!(came_to(&mut here.stranger, "GET", model, None).await.0, 200);

    // What somebody else set on a Vault is not a reader's either.
    let seen = listing(&mut here.reader).await;
    let family = &seen["vaults"][0];
    for hidden in ["source", "commit_identity", "archive_folder"] {
        assert!(
            family.get(hidden).is_none_or(Value::is_null),
            "{hidden}: {family}"
        );
    }
    for hidden in ["notes@example.com", "old"] {
        assert!(!seen.to_string().contains(hidden), "{hidden}: {seen}");
        let managed = listing(&mut here.owner).await.to_string();
        assert!(managed.contains(hidden), "{hidden}: {managed}");
    }
    // Where it is on the server only an admin hears.
    for browser in [&mut here.reader, &mut here.owner] {
        let seen = listing(browser).await.to_string();
        assert!(!seen.contains("vault/family"), "{seen}");
    }
    let managed = listing(&mut here.admin).await.to_string();
    assert!(managed.contains("vault/family"), "{managed}");
    assert_eq!(family["capabilities"]["mutate"], false);
    here.instance.stop().await;
}

/// The events a browser has been sent and not read yet.
struct Listening(axum::body::BodyDataStream);

impl Listening {
    async fn from(browser: &mut Browser) -> Self {
        let answer = browser.ask("GET", "/api/v1/vaults/events", None).await;
        assert_eq!(answer.status(), StatusCode::OK);
        Self(answer.into_body().into_data_stream())
    }

    /// The next event's Vaults, or `None` when none comes.
    async fn next(&mut self) -> Option<Vec<String>> {
        use tokio_stream::StreamExt;
        let next = tokio::time::timeout(Duration::from_millis(400), self.0.next());
        let sent = next.await.ok()?.expect("the stream ended").expect("event");
        let sent = String::from_utf8_lossy(&sent).into_owned();
        let data = sent.lines().find_map(|line| line.strip_prefix("data:"))?;
        let event: Value = serde_json::from_str(data.trim()).expect("json");
        let ids = event["vault_ids"].as_array().expect("vault_ids").iter();
        Some(ids.map(|id| id.as_str().expect("id").to_string()).collect())
    }
}

#[tokio::test]
async fn the_event_stream_says_nothing_of_a_vault_out_of_reach() {
    let mut here = household().await;
    let mut reader = Listening::from(&mut here.reader).await;
    let mut stranger = Listening::from(&mut here.stranger).await;
    let first = stranger
        .next()
        .await
        .expect("the event every stream opens with");
    assert_eq!(first, Vec::<String>::new());
    assert!(reader.next().await.is_some());

    // A change to the Vault reaches who it is shared with.
    let renaming = here.renaming("Household");
    let uri = format!("/api/v1/vaults/{}", here.vault);
    let came = came_to(&mut here.owner, "PATCH", &uri, Some(renaming)).await;
    assert_eq!(came.0, 200, "{came:?}");
    assert_eq!(reader.next().await, Some(vec![here.vault.clone()]));
    while reader.next().await.is_some() {}
    assert_eq!(stranger.next().await, None);

    // So does losing it, once.
    let ended = stop_sharing(&mut here.owner, &here.vault, &here.reader_id).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(reader.next().await, Some(vec![here.vault.clone()]));
    let renaming = here.renaming("Family");
    came_to(&mut here.owner, "PATCH", &uri, Some(renaming)).await;
    assert_eq!(reader.next().await, None);
    assert_eq!(stranger.next().await, None);
    here.instance.stop().await;
}

#[tokio::test]
async fn whoever_connects_a_folder_owns_the_vault_and_disconnecting_ends_its_grants() {
    let mut here = household().await;
    let folder = here.data.path().join("vault/bikes");
    std::fs::create_dir_all(&folder).expect("folder");
    let connecting = json!({
        "expected_registry_revision": here.list_revision(),
        "name": "Bikes",
        "source": { "type": "local", "path": folder },
    });
    let connected = here
        .admin
        .ask("POST", "/api/v1/vaults", Some(connecting))
        .await;
    let connected = body(connected).await;
    assert_eq!(
        connected["vault"]["access"]["level"], "owner",
        "{connected}"
    );
    let bikes = connected["vault"]["vault_id"]
        .as_str()
        .expect("id")
        .to_string();
    let shared = share(&mut here.admin, &bikes, &here.reader_id, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    assert_eq!(names(&listing(&mut here.owner).await["vaults"]), ["Family"]);

    let uri = format!(
        "/api/v1/vaults/{bikes}?expected_registry_revision={}",
        here.list_revision()
    );
    assert_eq!(came_to(&mut here.admin, "DELETE", &uri, None).await.0, 200);
    let last = &last_entries(&here.data, 1)[0];
    assert_eq!(last["action"], "vault_sharing_stopped");
    assert_eq!(last["vault"]["name"], "Bikes");
    here.instance.stop().await;
}

#[tokio::test]
async fn a_vault_an_agent_connects_is_the_first_admins() {
    let (data, _) = with_vaults(&["Family"]);
    let (instance, mut admin) = set_up_with(&data, &WITH_AGENTS).await;
    let folder = data.path().join("vault/bikes");
    std::fs::create_dir_all(&folder).expect("folder");
    let connecting = json!({
        "expected_registry_revision": 1,
        "name": "Bikes",
        "source": { "type": "local", "path": folder },
    });
    mcp_tool_call(&instance.app, AGENT, "create_vault", connecting).await;

    let listed = listing(&mut admin).await;
    let bikes = names(&listed["vaults"])
        .iter()
        .position(|name| *name == "Bikes")
        .expect("listed");
    assert_eq!(listed["vaults"][bikes]["access"]["level"], "owner");
    instance.stop().await;
}

/// People could sign in before a Vault had an owner, on a nightly of 3.0.
#[tokio::test]
async fn an_instance_with_people_and_no_owners_yet_gives_the_first_admin_every_vault() {
    let (data, _) = with_vaults(&["Family", "Work"]);
    let (instance, mut admin) = set_up(&data).await;
    joined(&instance, &mut admin, "Ann").await;
    instance.stop().await;
    std::fs::remove_file(state_file(&data, "vault-access.json")).expect("the owners");
    let marks = state_file(&data, "instance.json");
    let mut before: Value =
        serde_json::from_slice(&std::fs::read(&marks).expect("instance.json")).expect("json");
    let people = before["people"]
        .as_object_mut()
        .expect("the people's marks");
    people.remove("vault_access").expect("the mark");
    std::fs::write(&marks, before.to_string()).expect("instance.json");

    let instance = TestInstance::start_indexed(data.path(), &[], &stopped_clock())
        .await
        .expect("start");
    admin.moves_to(&instance);
    let listed = listing(&mut admin).await;
    assert_eq!(names(&listed["vaults"]).len(), 2, "{listed}");
    for vault in listed["vaults"].as_array().expect("vaults") {
        assert_eq!(vault["access"]["level"], "owner", "{vault}");
    }
    instance.stop().await;
}

/// The shared token names no person, so agents go on as they did.
#[tokio::test]
async fn damaged_people_files_change_nothing_for_an_agent() {
    let (data, ids) = with_vaults(&["Family"]);
    let (instance, _) = set_up_with(&data, &WITH_AGENTS).await;
    instance.stop().await;
    std::fs::write(state_file(&data, "vault-access.json"), b"{").expect("damage");

    let instance = TestInstance::start_indexed(data.path(), &WITH_AGENTS, &stopped_clock())
        .await
        .expect("start");
    let note = json!({ "vault_id": ids[0], "slug": "home" });
    let read = mcp_tool_call(&instance.app, AGENT, "get_note", note).await;
    assert!(read.to_string().contains("porridge of Family"), "{read}");
    instance.stop().await;
}
