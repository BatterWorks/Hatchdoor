//! What a start makes of a server that was killed while a Vault was added, or
//! while an edit made one a clone.

use super::agent_keys::*;
use super::home_folders::with_a_people_folder;
use super::managing::joined;
use super::own_page::{Browser, FIREFOX, begun};
use super::own_vaults::{NOTES, add_by_name, adding, from_git, id_of, list_revision, vault_uri};
use super::saved_changes::{BrokenRecord, hold_the_records, read_list, until};
use super::vault_access::{listing, names};
use super::*;

const NOTE: &str = "vaults-being-added.json";

fn copy_all(from: &Path, to: &Path) {
    let done = std::process::Command::new("cp")
        .args(["-a", "-T"])
        .args([from, to])
        .status()
        .expect("cp");
    assert!(done.success());
}

/// Everything on the disk of a server, as it was when the server was killed.
struct Killed {
    disk: TempDir,
}

impl Killed {
    /// Ask for a change, and keep what is on the disk once the list is saved
    /// and before anything else is.
    async fn once_saved(
        data: &TempDir,
        instance: &TestInstance,
        asks: impl Future<Output = ()>,
    ) -> Self {
        let before = list_revision(data);
        let held = hold_the_records(instance);
        tokio::pin!(asks);
        tokio::select! {
            () = &mut asks => panic!("answered"),
            () = until("the list is saved", || list_revision(data) > before) => {}
        }
        let killed = Self::now(data);
        drop(held);
        asks.await;
        killed
    }

    fn now(data: &TempDir) -> Self {
        let disk = tempfile::tempdir().expect("a folder");
        copy_all(data.path(), disk.path());
        Self { disk }
    }

    /// Put it back as the disk of a server that is no longer there.
    fn left_in(self, data: &TempDir) {
        for entry in std::fs::read_dir(data.path()).expect("folder") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                std::fs::remove_dir_all(path).expect("removed");
            } else {
                std::fs::remove_file(path).expect("removed");
            }
        }
        copy_all(self.disk.path(), data.path());
    }
}

fn is_settled(data: &TempDir) -> bool {
    !state_file(data, NOTE).exists()
}

fn added_entries(data: &TempDir) -> Vec<Value> {
    let mut entries = activity(data);
    entries.retain(|entry| entry["action"] == "vault_added");
    entries
}

fn with_cookies_of(browser: &Browser, instance: &TestInstance) -> Browser {
    let mut again = Browser::at(instance, "192.168.1.20", FIREFOX);
    again.cookies = browser.cookies.clone();
    again
}

async fn is_done(browser: &mut Browser, method: &str, uri: &str, sent: Value) {
    let answer = browser.ask(method, uri, Some(sent)).await;
    let status = answer.status();
    assert!(status.is_success(), "{status}: {}", body(answer).await);
}

#[tokio::test]
async fn a_vault_saved_before_its_owner_has_them_after_the_next_start() {
    for source in [json!({ "type": "new_folder" }), from_git(NOTES)] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
        let sent = adding(&data, "Garden", source.clone());
        let asks = is_done(&mut ann, "POST", "/api/v1/vaults", sent);
        let killed = Killed::once_saved(&data, &instance, asks).await;
        instance.stop().await;
        killed.left_in(&data);
        assert_eq!(added_entries(&data).len(), 0);
        let noted = std::fs::read(state_file(&data, NOTE)).expect("noted");

        let access = state_file(&data, "vault-access.json");
        let nobodys = std::fs::read(&access).ok();

        // The second time everything but the note had been saved, and the third
        // time the disk failed once the record had its line.
        for nth in 0..3 {
            if nth == 2 {
                match &nobodys {
                    Some(nobodys) => std::fs::write(&access, nobodys).expect("as before"),
                    None => std::fs::remove_file(&access).expect("as before"),
                }
            }
            let instance = start(&data, &stopped_clock()).await;
            assert!(is_settled(&data), "{source}");
            let seen = listing(&mut with_cookies_of(&ann, &instance)).await;
            assert_eq!(names(&seen["vaults"]), ["Garden"], "{source}");
            let garden = &seen["vaults"][0];
            assert_eq!(garden["access"]["level"], "owner");
            assert_eq!(
                garden["downloaded"] == true,
                source["type"] == "managed_git"
            );
            let entries = added_entries(&data);
            assert_eq!(entries.len(), 1, "{entries:?}");
            assert_eq!(entries[0]["actor"]["sign_in_name"], "ann");
            assert_eq!(entries[0]["vault"]["name"], "Garden");
            assert_eq!(entries[0]["way_in"], "password");
            assert!(data.path().join("people/ann/Garden").is_dir());
            instance.stop().await;
            std::fs::write(state_file(&data, NOTE), &noted).expect("noted");
        }
    }
}

