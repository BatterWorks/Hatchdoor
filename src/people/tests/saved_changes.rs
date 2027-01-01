//! What follows a saved change to a Vault: it is carried out to its end when
//! whoever asked for it hangs up, and nothing that comes next overtakes it.

use super::agent_keys::{asked, shared_with_homes};
use super::home_folders::with_a_people_folder;
use super::managing::joined;
use super::own_page::{Browser, FIREFOX, begun};
use super::own_vaults::{add_by_name, adding, from_git, id_of, list_revision, vault_uri};
use super::vault_access::{came_to, listing, names};
use super::*;
use crate::vault_registry::VaultId;

const A_MOMENT: Duration = Duration::from_millis(400);

/// Nothing more is saved in the people files, the activity record among them,
/// until what this returns is dropped.
#[must_use]
pub(super) fn hold_the_records(instance: &TestInstance) -> std::sync::mpsc::Sender<()> {
    let people = instance.people();
    let (release, released) = std::sync::mpsc::channel();
    let (holds, held) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _changing = people.changing();
        holds.send(()).expect("the test waits");
        let _ = released.recv();
    });
    held.recv().expect("held");
    release
}

pub(super) async fn until(what: &str, is_so: impl Fn() -> bool) {
    let waited = async {
        while !is_so() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(20), waited).await;
    assert!(waited.is_ok(), "{what}");
}

/// Ask for a change to the Vault list and hang up once the list is saved.
async fn hang_up_on(
    data: &TempDir,
    instance: &TestInstance,
    browser: &mut Browser,
    (method, uri, sent): (&str, &str, Option<Value>),
) {
    let before = list_revision(data);
    let held = hold_the_records(instance);
    tokio::select! {
        answer = browser.ask(method, uri, sent) => panic!("answered: {}", answer.status()),
        () = until("the list is saved", || list_revision(data) > before) => {}
    }
    drop(held);
}

fn entries(data: &TempDir, id: &str) -> Vec<String> {
    let about = |entry: &Value| entry["vault"]["vault_id"] == *id;
    let action = |entry: Value| entry["action"].as_str().expect("action").to_string();
    activity(data)
        .into_iter()
        .filter(about)
        .map(action)
        .collect()
}

fn revision_of(data: &TempDir) -> String {
    format!("expected_registry_revision={}", list_revision(data))
}

