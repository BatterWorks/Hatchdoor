//! Who did what: the lines in a Vault's commits and the activity record
//! (ADR-62), through the assembled router of an instance over a temporary state
//! folder.

use super::agent_keys::{DAY, *};
use super::getting_back_in::{cancelling, losing_the_app, reset_link};
use super::manage_and_admin_keys::{renamed, vault_in_the_list};
use super::managing::{finish, invite, name_of, own_id, removal};
use super::own_page::{Browser, FIREFOX, NEW_PASSWORD, SECOND_KEY};
use super::own_vaults::{add_by_name, adding, id_of, list_revision, vault_uri};
use super::service_change::{DISCONNECT, account_of};
use super::service_without_a_password::lottes;
use super::sign_in_service::{CONNECT as CONNECT_SERVICE, UNTIE, form, named, ties};
use super::stand_in_service::{AccountThere, StandIn};
use super::vault_access::{came_to, share, stop_sharing};
use super::*;
use crate::people::{Circle, code_shown};
use crate::vault_runtime::{VaultGitStatus, VaultRuntimeError};

/// How long a write may wait for its commit, which comes a few seconds after
/// the writing stops.
const A_COMMIT: Duration = Duration::from_secs(60);

/// What Hatchdoor 2.x wrote.
const FROM_2X: &str = "hatchdoor: update \"Plan\" (1 file)\n\n- Tightened the opening\n\n\
     Hatchdoor-Origin: mcp/claude-code\nHatchdoor-Origin: web";

/// Keep the history of "Family" in Git, on this server alone, as its owner sets
/// it on the Vault's page.
async fn keep_local_history(here: &mut Shared) {
    let folder = here.data.path().join("vault/family");
    let repository = git2::Repository::init(&folder).expect("repository");
    let mut index = repository.index().expect("index");
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .expect("stage the notes");
    index.write().expect("write the index");
    let tree = index.write_tree().expect("tree");
    let tree = repository.find_tree(tree).expect("tree");
    let who = git2::Signature::now("Somebody", "somebody@example.com").expect("signature");
    repository
        .commit(Some("HEAD"), &who, &who, FROM_2X, &tree, &[])
        .expect("first commit");
    let uri = format!("/api/v1/vaults/{}", here.family);
    let turned = |to: &str, data: &TempDir| {
        let revision = list_revision(data);
        format!("{uri}/{to}?expected_registry_revision={revision}")
    };
    let off = turned("disable", &here.data);
    assert_eq!(came_to(&mut here.admin, "POST", &off, None).await.0, 200);
    let mut edit = adding(
        &here.data,
        "Family",
        json!({ "type": "existing_git", "repository_path": folder, "mode": "local_history" }),
    );
    edit["confirm_identity_change"] = json!(true);
    edit["commit_identity"] = json!({ "name": "Family notes", "email": "notes@example.com" });
    let came = came_to(&mut here.admin, "PATCH", &uri, Some(edit)).await;
    assert_eq!(came.0, 200, "{came:?}");
    // The edit names no archive folder, which ends the one it had. The notes
    // stayed where they were, and nobody set a schedule.
    let entries = activity(&here.data);
    let changed = &entries.last().expect("an entry")["settings"];
    assert_eq!(*changed, json!(["archive_folder", "mode", "type"]));
    let on = turned("enable", &here.data);
    assert_eq!(came_to(&mut here.admin, "POST", &on, None).await.0, 200);
}

/// Every commit Hatchdoor made in "Family", oldest first, as its author and its
/// message.
fn commits(here: &Shared) -> Vec<(String, String)> {
    let folder = here.data.path().join("vault/family");
    let repository = git2::Repository::open(folder).expect("repository");
    let mut walk = repository.revwalk().expect("history");
    walk.push_head().expect("head");
    let mut commits: Vec<_> = walk
        .map(|id| {
            let commit = repository.find_commit(id.expect("id")).expect("commit");
            let author = commit.author().to_string();
            let message = commit.message().expect("message").to_string();
            (author, message)
        })
        .collect();
    commits.reverse();
    // It reads as it did, whatever was committed since.
    assert_eq!(commits.remove(0).1, FROM_2X);
    commits
}

fn starting_with(messages: &[(String, String)], start: &str) -> Vec<String> {
    messages
        .iter()
        .flat_map(|(_, message)| message.lines())
        .filter(|line| line.starts_with(start))
        .map(str::to_string)
        .collect()
}