#[tokio::test]
async fn a_folder_made_for_a_vault_that_was_never_saved_goes_when_nothing_is_in_it() {
    for source in [json!({ "type": "new_folder" }), from_git(NOTES)] {
        for somebody_used_it in [false, true] {
            let data = with_a_people_folder();
            let (instance, mut admin) = begun(&data, &stopped_clock()).await;
            let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
            let list = std::fs::read(state_file(&data, "vaults.json")).ok();
            let sent = adding(&data, "Garden", source.clone());
            let asks = is_done(&mut ann, "POST", "/api/v1/vaults", sent);
            let killed = Killed::once_saved(&data, &instance, asks).await;
            instance.stop().await;
            killed.left_in(&data);
            match list {
                Some(list) => std::fs::write(state_file(&data, "vaults.json"), list),
                None => std::fs::remove_file(state_file(&data, "vaults.json")),
            }
            .expect("as before the save");
            let folder = data.path().join("people/ann/Garden");
            assert!(folder.is_dir());
            if somebody_used_it {
                std::fs::write(folder.join("Mine.md"), "mine").expect("note");
            }

            let instance = start(&data, &stopped_clock()).await;
            assert!(is_settled(&data));
            assert_eq!(folder.exists(), somebody_used_it, "{source}");
            assert_eq!(folder.join("Mine.md").exists(), somebody_used_it);
            assert_eq!(added_entries(&data).len(), 0);
            // And the name is free again.
            let mut ann = with_cookies_of(&ann, &instance);
            assert_eq!(names(&listing(&mut ann).await["vaults"]), [""; 0]);
            if !somebody_used_it {
                add_by_name(&data, &mut ann, "Garden").await;
            }
            instance.stop().await;
        }
    }
}

/// A Vault in a folder an admin named, which an edit makes a clone.
#[tokio::test]
async fn a_clone_an_edit_made_counts_as_hatchdoors_own_after_a_kill() {
    for was_saved in [true, false] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let theirs = data.path().join("theirs");
        std::fs::create_dir(&theirs).expect("folder");
        std::fs::write(theirs.join("Mine.md"), "mine").expect("note");
        let source = json!({ "type": "local", "path": theirs });
        let sent = adding(&data, "Garden", source.clone());
        is_done(&mut admin, "POST", "/api/v1/vaults", sent).await;
        let id = id_of(&listing(&mut admin).await["vaults"][0]);
        let uri = vault_uri(&id);
        let off = format!(
            "{uri}/disable?expected_registry_revision={}",
            list_revision(&data)
        );
        is_done(&mut admin, "POST", &off, json!({})).await;
        let list = std::fs::read(state_file(&data, "vaults.json")).expect("the list");

        let mut edit = adding(&data, "Garden", from_git(NOTES));
        edit["confirm_identity_change"] = json!(true);
        let asks = is_done(&mut admin, "PATCH", &uri, edit);
        let killed = Killed::once_saved(&data, &instance, asks).await;
        instance.stop().await;
        killed.left_in(&data);
        if !was_saved {
            std::fs::write(state_file(&data, "vaults.json"), list).expect("as before the save");
        }
        let clone = data.path().join("people").join(FIRST_ADMIN).join("Garden");
        assert!(clone.is_dir());

        let instance = start(&data, &stopped_clock()).await;
        assert!(is_settled(&data));
        let seen = listing(&mut with_cookies_of(&admin, &instance)).await["vaults"][0].clone();
        assert_eq!(seen["downloaded"] == true, was_saved, "{seen}");
        assert_eq!(seen["access"]["level"], "owner");
        assert_eq!(clone.exists(), was_saved);
        assert!(theirs.join("Mine.md").exists());
        assert_eq!(added_entries(&data).len(), 1);
        instance.stop().await;
    }
}