#[tokio::test]
async fn a_saved_change_is_taken_over_when_its_caller_hangs_up() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (bob, mut ann) = {
        let (bob, _) = joined(&instance, &mut admin, "bob").await;
        (bob, joined(&instance, &mut admin, "ann").await.1)
    };
    let runs = |id: &str| instance.vault(id.parse().expect("an ID"));

    let sent = adding(&data, "Garden", json!({ "type": "new_folder" }));
    let add = ("POST", "/api/v1/vaults", Some(sent));
    hang_up_on(&data, &instance, &mut ann, add).await;
    let listed = read_list(&data);
    let id = listed.keys().next().expect("a Vault").clone();
    until("the new Vault runs", || runs(&id).is_some()).await;
    assert_eq!(entries(&data, &id), ["vault_added"]);
    assert_eq!(names(&listing(&mut ann).await["vaults"]), ["Garden"]);
    let uri = vault_uri(&id);

    let mut sent = adding(&data, "Allotment", json!({ "type": "local" }));
    sent["exclude_patterns"] = json!(["Compost/"]);
    hang_up_on(&data, &instance, &mut ann, ("PATCH", &uri, Some(sent))).await;
    let is_edited = || {
        runs(&id).is_some_and(|vault| {
            let vault = vault.definition();
            vault.name() == "Allotment" && vault.exclude_patterns() == ["Compost/"]
        })
    };
    until("it runs as it was edited", is_edited).await;
    let recorded = ["vault_added", "vault_renamed", "vault_settings_changed"];
    assert_eq!(entries(&data, &id), recorded);

    let off = format!("{uri}/disable?{}", revision_of(&data));
    hang_up_on(&data, &instance, &mut ann, ("POST", &off, None)).await;
    until("it stopped", || runs(&id).is_none()).await;
    let on = format!("{uri}/enable?{}", revision_of(&data));
    hang_up_on(&data, &instance, &mut ann, ("POST", &on, None)).await;
    until("it runs again", || runs(&id).is_some()).await;
    let turned = ["vault_turned_off", "vault_turned_on"];
    assert_eq!(entries(&data, &id)[3..], turned);

    // It ends the sharing too.
    let share = format!("{uri}/access/{bob}");
    let to_read = json!({ "level": "read" });
    let shared = came_to(&mut ann, "PUT", &share, Some(to_read)).await;
    assert_eq!(shared.0, 204, "{shared:?}");
    let gone = format!("{uri}?{}", revision_of(&data));
    hang_up_on(&data, &instance, &mut ann, ("DELETE", &gone, None)).await;
    until("it stopped", || runs(&id).is_none()).await;
    let ended = ["vault_shared", "vault_removed", "vault_sharing_stopped"];
    until("its removal is recorded", || {
        entries(&data, &id).len() == 5 + ended.len()
    })
    .await;
    assert_eq!(entries(&data, &id)[5..], ended);

    // The removal goes on a moment after its last entry, and nobody brings the
    // Vault back before it ends.
    let held = || instance.is_held(id.parse().expect("an ID"));
    until("its removal has ended", || !held()).await;
    let back = format!("/api/v1/removed-vaults/{id}/bring-back");
    let at = json!({ "expected_registry_revision": list_revision(&data) });
    hang_up_on(&data, &instance, &mut admin, ("POST", &back, Some(at))).await;
    until("it is back", || runs(&id).is_some()).await;
    assert_eq!(entries(&data, &id)[8..], ["vault_brought_back"]);

    // And one that is refused changes nothing.
    let (list, record) = (read_list(&data), activity(&data).len());
    let mut late = adding(&data, "Late", json!({ "type": "local" }));
    late["expected_registry_revision"] = json!(1);
    let came = came_to(&mut ann, "PATCH", &uri, Some(late)).await;
    assert_eq!(came, (409, "registry_revision_conflict".to_string()));
    assert_eq!(read_list(&data), list);
    assert_eq!(activity(&data).len(), record);
    instance.stop().await;
}

/// The Vaults in the list on disk.
pub(super) fn read_list(data: &TempDir) -> serde_json::Map<String, Value> {
    let listed = std::fs::read(state_file(data, "vaults.json")).expect("the list");
    let listed: Value = serde_json::from_slice(&listed).expect("json");
    listed["vaults"].as_object().expect("Vaults").clone()
}

/// The record cannot be added to until this is dropped, so nothing that has to
/// be on it is saved.
#[must_use]
pub(super) struct BrokenRecord(std::path::PathBuf);

impl BrokenRecord {
    pub(super) fn of(data: &TempDir) -> Self {
        let record = state_file(data, "activity.jsonl");
        std::fs::rename(&record, record.with_extension("away")).expect("away");
        std::fs::create_dir(&record).expect("in its place");
        Self(record)
    }
}

impl Drop for BrokenRecord {
    fn drop(&mut self) {
        std::fs::remove_dir(&self.0).expect("removed");
        std::fs::rename(self.0.with_extension("away"), &self.0).expect("back");
    }
}