/// The history of "Family" once `done` says it is all there. A write that lands
/// while a commit is being made has its line in the next one (ADR-49), so an
/// edit from outside asks for another now and then.
async fn once(here: &Shared, done: impl Fn(&[(String, String)]) -> bool) -> Vec<(String, String)> {
    let nudge = here.data.path().join("vault/family/Nudge.md");
    let started = std::time::Instant::now();
    let mut nudges = 0;
    loop {
        let so_far = commits(here);
        if done(&so_far) {
            return so_far;
        }
        let waited = started.elapsed();
        assert!(waited < A_COMMIT, "{so_far:#?}");
        if waited > Duration::from_secs(5 * (nudges + 1)) {
            nudges += 1;
            std::fs::write(&nudge, "again ".repeat(nudges as usize)).expect("nudge");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_commit_names_who_made_each_write_as_they_were_called_that_day() {
    let mut here = shared().await;
    keep_local_history(&mut here).await;
    let family = here.family.clone();
    let (laptop, secret) = here.anns(asked("Ann's \"laptop\"", "read_write")).await;

    let note = json!({ "relative_path": "Shopping.md", "content": "milk" });
    let uri = format!("/api/v1/vaults/{family}/notes");
    assert!(came_to(&mut here.admin, "POST", &uri, Some(note)).await.0 < 300);
    let mut roof = json!({
        "vault_id": family, "relative_path": "Roof.md", "content": "slates",
        "commit_summary": "Add the new\ngutter quote",
    });
    assert_eq!(
        came(&here.call(&secret, "create_note", roof.clone()).await),
        "ok"
    );
    // Whoever holds the link sends the file, and the write is the asker's.
    let wanted = json!({ "vault_id": family, "target_relative_path": "scan.png" });
    let made = here.call(&secret, "create_upload_link", wanted).await;
    let sent = upload(
        &here.instance.app,
        None,
        &link(&made, "upload_url"),
        "scan.png",
    )
    .await;
    assert_eq!(sent.0, 200, "{sent:?}");
    // All of them get another name before the commit is made, or just after.
    here.admin.prove(&here.instance).await;
    let changed = json!({ "sign_in_name": "Anna" });
    let uri = name_of(&here.ann_id);
    assert_eq!(
        came_to(&mut here.admin, "PUT", &uri, Some(changed)).await,
        DONE
    );
    let named = json!({ "name": "Phone" });
    let uri = key_at(&laptop);
    assert_eq!(
        came_to(&mut here.ann, "PATCH", &uri, Some(named)).await,
        DONE
    );

    let first = once(&here, |all| starting_with(all, "- ").len() >= 3).await;
    assert_eq!(
        starting_with(&first, "- "),
        [
            r#"- create "Shopping": Robin"#,
            r#"- create "Roof": Ann, key "Ann's \"laptop\"": Add the new gutter quote"#,
            r#"- import attachment "scan.png": Ann, key "Ann's \"laptop\"""#,
        ]
    );
    // The name the app gives itself stays beside the key's.
    let origins = starting_with(&first, "Hatchdoor-Origin: ");
    assert!(origins.contains(&"Hatchdoor-Origin: web".to_string()));
    assert!(
        origins
            .iter()
            .any(|origin| origin.starts_with("Hatchdoor-Origin: mcp/"))
    );

    roof["relative_path"] = json!("Chimney.md");
    roof["commit_summary"] = Value::Null;
    assert_eq!(came(&here.call(&secret, "create_note", roof).await), "ok");
    let second = once(&here, |all| starting_with(all, "- ").len() >= 4).await;
    assert_eq!(second[..first.len()], first);
    assert_eq!(
        starting_with(&second[first.len()..], "- "),
        [r#"- create "Chimney": Anna, key "Phone""#]
    );

    let folder = here.data.path().join("vault/family");
    std::fs::write(folder.join("By hand.md"), "with another app").expect("outside edit");
    let third = once(&here, |all| all.len() > second.len()).await;
    let by_hand = &third[second.len()..];
    assert_eq!(
        by_hand[0].1,
        "hatchdoor: vault update\n\nHatchdoor-Origin: unknown"
    );
    for (author, _) in &third {
        assert_eq!(author, "Family notes <notes@example.com>");
    }
    here.instance.stop().await;
}

/// The writes of a Vault without Git wait for a commit that never comes, so
/// they are all there to look at.
#[tokio::test]
async fn every_way_to_write_says_who_wrote() {
    let mut here = shared().await;
    let (_, secret) = here.anns(asked("Laptop", "read_write")).await;
    let family = here.family.clone();
    let ledger = here
        .instance
        .running_vault(family.parse().expect("an ID"))
        .write_ledger();
    ledger.take();
    let lines = || {
        let message = crate::git::build_commit_message(&ledger.take(), false);
        let lines = message.lines().filter(|line| line.starts_with("- "));
        lines.map(str::to_string).collect::<Vec<_>>()
    };

    let twice = json!({ "operations": [
        { "op": "create_note", "arguments": {
            "vault_id": family, "relative_path": "Bees.md", "content": "---\ntags: [hive]\n---\n\nOne\n",
        } },
        { "op": "append_to_note", "arguments": {
            "vault_id": family, "slug": "bees", "content": "two",
            "expected_content_hash": "whatever it is by then", "commit_summary": "Count them",
        } },
    ] });
    let both = here.call(&secret, "batch", twice).await;
    assert_eq!(both["result"]["isError"], false, "{both:#}");
    assert_eq!(
        lines(),
        [
            r#"- create "Bees": Ann, key "Laptop""#,
            r#"- append "Bees": Ann, key "Laptop": Count them"#,
        ]
    );

    let mut tag = json!({ "vault_id": family, "old_tag": "hive", "new_tag": "bees" });
    let plan = here.call(&secret, "rename_tag", tag.clone()).await;
    tag["expected_plan_hash"] = json!(found(&plan, "plan_hash").expect("the plan"));
    assert_eq!(came(&here.call(&secret, "rename_tag", tag).await), "ok");
    by_the_laptop("rename_tag", &lines());

    // A file, sent with the key itself and by the person in the web app.
    let uri = format!("/api/v1/vaults/{family}/attachments");
    let sent = upload(&here.instance.app, Some(&secret), &uri, "one.png").await;
    assert_eq!(sent.0, 200, "{sent:?}");
    assert_eq!(
        here.ann.attach(&uri, "two.png").await.status(),
        StatusCode::OK
    );
    assert_eq!(
        lines(),
        [
            r#"- import attachment "one.png": Ann, key "Laptop""#,
            r#"- import attachment "two.png": Ann"#,
        ]
    );

    // Every other tool that writes, and what only the web app does.
    //
    // Read in the web app, which counts no calls while the index catches up.
    let hash = async |ann: &mut Browser, slug: &str| {
        let uri = format!("/api/v1/vaults/{family}/notes/{slug}");
        for _ in 0..400 {
            let note = ann.ask("GET", &uri, None).await;
            if note.status() == StatusCode::OK {
                let note = body(note).await;
                return found(&note, "content_hash").expect("a hash").to_string();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{slug} is never there");
    };
    let mut tools = vec!["create_note", "append_to_note", "rename_tag"];
    let mut slug = "bees".to_string();
    for (tool, mut given) in [
        (
            "update_note",
            json!({ "content": "---\ntags: [bees]\n---\n\n# Hive\n\nOne\n" }),
        ),
        (
            "edit_note",
            json!({ "old_string": "One", "new_string": "Two" }),
        ),
        (
            "replace_section",
            json!({ "heading": "# Hive", "mode": "replace", "content": "Three" }),
        ),
        (
            "update_frontmatter",
            json!({ "frontmatter": { "kept": "yes" } }),
        ),
        ("rename_note", json!({ "new_title": "Wasps" })),
        ("move_note", json!({ "target_folder": "Garden" })),
        (
            "move_rename_note",
            json!({ "target_relative_path": "Yard/Hornets.md" }),
        ),
        ("archive_note", json!({})),
    ] {
        given["vault_id"] = json!(family);
        given["slug"] = json!(slug);
        given["expected_content_hash"] = json!(hash(&mut here.ann, &slug).await);
        let done = here.call(&secret, tool, given).await;
        assert_eq!(came(&done), "ok", "{tool}: {done:#}");
        by_the_laptop(tool, &lines());
        tools.push(tool);
        if let Some(now) = found(&done, "slug") {
            slug = now.to_string();
        }
    }
    let mut tag = json!({ "vault_id": family, "tag": "bees" });
    let plan = here.call(&secret, "delete_tag", tag.clone()).await;
    tag["expected_plan_hash"] = json!(found(&plan, "plan_hash").expect("the plan"));
    assert_eq!(came(&here.call(&secret, "delete_tag", tag).await), "ok");
    by_the_laptop("delete_tag", &lines());
    // Deleting in the web app is the one that can be undone there.
    let uri = format!("/api/v1/vaults/{family}/notes/{slug}");
    let mut given = json!({ "expected_content_hash": hash(&mut here.ann, &slug).await });
    let deleted = here.ann.ask("DELETE", &uri, Some(given.clone())).await;
    assert_eq!(deleted.status(), StatusCode::OK);
    let trashed = json!({ "trashed_path": body(deleted).await["trashed_path"] });
    let undo = format!("/api/v1/vaults/{family}/undo-delete");
    ok(came_to(&mut here.ann, "POST", &undo, Some(trashed)).await);
    let undone = lines();
    assert_eq!(undone.len(), 2, "{undone:?}");
    assert!(
        undone.iter().all(|line| line.ends_with(r#"": Ann"#)),
        "{undone:?}"
    );
    given["vault_id"] = json!(family);
    given["slug"] = json!(slug);
    let deleted = here.call(&secret, "delete_note", given).await;
    assert_eq!(came(&deleted), "ok", "{deleted:#}");
    by_the_laptop("delete_note", &lines());
    for (tool, mut given) in [
        (
            "import_attachment",
            json!({ "content": "Ynl0ZXM=", "target_relative_path": "three.png" }),
        ),
        (
            "rename_attachment",
            json!({ "source_relative_path": "one.png", "new_filename": "1.png" }),
        ),
        (
            "move_attachment",
            json!({ "source_relative_path": "1.png", "target_relative_path": "a/1.png" }),
        ),
        (
            "delete_attachment",
            json!({ "source_relative_path": "a/1.png" }),
        ),
    ] {
        given["vault_id"] = json!(family);
        let done = here.call(&secret, tool, given).await;
        assert_eq!(came(&done), "ok", "{tool}: {done:#}");
        by_the_laptop(tool, &lines());
        tools.push(tool);
    }
    // The upload through a link is in the test above, and three only ask for
    // work on what is there.
    tools.extend(["delete_tag", "delete_note", "create_upload_link"]);
    tools.extend(["refresh_vault", "retry_vault", "sync_vault"]);
    tools.sort_unstable();
    assert_eq!(tools, tools_that_write(&mut here, &secret).await);
    here.instance.stop().await;
}

/// What an agent that reads and writes is shown and a reading one is not.
async fn tools_that_write(here: &mut Shared, writes: &str) -> Vec<String> {
    let (_, reads) = here.anns(asked("Reader", "read")).await;
    let names = async |secret: &str| {
        let shown = listed_tools(&here.instance.app, secret).await;
        let names = shown
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name"));
        names.map(str::to_string).collect::<Vec<_>>()
    };
    let (all, reading) = (names(writes).await, names(&reads).await);
    let mut writing: Vec<String> = all
        .into_iter()
        .filter(|name| !reading.contains(name))
        .collect();
    writing.sort_unstable();
    writing
}

/// What `tool` wrote is one line, with Ann and her key behind it.
#[track_caller]
fn by_the_laptop(tool: &str, written: &[String]) {
    assert_eq!(written.len(), 1, "{tool}: {written:?}");
    assert!(
        written[0].ends_with(r#": Ann, key "Laptop""#),
        "{tool}: {written:?}"
    );
}

/// An entry in one line: who, what, and everything it was about.
fn in_short(entry: &Value) -> String {
    let actor = &entry["actor"];
    let mut line = actor["sign_in_name"]
        .as_str()
        .unwrap_or_else(|| {
            assert_eq!(actor["server"], true, "{entry}");
            "the server"
        })
        .to_string();
    if let Some(key) = actor["key"]["name"].as_str() {
        line += &format!(" by {key}");
    }
    line += &format!(": {}", entry["action"].as_str().expect("action"));
    for (name, about) in [
        ("person", &entry["person"]["sign_in_name"]),
        ("vault", &entry["vault"]["name"]),
        ("group", &entry["group"]["name"]),
        ("key", &entry["key"]["name"]),
        ("now", &entry["new_name"]),
        ("service", &entry["service"]),
    ] {
        if let Some(about) = about.as_str() {
            line += &format!(", {name} {about}");
        }
    }
    for setting in entry["settings"].as_array().into_iter().flatten() {
        line += &format!(", setting {}", setting.as_str().expect("a name"));
    }
    line
}

/// Every action an entry can have. Reading one that is none names them all.
fn every_action() -> Vec<String> {
    let none = serde_json::from_str::<crate::people::activity::Action>("\"none\"");
    let named = none.expect_err("no action").to_string();
    let all: Vec<String> = named
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .filter(|action| action != "none")
        .collect();
    assert!(all.len() > 40, "{named}");
    all
}

#[track_caller]
fn ok(came: (u16, String)) {
    assert!((200..300).contains(&came.0), "{came:?}");
}

fn admin_key_for(here: &Shared, name: &str) -> Value {
    let mut key = asked(name, "admin");
    key["ends_at"] = json!(crate::people::written_time(here.instance.now() + 90 * DAY));
    key
}

/// What the walk below leaves in the record, in order.
const THE_WALK: &[&str] = &[
    "Robin: setup_finished",
    "Robin: instance_settings_changed, setting HATCHDOOR_MCP_ENABLED",
    "Robin: person_added, person Ann",
    "Ann: invite_used",
    "Robin: vault_shared, person Ann, vault Family",
    "Robin: vault_shared, person Ann, vault Work",
    "Robin: person_added, person Tom",
    "Robin: invite_made_again, person Tom",
    "Tom: invite_used",
    "Robin: person_renamed, person Tom, now Tomas",
    "Robin: admin_made, person Tomas",
    "Robin: admin_unmade, person Tomas",
    "Robin: group_added, group Choir",
    "Robin: person_put_in_group, person Ann, group Choir",
    "Robin: group_renamed, group Choir, now Singers",
    "Robin: person_put_in_group, person Tomas, group Singers",
    "Robin: person_taken_out_of_group, person Tomas, group Singers",
    "Robin: vault_shared, vault Diary, group Singers",
    "Robin: group_removed, group Singers",
    "Robin: vault_sharing_stopped, vault Diary, group Singers",
    "Ann: key_made, key Laptop",
    "Ann: key_changed, key Laptop, now Phone",
    "Ann: key_cancelled, key Phone",
    "Robin: key_made, person Ann, key Brief",
    "Ann: key_cleared, key Brief",
    "Ann: key_made, key Keeper",
    "Robin: key_made, key House keeper",
    "Ann by Keeper: vault_added, vault Garden",
    "Ann: vault_renamed, vault Garden, now Allotment",
    "Ann: vault_settings_changed, vault Allotment, setting exclude_patterns",
    "Ann: vault_turned_off, vault Allotment",
    "Ann: vault_turned_on, vault Allotment",
    "Ann: vault_shared, person Tomas, vault Allotment",
    "Ann: vault_access_changed, person Tomas, vault Allotment",
    "Ann: vault_sharing_stopped, person Tomas, vault Allotment",
    "Robin by House keeper: vault_shared, person Tomas, vault Allotment",
    "Tomas: vault_left, vault Allotment",
    "Ann: vault_shared, person Tomas, vault Allotment",
    "Ann: vault_removed, vault Allotment",
    "Ann: vault_sharing_stopped, person Tomas, vault Allotment",
    "Robin: vault_brought_back, vault Allotment",
    "Robin: vault_given_away, person Tomas, vault Allotment",
    "Tomas: vault_removed, vault Allotment",
    "Robin: vault_files_deleted, vault Allotment",
    "Ann: vault_added, vault Cloned",
    "Ann: recovery_branch_asked, vault Cloned",
    "Ann by Keeper: vault_turned_off, vault Cloned",
    "Ann by Keeper: vault_settings_changed, vault Cloned, setting commit_identity, \
     setting https_credentials, setting repository_url",
    "Ann: vault_added, vault Empty",
    "Ann: vault_removed, vault Empty",
    "Robin: vault_forgotten, vault Empty",
    "Ann: signed_in",
    "Ann: sign_ins_ended",
    "Ann: password_changed",
    "Ann: authenticator_replaced",
    "Robin: reset_link_made, person Ann",
    "Robin: reset_link_cancelled, person Ann",
    "Robin: authenticator_removed, person Ann",
    "Ann: authenticator_added",
    "Ann: signed_in",
    "the server: reset_link_used, person Ann",
    "Ann: authenticator_replaced",
    "Robin: second_step_lifted, setting HATCHDOOR_SECOND_STEP",
    "Robin: demo_person_picked, person Ann",
    "Ann: code_given_up",
    "Robin: person_signed_out, person Ann",
    "Robin: vault_sharing_stopped, person Ann, vault Work",
    "Robin: person_removed, person Ann",
    "Robin: demo_person_unpicked",
    "Robin: vault_sharing_stopped, person Ann, vault Family",
    "Robin: key_cancelled, person Ann, key Keeper",
    "Robin: vault_removed, vault Family",
    "the server: service_connected, service Authelia",
    "the server: service_changed, service Authentik",
    "the server: service_disconnected, service Authentik",
    "Robin: service_connected, service Pocket ID",
    "Robin: tie_made, service Pocket ID",
    "Robin: password_removed",
    "Robin: password_added",
    "Robin: tie_removed, service Pocket ID",
    "Robin: person_added, person Lotte",
    "Lotte: invite_used, service Pocket ID",
    "Robin: tie_removed, person Lotte, service Pocket ID",
    "Robin: service_changed, service Home login",
    "Robin: service_disconnected, service Home login",
];

/// The server starts with one outside sign-in service, then with another and
/// then with none, and an admin connects one and an account there.
async fn meets_sign_in_services(mut here: Shared) -> Shared {
    let service = StandIn::start();
    for name in ["Authelia", "Authentik", ""] {
        let mut settings = named(&service);
        settings.push(("HATCHDOOR_SIGN_IN_SERVICE_NAME", name.to_string()));
        settings.retain(|_| !name.is_empty());
        here = here.starts_again(&settings).await;
    }
    here.admin.prove(&here.instance).await;
    ok(came_to(
        &mut here.admin,
        "POST",
        CONNECT_SERVICE,
        Some(form(&service)),
    )
    .await);
    let account = AccountThere::new("account-1", "robin.k", "phr");
    ties(&mut here.admin, &service, &account).await;
    let password = json!({ "new_password": NEW_PASSWORD });
    for (uri, sent) in [
        ("/api/v1/me/password/remove", json!({})),
        ("/api/v1/me/password", password),
        (UNTIE, json!({})),
    ] {
        ok(came_to(&mut here.admin, "POST", uri, Some(sent)).await);
    }
    let mut lottes = lottes(&here.instance, &mut here.admin, &service).await;
    let lotte = own_id(&mut lottes).await;
    ok(came_to(
        &mut here.admin,
        "POST",
        &account_of(&lotte),
        Some(json!({})),
    )
    .await);
    let mut changed = form(&service);
    changed["name"] = json!("Home login");
    ok(came_to(&mut here.admin, "PUT", CONNECT_SERVICE, Some(changed)).await);
    ok(came_to(&mut here.admin, "POST", DISCONNECT, Some(json!({}))).await);
    here
}

/// Story 142 of the spec: every action but a note edit, from the first to the
/// last one Hatchdoor knows.
#[tokio::test]
async fn every_action_is_one_entry_and_one_log_line_and_none_is_ever_lost() {
    let logs = CapturedLogs::default();
    let _guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
    // At the machine's own time, which the command on the server goes by.
    let mut here = shared_with_homes_at(&Clock::stopped_at(std::time::SystemTime::now())).await;
    let text = |value: &Value| value.as_str().expect("text").to_string();

    // People and groups.
    here.admin.prove(&here.instance).await;
    let (tom, _) = invite(&mut here.admin, "Tom").await;
    let again = format!("/api/v1/people/{tom}/invite");
    let link = body(here.admin.ask("POST", &again, Some(json!({}))).await).await;
    let mut toms = Browser::at(&here.instance, "192.168.1.40", FIREFOX);
    let joined = finish(&mut toms, &here.instance, &text(&link["code"])).await;
    assert_eq!(joined.0, StatusCode::OK, "{joined:?}");
    let named = json!({ "sign_in_name": "Tomas" });
    ok(came_to(&mut here.admin, "PUT", &name_of(&tom), Some(named)).await);
    for admin in [true, false] {
        let role = json!({ "admin": admin });
        ok(came_to(
            &mut here.admin,
            "PUT",
            &super::managing::role(&tom),
            Some(role),
        )
        .await);
    }
    let group = json!({ "name": "Choir", "person_ids": [here.ann_id] });
    let group = body(here.admin.ask("POST", "/api/v1/groups", Some(group)).await).await;
    let group = text(&group["id"]);
    let at = format!("/api/v1/groups/{group}");
    let named = json!({ "name": "Singers" });
    ok(came_to(&mut here.admin, "PUT", &format!("{at}/name"), Some(named)).await);
    let place = format!("{at}/people/{tom}");
    ok(came_to(&mut here.admin, "PUT", &place, None).await);
    ok(came_to(&mut here.admin, "DELETE", &place, None).await);
    let holder = format!("groups/{group}");
    let shared = share(&mut here.admin, &here.diary, &holder, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    ok(came_to(&mut here.admin, "DELETE", &at, None).await);

    // Agent keys.
    let (laptop, _) = here.anns(asked("Laptop", "read")).await;
    let named = json!({ "name": "Phone" });
    ok(came_to(&mut here.ann, "PATCH", &key_at(&laptop), Some(named)).await);
    ok(came_to(&mut here.ann, "DELETE", &key_at(&laptop), None).await);
    let mut brief = asked("Brief", "read");
    let end = here.instance.now() + 2 * MINUTE;
    brief["ends_at"] = json!(crate::people::written_time(end));
    let uri = keys_of(&here.ann_id);
    let (brief, _) = make_at(&mut here.admin, &here.instance, FIRST_KEY, &uri, brief).await;
    here.instance.advance(2 * MINUTE);
    ok(came_to(&mut here.ann, "DELETE", &key_at(&brief), None).await);
    let (_, keeper) = here.anns(asked("Keeper", "manage")).await;
    let house = admin_key_for(&here, "House keeper");
    let (_, house) = here.admins(house).await;

    // A Vault, from its first day to its last.
    let new_folder = json!({ "type": "new_folder" });
    let garden = adding(&here.data, "Garden", new_folder.clone());
    let garden = here.call(&keeper, "create_vault", garden).await;
    let garden = found(&garden, "vault_id").expect("the Vault").to_string();
    let page = vault_uri(&garden);
    let local = json!({ "type": "local" });
    let named = adding(&here.data, "Allotment", local.clone());
    ok(came_to(&mut here.ann, "PATCH", &page, Some(named)).await);
    let mut hiding = adding(&here.data, "Allotment", local);
    hiding["exclude_patterns"] = json!(["drafts/"]);
    ok(came_to(&mut here.ann, "PATCH", &page, Some(hiding)).await);
    let turning = |to: &str, data: &TempDir| {
        format!(
            "{page}/{to}?expected_registry_revision={}",
            list_revision(data)
        )
    };
    for to in ["disable", "enable"] {
        let uri = turning(to, &here.data);
        ok(came_to(&mut here.ann, "POST", &uri, None).await);
    }
    for level in ["read", "read_write"] {
        let shared = share(&mut here.ann, &garden, &tom, level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    let stopped = stop_sharing(&mut here.ann, &garden, &tom).await;
    assert_eq!(stopped, StatusCode::NO_CONTENT);
    let letting_in = json!({ "vault_id": garden, "person_id": tom, "level": "read" });
    let shared = here.call(&house, "share_vault", letting_in).await;
    assert_eq!(came(&shared), "ok");
    let left = stop_sharing(&mut toms, &garden, &tom).await;
    assert_eq!(left, StatusCode::NO_CONTENT);
    let removing =
        |data: &TempDir| format!("{page}?expected_registry_revision={}", list_revision(data));
    let removed = format!("/api/v1/removed-vaults/{garden}");
    let revision = |data: &TempDir| json!({ "expected_registry_revision": list_revision(data) });
    let shared = share(&mut here.ann, &garden, &tom, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    ok(came_to(&mut here.ann, "DELETE", &removing(&here.data), None).await);
    let back = revision(&here.data);
    ok(came_to(
        &mut here.admin,
        "POST",
        &format!("{removed}/bring-back"),
        Some(back),
    )
    .await);
    let mut giving = revision(&here.data);
    giving["person_id"] = json!(tom);
    ok(came_to(
        &mut here.admin,
        "PUT",
        &format!("{page}/owner"),
        Some(giving),
    )
    .await);
    ok(came_to(&mut toms, "DELETE", &removing(&here.data), None).await);
    here.admin.prove(&here.instance).await;
    let files = format!("{removed}/delete-files");
    ok(came_to(&mut here.admin, "POST", &files, Some(json!({}))).await);

    let from_git = json!({
        "type": "managed_git", "repository_url": "https://example.invalid/n.git", "mode": "two_way"
    });
    let cloned = adding(&here.data, "Cloned", from_git);
    let cloned = body(here.ann.ask("POST", "/api/v1/vaults", Some(cloned)).await).await;
    let cloned = id_of(&cloned["vault"]);
    asks_for_a_recovery_branch(&mut here, &cloned).await;
    let turning = json!({
        "vault_id": cloned, "expected_registry_revision": list_revision(&here.data),
    });
    assert_eq!(
        came(&here.call(&keeper, "disable_vault", turning).await),
        "ok"
    );
    let listed = vault_in_the_list(&here, &keeper, &cloned).await;
    let mut elsewhere = renamed(&here, &listed, "Cloned");
    elsewhere["source"]["repository_url"] = json!("https://example.invalid/other.git");
    elsewhere["confirm_identity_change"] = json!(true);
    elsewhere["commit_identity"] = json!({ "name": "Notes", "email": "notes@example.invalid" });
    elsewhere["https_credentials"] = json!({
        "action": "replace", "username": "git", "token": "example.invalid-token",
    });
    let elsewhere = here.call(&keeper, "edit_vault", elsewhere).await;
    assert_eq!(came(&elsewhere), "ok", "{elsewhere:#}");
    let empty = add_by_name(&here.data, &mut here.ann, "Empty").await;
    let empty = id_of(&empty);
    let revision = list_revision(&here.data);
    let uri = format!(
        "{}?expected_registry_revision={revision}",
        vault_uri(&empty)
    );
    ok(came_to(&mut here.ann, "DELETE", &uri, None).await);
    std::fs::remove_dir(here.data.path().join("people/Ann/Empty")).expect("its folder");
    let uri = format!("/api/v1/removed-vaults/{empty}");
    ok(came_to(&mut here.admin, "DELETE", &uri, None).await);

    // Signing in, and getting back in.
    let mut tablet = Browser::at(&here.instance, "192.168.1.41", FIREFOX);
    let signing_in = |instance: &TestInstance, password: &str| {
        instance.next_code();
        json!({
            "sign_in_name": "Ann", "password": password,
            "authenticator_code": code_shown(SECOND_KEY, instance.now()),
        })
    };
    let given = signing_in(&here.instance, NEW_PASSWORD);
    ok(came_to(&mut tablet, "POST", "/api/v1/sign-in", Some(given)).await);
    here.instance.next_code();
    let proof = json!({ "proof": code_shown(SECOND_KEY, here.instance.now()) });
    ok(came_to(&mut here.ann, "POST", "/api/v1/me/proof", Some(proof)).await);
    let others = "/api/v1/me/sign-ins/end-others";
    ok(came_to(&mut here.ann, "POST", others, Some(json!({}))).await);
    let password = json!({ "current_password": NEW_PASSWORD, "new_password": "six quiet otters" });
    ok(came_to(&mut here.ann, "PUT", "/api/v1/me/password", Some(password)).await);
    let app = json!({
        "authenticator_key": FIRST_KEY,
        "authenticator_code": code_shown(FIRST_KEY, here.instance.now()),
    });
    ok(came_to(&mut here.ann, "PUT", "/api/v1/me/authenticator", Some(app)).await);
    let anns = here.ann_id.clone();
    ok(came_to(&mut here.admin, "POST", &reset_link(&anns), Some(json!({}))).await);
    ok(came_to(&mut here.admin, "POST", &cancelling(&anns), Some(json!({}))).await);
    ok(came_to(
        &mut here.admin,
        "POST",
        &losing_the_app(&anns),
        Some(json!({})),
    )
    .await);
    here.instance.next_code();
    let given = json!({
        "sign_in_name": "Ann", "password": "six quiet otters",
        "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, here.instance.now()),
    });
    ok(came_to(&mut tablet, "POST", "/api/v1/sign-in", Some(given)).await);
    let settings = environment(here.data.path(), &[("PORT", "24824")]);
    let link = crate::server::reset_link(&settings, "Ann").expect("a link");
    let (_, code) = link.split_once('#').expect("a code");
    here.instance.next_code();
    let chosen = json!({
        "code": code, "password": "eight old kettles", "authenticator_key": FIRST_KEY,
        "authenticator_code": code_shown(FIRST_KEY, here.instance.now()),
    });
    ok(came_to(&mut tablet, "POST", "/api/v1/reset", Some(chosen)).await);
    here.set(crate::people::SECOND_STEP, "admins").await;
    here.admin.prove(&here.instance).await;
    let picking = json!({ "person_id": anns });
    ok(came_to(
        &mut here.admin,
        "PUT",
        "/api/v1/security/demo",
        Some(picking),
    )
    .await);
    let alone = json!({
        "new_password": "nine very old kettles",
        "proof": code_shown(FIRST_KEY, here.instance.now()),
    });
    let giving_up = "/api/v1/me/authenticator/remove";
    ok(came_to(&mut tablet, "POST", giving_up, Some(alone)).await);
    let uri = format!("/api/v1/people/{anns}/sign-ins/end");
    ok(came_to(&mut here.admin, "POST", &uri, Some(json!({}))).await);

    // Whoever and whatever these name goes, and every line stays as it was.
    let record = state_file(&here.data, "activity.jsonl");
    let before = std::fs::read_to_string(&record).expect("the record");
    here.admin.prove(&here.instance).await;
    let stopped = stop_sharing(&mut here.admin, &here.work, &anns).await;
    assert_eq!(stopped, StatusCode::NO_CONTENT);
    ok(came_to(&mut here.admin, "POST", &removal(&anns), Some(json!({}))).await);
    let revision = list_revision(&here.data);
    let uri = format!(
        "{}?expected_registry_revision={revision}",
        vault_uri(&here.family)
    );
    ok(came_to(&mut here.admin, "DELETE", &uri, None).await);
    let here = meets_sign_in_services(here).await;
    let after = std::fs::read_to_string(&record).expect("the record");
    assert!(after.starts_with(&before));
    // The names of settings, and nothing they are set to.
    assert!(!after.contains("example.invalid"));

    let entries = activity(&here.data);
    let walked: Vec<String> = entries.iter().map(in_short).collect();
    assert_eq!(walked, THE_WALK);

    let named: Vec<String> = entries.iter().map(|entry| text(&entry["action"])).collect();
    let missed: Vec<String> = every_action()
        .into_iter()
        .filter(|each| !named.contains(each))
        .collect();
    assert_eq!(missed, Vec::<String>::new());
    let logged = logs.lines();
    let logged: Vec<&String> = logged
        .iter()
        .filter(|line| line.contains("Activity: "))
        .collect();
    assert_eq!(logged.len(), entries.len());
    for (line, entry) in logged.iter().zip(&entries) {
        for about in [&entry["actor"], &entry["person"]] {
            if let Some(name) = about["sign_in_name"].as_str() {
                assert!(line.contains(name), "{name}: {line}");
            }
        }
        for about in [
            &entry["actor"]["key"],
            &entry["vault"],
            &entry["group"],
            &entry["key"],
        ] {
            if let Some(name) = about["name"].as_str() {
                assert!(line.contains(name), "{name}: {line}");
            }
        }
    }
    here.instance.stop().await;
}

/// Ask for the recovery branch of a Vault whose two sides both changed, which
/// only its Git server could cause.
async fn asks_for_a_recovery_branch(here: &mut Shared, vault: &str) {
    let running = here.instance.running_vault(vault.parse().expect("an ID"));
    let uri = format!("{}/recovery-branch", vault_uri(vault));
    let started = std::time::Instant::now();
    loop {
        // The first download, which cannot work here, may still end and write
        // its own failure over this one.
        let conflict = VaultRuntimeError {
            code: crate::git::CONFLICT_CODE.to_string(),
            message: "both sides changed".to_string(),
            retryable: true,
            detail: None,
        };
        let stopped = running.set_git_status(VaultGitStatus::Unavailable, Some(conflict));
        stopped.expect("the Vault runs");
        let came = came_to(&mut here.ann, "POST", &uri, None).await;
        if came.0 < 300 {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{came:?}");
    }
}

#[tokio::test]
async fn a_setting_changed_in_the_environment_names_the_server() {
    let data = data_folder();
    let clock = stopped_clock();
    let started = async |settings: &[(&str, &str)]| {
        let instance = TestInstance::start(data.path(), settings, &clock).await;
        instance.expect("start").stop().await;
        let entries = activity(&data);
        entries.iter().map(in_short).collect::<Vec<_>>()
    };
    let public = "HATCHDOOR_PUBLIC_URL";
    let none = Vec::<String>::new();
    // What a first start finds is no change, and neither is what stays.
    assert_eq!(started(&[(CONNECT, "true")]).await, none);
    assert_eq!(started(&[(CONNECT, "true")]).await, none);
    let turned_off = format!("the server: instance_settings_changed, setting {CONNECT}");
    assert_eq!(started(&[(CONNECT, "false")]).await, [turned_off.as_str()]);
    let here = [(CONNECT, "false"), (public, "https://notes.example.com")];
    let set = format!("the server: instance_settings_changed, setting {public}");
    assert_eq!(started(&here).await, [turned_off.as_str(), &set]);
    assert_eq!(started(&here).await.len(), 2);
    // Taken out again, both in one start.
    assert_eq!(started(&[]).await.len(), 3);
    let last = &activity(&data)[2];
    assert_eq!(last["settings"], json!([CONNECT, public]));
    assert_eq!(last["actor"], json!({ "server": true }));
    assert_eq!(last["way_in"], "server");
    let kept = std::fs::read_to_string(state_file(&data, "instance.json")).expect("instance.json");
    assert!(!kept.contains("notes.example.com"));
    // A setting the version before did not know yet is no change either.
    let mut kept: Value = serde_json::from_str(&kept).expect("JSON");
    let known = kept["environment_settings"].as_object_mut();
    known.expect("the settings").remove(public);
    std::fs::write(state_file(&data, "instance.json"), kept.to_string()).expect("write");
    let also = [(public, "https://notes.example.com")];
    assert_eq!(started(&also).await.len(), 3);
    assert_eq!(started(&[]).await.len(), 4);
}

/// The actions of the entries somebody reads, each with what it is about.
async fn read_by(here: &Shared, browser: &Browser, circle: Circle) -> Vec<Value> {
    let people = here.instance.people();
    let actor = people.actor(&browser.codes(), false).expect("signed in");
    people.activity(&actor, circle).await.expect("the entries")
}

fn all_in_short(entries: &[Value]) -> Vec<String> {
    entries.iter().map(in_short).collect()
}

#[tokio::test]
async fn an_admin_reads_all_an_owner_their_vaults_and_a_person_themselves() {
    let mut here = shared_with_homes().await;
    let garden = id_of(&add_by_name(&here.data, &mut here.ann, "Garden").await);
    let own = own_id(&mut here.admin).await;
    let shared = share(&mut here.ann, &garden, &own, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    let mut key = asked("Laptop", "read");
    key["vaults"] = only(&[&here.family, &here.work]);
    here.anns(key).await;
    let stopped = stop_sharing(&mut here.admin, &here.work, &here.ann_id).await;
    assert_eq!(stopped, StatusCode::NO_CONTENT);
    // A half line that a crash left is no entry.
    let record = state_file(&here.data, "activity.jsonl");
    let written = std::fs::read_to_string(&record).expect("the record");
    std::fs::write(&record, format!("{written}{{\"at\": ")).expect("a crash");
    let (_, keeper) = here.anns(asked("Keeper", "manage")).await;
    let turning = json!({
        "vault_id": garden, "expected_registry_revision": list_revision(&here.data),
    });
    assert_eq!(
        came(&here.call(&keeper, "disable_vault", turning).await),
        "ok"
    );

    let all: Vec<Value> = std::fs::read_to_string(&record)
        .expect("the record")
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert_eq!(read_by(&here, &here.admin, Circle::Everything).await, all);
    let people = here.instance.people();
    let ann = people.actor(&here.ann.codes(), false).expect("signed in");
    let refused = people.activity(&ann, Circle::Everything).await;
    assert_eq!(
        refused.expect_err("no admin"),
        crate::people::Refused::NotAnAdmin
    );

    // Hers alone, and not one word of the Vaults she was let into.
    let hers = read_by(&here, &here.ann, Circle::OwnVaults).await;
    assert_eq!(
        all_in_short(&hers),
        [
            "Ann: vault_added, vault Garden",
            "Ann: vault_shared, person Robin, vault Garden",
            "Ann by Keeper: vault_turned_off, vault Garden",
        ]
    );
    // The admin owns the other three, and not hers.
    let theirs = read_by(&here, &here.admin, Circle::OwnVaults).await;
    assert!(theirs.len() >= 3, "{theirs:#?}");
    for entry in &theirs {
        assert_ne!(entry["vault"]["name"], "Garden", "{entry}");
        assert!(entry["vault"].is_object(), "{entry}");
    }

    // About Ann herself. "Work" is out of her reach now, so nothing names it.
    let about_ann = read_by(&here, &here.ann, Circle::Themselves).await;
    assert_eq!(
        all_in_short(&about_ann),
        [
            "Robin: person_added, person Ann",
            "Ann: invite_used",
            "Robin: vault_shared, person Ann, vault Family",
            "Ann: key_made, key Laptop",
            "Ann: key_made, key Keeper",
        ]
    );
    assert!(!json!(about_ann).to_string().contains(&here.work));
    assert_eq!(about_ann[3]["key"]["vaults"], only(&[&here.family]));
    // Where she was is hers to know, and where the admin was is not.
    assert_eq!(about_ann[1]["address"], "192.168.1.30");
    for entry in [&about_ann[0], &about_ann[2]] {
        assert_eq!(entry.get("address"), None, "{entry}");
        assert_eq!(entry.get("device"), None, "{entry}");
    }
    let about_robin = all_in_short(&read_by(&here, &here.admin, Circle::Themselves).await);
    assert_eq!(
        about_robin,
        [
            "Robin: setup_finished",
            "Ann: vault_shared, person Robin, vault Garden"
        ]
    );

    // A Vault that changes hands takes its entries along.
    let mut giving = json!({ "expected_registry_revision": list_revision(&here.data) });
    giving["person_id"] = json!(here.ann_id);
    let uri = format!("{}/owner", vault_uri(&here.diary));
    assert_eq!(
        came_to(&mut here.admin, "PUT", &uri, Some(giving)).await.0,
        200
    );
    let hers = read_by(&here, &here.ann, Circle::OwnVaults).await;
    assert_eq!(
        all_in_short(&hers).last().map(String::as_str),
        Some("Robin: vault_given_away, person Ann, vault Diary")
    );
    let theirs = read_by(&here, &here.admin, Circle::OwnVaults).await;
    assert!(!theirs.is_empty());
    assert!(
        theirs.iter().all(|entry| entry["vault"]["name"] != "Diary"),
        "{theirs:#?}"
    );
    let removed = json!({ "proof": here.instance.next_code() });
    let came = came_to(
        &mut here.admin,
        "POST",
        &removal(&here.ann_id),
        Some(removed),
    )
    .await;
    assert_eq!(came, DONE);
    let refused = people.activity(&ann, Circle::Themselves).await;
    assert_eq!(
        refused.expect_err("gone"),
        crate::people::Refused::SignInEnded
    );
    here.instance.stop().await;
}