#[tokio::test]
async fn a_folder_an_admin_connected_has_them_after_a_kill_and_nobody_gets_an_orphan() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (bob, mut his) = joined(&instance, &mut admin, "bob").await;
    let orphan = id_of(&add_by_name(&data, &mut his, "Orphan").await);
    let gone = json!({ "proof": instance.next_code() });
    let remove = format!("/api/v1/people/{bob}/remove");
    is_done(&mut admin, "POST", &remove, gone).await;

    let theirs = data.path().join("theirs");
    std::fs::create_dir(&theirs).expect("folder");
    let sent = adding(&data, "Theirs", json!({ "type": "local", "path": theirs }));
    let asks = is_done(&mut admin, "POST", "/api/v1/vaults", sent);
    let killed = Killed::once_saved(&data, &instance, asks).await;
    instance.stop().await;
    killed.left_in(&data);

    let instance = start(&data, &stopped_clock()).await;
    assert!(is_settled(&data));
    let seen = listing(&mut with_cookies_of(&admin, &instance)).await;
    assert_eq!(names(&seen["vaults"]), ["Theirs"]);
    let owner = &seen["vaults"][0]["access"]["owner"]["sign_in_name"];
    assert_eq!(owner, FIRST_ADMIN);
    let nobodys = &seen["unreadable_vaults"][0];
    assert_eq!(id_of(nobodys), orphan);
    assert!(nobodys["access"]["owner"].is_null(), "{nobodys}");
    assert!(theirs.is_dir());
    instance.stop().await;
}

/// What an agent added is its person's and joins the Vaults of its key. A key
/// that is gone by then adds nothing.
#[tokio::test]
async fn a_vault_an_agent_was_adding_is_its_persons_while_the_key_is_there() {
    for (key_is_there, has_a_note) in [(true, false), (false, false), (false, true)] {
        an_agent_was_adding(json!({ "type": "new_folder" }), key_is_there, has_a_note).await;
    }
}

#[tokio::test]
async fn a_clone_an_agent_was_adding_is_its_persons_while_the_key_is_there() {
    let mut in_a_subfolder = from_git(NOTES);
    in_a_subfolder["vault_subdirectory"] = json!("Notes/All");
    an_agent_was_adding(from_git(NOTES), true, false).await;
    for has_a_note in [false, true] {
        an_agent_was_adding(in_a_subfolder.clone(), false, has_a_note).await;
    }
}

async fn an_agent_was_adding(source: Value, key_is_there: bool, has_a_note: bool) {
    let mut here = shared_with_homes().await;
    let picks_one =
        json!({ "name": "Gardener", "level": "manage", "vaults": only(&[&here.family]) });
    let (id, secret) = here.anns(picks_one).await;
    let garden = adding(&here.data, "Garden", source);
    let asks = async {
        let added = here.call(&secret, "create_vault", garden).await;
        assert_eq!(came(&added), "ok");
    };
    let killed = Killed::once_saved(&here.data, &here.instance, asks).await;
    let Shared {
        data,
        instance,
        ann,
        family,
        ..
    } = here;
    instance.stop().await;
    killed.left_in(&data);
    if !key_is_there {
        let file = state_file(&data, "agent-keys.json");
        let keys = std::fs::read(&file).expect("keys");
        let mut keys: Value = serde_json::from_slice(&keys).expect("json");
        let listed = keys["keys"].as_array_mut().expect("keys");
        listed.retain(|key| key["id"] != json!(id));
        std::fs::write(&file, keys.to_string()).expect("keys");
    }

    let undone = ["vault-access.json", "agent-keys.json", NOTE]
        .map(|name| state_file(&data, name))
        .map(|file| (std::fs::read(&file).expect("on the disk"), file));
    let folder = data.path().join("people/Ann/Garden");
    if has_a_note {
        std::fs::write(folder.join("Roses.md"), "# Roses").expect("note");
    }

    // The second time the disk failed once the record had its line.
    for _ in 0..if key_is_there { 2 } else { 1 } {
        for (contents, file) in &undone {
            std::fs::write(file, contents).expect("as before");
        }
        let instance = start(&data, &stopped_clock()).await;
        assert!(is_settled(&data));
        let mut ann = with_cookies_of(&ann, &instance);
        let seen = listing(&mut ann).await["vaults"].clone();
        let mut seen = seen.as_array().expect("Vaults").iter();
        let garden = seen.find(|vault| vault["name"] == "Garden");
        assert_eq!(garden.is_some(), key_is_there);
        assert_eq!(folder.exists(), key_is_there || has_a_note);
        let Some(garden) = garden else {
            // With a note in it, it stays for the admins.
            let listed = read_list(&data);
            let is_listed = listed.values().any(|vault| vault["name"] == "Garden");
            assert_eq!(is_listed, has_a_note);
            instance.stop().await;
            return;
        };
        assert_eq!(garden["access"]["level"], "owner");
        let keys = body(ann.ask("GET", "/api/v1/me", None).await).await["agent_keys"].clone();
        let mut keys = keys.as_array().expect("keys").iter();
        let key = keys.find(|key| key["id"] == json!(id)).expect("the key");
        assert_eq!(
            key["vaults"],
            json!({ "picked": [family, garden["vault_id"]] })
        );
        let mut entries = added_entries(&data);
        entries.retain(|entry| entry["vault"]["name"] == "Garden");
        assert_eq!(entries.len(), 1, "{entries:?}");
        let entry = &entries[0];
        assert_eq!(entry["actor"]["sign_in_name"], "Ann");
        assert_eq!(entry["actor"]["key"]["name"], "Gardener");
        instance.stop().await;
    }
}