#[tokio::test]
async fn a_vault_whose_owner_cannot_be_saved_stops_running_too() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let old = add_by_name(&data, &mut admin, "Old").await;

    let held = hold_the_records(&instance);
    let before = list_revision(&data);
    let sent = adding(&data, "Garden", json!({ "type": "new_folder" }));
    let mut add = Box::pin(ann.ask("POST", "/api/v1/vaults", Some(sent)));
    tokio::select! {
        answer = &mut add => panic!("answered: {}", answer.status()),
        () = until("the list is saved", || list_revision(&data) > before) => {}
    }
    let listed = read_list(&data);
    let garden = (listed.iter()).find(|(_, vault)| vault["name"] == "Garden");
    let garden: VaultId = garden.expect("listed").0.parse().expect("an ID");

    // Another change starts whatever is on the list.
    let gone = format!("{}?{}", vault_uri(&id_of(&old)), revision_of(&data));
    let mut remove = Box::pin(admin.ask("DELETE", &gone, None));
    tokio::select! {
        answer = &mut remove => panic!("answered: {}", answer.status()),
        () = until("it runs", || instance.vault(garden).is_some()) => {}
    }
    let broken = BrokenRecord::of(&data);
    drop(held);
    let (added, _) = tokio::join!(add, remove);
    drop(broken);
    assert!(!added.status().is_success(), "{}", added.status());
    assert!(instance.vault(garden).is_none());
    assert!(!read_list(&data).contains_key(&garden.to_string()));
    assert!(!data.path().join("people/ann/Garden").exists());
    assert!(!state_file(&data, "vaults-being-added.json").exists());
    instance.stop().await;
}

/// Ask while nothing can be saved and hang up. Once the save has begun, no
/// caller stops it, and the rest has to follow.
async fn hang_up_while_it_waits(
    instance: &TestInstance,
    browser: &mut Browser,
    (method, uri, sent): (&str, &str, Value),
) {
    let held = hold_the_records(instance);
    let asked = tokio::time::timeout(A_MOMENT, browser.ask(method, uri, Some(sent))).await;
    assert!(asked.is_err(), "answered: {asked:?}");
    drop(held);
}

#[tokio::test]
async fn open_pages_and_agents_hear_of_a_change_whose_caller_hung_up() {
    let mut here = shared_with_homes().await;
    let (key, _) = here.anns(asked("Gardener", "manage")).await;
    let share = format!("{}/access/{}", vault_uri(&here.diary), here.ann_id);
    let changes = [
        ("PUT", share.clone(), json!({ "level": "read" })),
        ("DELETE", share, json!({})),
        (
            "POST",
            "/api/v1/groups".to_string(),
            json!({ "name": "Us" }),
        ),
        (
            "PUT",
            format!("/api/v1/people/{}/sign-in-name", here.ann_id),
            json!({ "sign_in_name": "Anna" }),
        ),
    ];
    for (method, uri, sent) in changes {
        let mut pages = here.instance.vaults().subscribe_revisions();
        // Nothing else has news.
        while tokio::time::timeout(A_MOMENT, pages.changed())
            .await
            .is_ok()
        {}
        hang_up_while_it_waits(&here.instance, &mut here.admin, (method, &uri, sent)).await;
        let heard = tokio::time::timeout(Duration::from_secs(20), pages.changed()).await;
        assert!(heard.is_ok(), "no page heard of {method} {uri}");
    }

    let own = format!("/api/v1/me/agent-keys/{key}");
    for (method, sent) in [
        ("PATCH", json!({ "name": "Digger" })),
        ("DELETE", json!({})),
    ] {
        let mut agents = here.instance.told_agents();
        hang_up_while_it_waits(&here.instance, &mut here.ann, (method, &own, sent)).await;
        let heard = tokio::time::timeout(Duration::from_secs(20), agents.recv()).await;
        assert!(heard.is_ok(), "no agent heard of {method}");
    }
    here.instance.stop().await;
}

/// An edit or a deletion waits for the whole removal, also once the Vault no
/// longer runs.
#[tokio::test]
async fn whoever_waits_for_a_removed_vault_waits_for_the_whole_removal() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let garden = add_by_name(&data, &mut admin, "Garden").await;
    let id: VaultId = id_of(&garden).parse().expect("an ID");
    let held = hold_the_records(&instance);
    let gone = format!("{}?{}", vault_uri(&id_of(&garden)), revision_of(&data));
    let mut remove = Box::pin(admin.ask("DELETE", &gone, None));
    tokio::select! {
        answer = &mut remove => panic!("answered: {}", answer.status()),
        () = until("it stopped", || instance.vault(id).is_none()) => {}
    }
    let vaults = instance.vaults().clone();
    let waits = vaults.wait_for_retired(id);
    tokio::pin!(waits);
    assert!(tokio::time::timeout(A_MOMENT, &mut waits).await.is_err());
    drop(held);
    let (removed, ()) = tokio::join!(remove, waits);
    assert_eq!(removed.status(), StatusCode::OK);
    instance.stop().await;
}