/// The Vault is at another address by now, and stays there without an owner.
#[tokio::test]
async fn a_folder_goes_also_when_its_vault_stays_for_the_admins_unless_that_is_inside() {
    let mut in_a_subfolder = from_git(NOTES);
    in_a_subfolder["vault_subdirectory"] = json!("Notes");
    for (source, is_inside) in [
        (json!({ "type": "new_folder" }), false),
        (in_a_subfolder, true),
    ] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let sent = adding(&data, "Garden", source);
        let asks = is_done(&mut admin, "POST", "/api/v1/vaults", sent);
        let killed = Killed::once_saved(&data, &instance, asks).await;
        instance.stop().await;
        killed.left_in(&data);

        let made = data.path().join(format!("people/{FIRST_ADMIN}/Garden"));
        assert!(made.is_dir());
        let now = if is_inside {
            made.join("Notes")
        } else {
            data.path().join("elsewhere")
        };
        std::fs::create_dir_all(&now).expect("folder");
        let list = state_file(&data, "vaults.json");
        let listed = std::fs::read(&list).expect("list");
        let mut listed: Value = serde_json::from_slice(&listed).expect("json");
        let vaults = listed["vaults"].as_object_mut().expect("Vaults");
        let garden = vaults.values_mut().next().expect("one");
        garden["source"] = json!({ "type": "local", "path": now });
        std::fs::write(&list, listed.to_string()).expect("list");
        its_key_has_ended(&data);

        let instance = start(&data, &stopped_clock()).await;
        assert!(is_settled(&data));
        assert_eq!(made.exists(), is_inside);
        assert!(!crate::git::home_clone::is_to_download(&made));
        assert!(now.is_dir());
        let garden = the_one_vault(&mut with_cookies_of(&admin, &instance)).await;
        assert!(garden["access"]["owner"].is_null(), "{garden}");
        instance.stop().await;
    }
}

/// As an agent leaves the note of an add, when its key is not there any more.
fn its_key_has_ended(data: &TempDir) {
    let note = state_file(data, NOTE);
    let mut noted: Value =
        serde_json::from_slice(&std::fs::read(&note).expect("noted")).expect("json");
    let vaults = noted["vaults"].as_object_mut().expect("Vaults");
    let under_way = vaults.values_mut().next().expect("one");
    under_way["added_by"]["agent_key"] = json!("gone");
    std::fs::write(&note, noted.to_string()).expect("noted");
}