/// The list says that the Vault is off, and the running Vaults do not know it
/// yet: its last change is still going on in the folder.
#[tokio::test]
async fn an_edit_waits_for_a_vault_that_was_turned_off_a_moment_ago() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let garden = add_by_name(&data, &mut ann, "Garden").await;
    let id: VaultId = id_of(&garden).parse().expect("an ID");
    let uri = vault_uri(&id_of(&garden));
    let mut elsewhere = Browser::at(&instance, "192.168.1.20", FIREFOX);
    elsewhere.cookies = ann.cookies.clone();

    let changing = instance.running_vault(id).acquire_mutation().await;
    let changing = changing.expect("the Vault runs");
    let held = hold_the_records(&instance);
    let before = list_revision(&data);
    let off = format!("{uri}/disable?{}", revision_of(&data));
    let mut turning_off = Box::pin(came_to(&mut ann, "POST", &off, None));
    tokio::select! {
        answer = &mut turning_off => panic!("answered: {answer:?}"),
        () = until("the list is saved", || list_revision(&data) > before) => {}
    }

    let is_off = list_revision(&data);
    let history = json!({ "type": "existing_git", "mode": "local_history" });
    let mut sent = adding(&data, "Garden", history);
    sent["confirm_identity_change"] = json!(true);
    let mut edit = Box::pin(came_to(&mut elsewhere, "PATCH", &uri, Some(sent)));
    for held in [Some(held), None] {
        // The second time round the record is free again.
        let both = async { tokio::join!(&mut edit, &mut turning_off) };
        let waits = tokio::time::timeout(A_MOMENT, both).await;
        assert!(waits.is_err(), "it did not wait: {waits:?}");
        assert_eq!(list_revision(&data), is_off, "the edit was saved");
        drop(held);
    }
    drop(changing);
    let (edited, turned_off) = tokio::join!(edit, turning_off);
    assert_eq!((edited.0, turned_off.0), (200, 200));
    instance.stop().await;
}

/// Whoever gives up waiting leaves no folder behind.
#[tokio::test]
async fn an_edit_nobody_waits_for_any_more_still_ends() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let garden = add_by_name(&data, &mut admin, "Garden").await;
    let id: VaultId = id_of(&garden).parse().expect("an ID");
    let uri = vault_uri(&id_of(&garden));
    let mut elsewhere = Browser::at(&instance, "192.168.1.20", FIREFOX);
    elsewhere.cookies = admin.cookies.clone();

    let changing = instance.running_vault(id).acquire_mutation().await;
    let before = list_revision(&data);
    let off = format!("{uri}/disable?{}", revision_of(&data));
    let mut turning_off = Box::pin(came_to(&mut admin, "POST", &off, None));
    tokio::select! {
        answer = &mut turning_off => panic!("answered: {answer:?}"),
        () = until("the list is saved", || list_revision(&data) > before) => {}
    }
    let mut sent = adding(&data, "Notes", from_git("https://example.invalid/a.git"));
    sent["confirm_identity_change"] = json!(true);
    let asking = elsewhere.ask("PATCH", &uri, Some(sent));
    let asked = tokio::time::timeout(A_MOMENT, asking).await;
    assert!(asked.is_err(), "answered: {asked:?}");
    drop(changing);
    assert_eq!(turning_off.await.0, 200);

    let folder = data.path().join("people").join(FIRST_ADMIN).join("Notes");
    let is_on_it = || {
        let on = read_list(&data)[&id.to_string()]["source"]["repository_path"].clone();
        on.as_str()
            .is_some_and(|on| std::path::Path::new(on).ends_with("Robin/Notes"))
    };
    until("the edit is saved", is_on_it).await;
    assert!(folder.is_dir());
    instance.stop().await;
}