/// Nobody can tell whether a folder that was there has been used since.
#[tokio::test]
async fn a_folder_an_agent_was_connecting_can_come_back_when_its_key_has_ended() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let theirs = data.path().join("theirs");
    std::fs::create_dir(&theirs).expect("folder");
    std::fs::write(theirs.join("Roses.md"), "# Roses").expect("note");
    let sent = adding(&data, "Garden", json!({ "type": "local", "path": theirs }));
    let asks = is_done(&mut admin, "POST", "/api/v1/vaults", sent);
    let killed = Killed::once_saved(&data, &instance, asks).await;
    instance.stop().await;
    killed.left_in(&data);
    its_key_has_ended(&data);

    let instance = start(&data, &stopped_clock()).await;
    assert!(is_settled(&data));
    assert!(read_list(&data).is_empty());
    assert!(theirs.join("Roses.md").is_file());
    let mut admin = with_cookies_of(&admin, &instance);
    let removed = body(admin.ask("GET", "/api/v1/removed-vaults", None).await).await;
    assert_eq!(removed["vaults"][0]["name"], "Garden", "{removed}");

    let back = format!(
        "/api/v1/removed-vaults/{}/bring-back",
        id_of(&removed["vaults"][0])
    );
    let sent = json!({ "expected_registry_revision": list_revision(&data) });
    is_done(&mut admin, "POST", &back, sent).await;
    let garden = the_one_vault(&mut admin).await;
    assert_eq!(garden["name"], "Garden");
    assert_eq!(garden["access"]["manages"], true, "{garden}");
    instance.stop().await;
}

/// An admin reads a Vault of their own, and only manages one of nobody's.
async fn the_one_vault(admin: &mut Browser) -> Value {
    let listed = listing(admin).await;
    let all = ["vaults", "unreadable_vaults"].map(|list| listed[list].as_array().cloned());
    let mut all: Vec<Value> = all.into_iter().flatten().flatten().collect();
    assert_eq!(all.len(), 1, "{listed}");
    all.remove(0)
}

/// An admin's Vault stays when they could not be saved as its owner, and the
/// next start tries again. What happened to it meanwhile stands.
#[tokio::test]
async fn an_owner_that_could_not_be_saved_is_at_the_next_start_unless_it_has_another() {
    for becomes_bobs in [false, true] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let (bob, _) = joined(&instance, &mut admin, "bob").await;
        let theirs = data.path().join("theirs");
        std::fs::create_dir(&theirs).expect("folder");
        let mut sent = adding(&data, "Garden", json!({ "type": "local", "path": theirs }));
        sent["enabled"] = json!(false);
        let broken = BrokenRecord::of(&data);
        is_done(&mut admin, "POST", "/api/v1/vaults", sent).await;
        drop(broken);
        let garden = the_one_vault(&mut admin).await;
        assert!(garden["access"]["owner"].is_null(), "{garden}");
        assert!(!is_settled(&data));

        let uri = vault_uri(&id_of(&garden));
        if becomes_bobs {
            let give = json!({
                "expected_registry_revision": list_revision(&data), "person_id": bob,
            });
            is_done(&mut admin, "PUT", &format!("{uri}/owner"), give).await;
            let gone = json!({ "proof": instance.next_code() });
            let remove = format!("/api/v1/people/{bob}/remove");
            is_done(&mut admin, "POST", &remove, gone).await;
        } else {
            let mut edit = adding(&data, "Garden", from_git(NOTES));
            edit["confirm_identity_change"] = json!(true);
            is_done(&mut admin, "PATCH", &uri, edit).await;
        }
        instance.stop().await;

        let instance = start(&data, &stopped_clock()).await;
        assert!(is_settled(&data));
        let garden = the_one_vault(&mut with_cookies_of(&admin, &instance)).await;
        let owner = &garden["access"]["owner"]["sign_in_name"];
        if becomes_bobs {
            assert!(owner.is_null(), "{garden}");
        } else {
            assert_eq!(owner, FIRST_ADMIN);
            assert_eq!(garden["downloaded"], true);
        }
        instance.stop().await;
    }
}

#[tokio::test]
async fn a_note_that_cannot_be_read_is_kept_and_stops_no_vault_from_being_added() {
    for unreadable in ["{", r#"{"schema_version":2,"vaults":{}}"#] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        instance.stop().await;
        std::fs::write(state_file(&data, NOTE), unreadable).expect("note");
        let instance = start(&data, &stopped_clock()).await;
        admin.moves_to(&instance);
        add_by_name(&data, &mut admin, "Garden").await;
        let kept = state_file(&data, "vaults-being-added.unreadable-1.json");
        assert_eq!(std::fs::read_to_string(kept).expect("kept"), unreadable);
        instance.stop().await;
    }
}
