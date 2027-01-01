//! What an admin does about the Vaults of others: bring back what was removed,
//! delete its files, and give a Vault to someone else.

use super::home_folders::with_a_people_folder;
use super::managing::{invite, joined, last_entries, own_id, removal};
use super::own_page::{Browser, FIREFOX, begun};
use super::own_vaults::{add_by_name, adding, id_of, list_revision, vault_uri};
use super::vault_access::{came_to, listing, names, share};
use super::*;
use std::path::Path;

async fn remove(data: &TempDir, browser: &mut Browser, id: &str) {
    let uri = format!(
        "{}?expected_registry_revision={}",
        vault_uri(id),
        list_revision(data)
    );
    let came = came_to(browser, "DELETE", &uri, None).await;
    assert_eq!(came.0, 200, "{came:?}");
}

async fn removed(admin: &mut Browser) -> Vec<Value> {
    let answer = admin.ask("GET", "/api/v1/removed-vaults", None).await;
    let status = answer.status();
    let listed = body(answer).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["vaults"].as_array().expect("vaults").clone()
}

fn bring_back(id: &str) -> String {
    format!("/api/v1/removed-vaults/{id}/bring-back")
}

fn delete_files(id: &str) -> String {
    format!("/api/v1/removed-vaults/{id}/delete-files")
}

fn at_revision(data: &TempDir) -> Option<Value> {
    Some(json!({ "expected_registry_revision": list_revision(data) }))
}

fn to(data: &TempDir, person: &str) -> Option<Value> {
    Some(json!({
        "expected_registry_revision": list_revision(data),
        "person_id": person,
    }))
}

fn owner(id: &str) -> String {
    format!("{}/owner", vault_uri(id))
}

fn note(folder: &Path, name: &str) {
    std::fs::write(folder.join(name), format!("# {name}\n")).expect("note");
}

#[tokio::test]
async fn a_removed_vault_keeps_its_files_and_comes_back_to_its_owner() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, mut ben) = joined(&instance, &mut admin, "ben").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let folder = data.path().join("people/ann/Garden");
    note(&folder, "Plan.md");
    assert_eq!(
        share(&mut ann, &garden, &ben_id, "read").await,
        StatusCode::NO_CONTENT
    );

    remove(&data, &mut ann, &garden).await;
    let entries = last_entries(&data, 2);
    assert_eq!(entries[0]["action"], "vault_removed");
    assert_eq!(entries[0]["actor"], "ann");
    assert_eq!(entries[1]["action"], "vault_sharing_stopped");
    assert!(folder.join("Plan.md").is_file());
    for browser in [&mut ann, &mut ben, &mut admin] {
        let seen = listing(browser).await;
        assert_eq!(names(&seen["vaults"]), Vec::<&str>::new());
    }

    // Only an admin hears of it, and brings it back.
    for (method, uri) in [
        ("GET", "/api/v1/removed-vaults".to_string()),
        ("POST", bring_back(&garden)),
        ("POST", delete_files(&garden)),
    ] {
        let sent = match method {
            "GET" => None,
            _ => at_revision(&data),
        };
        assert_eq!(
            came_to(&mut ann, method, &uri, sent).await,
            (403, "not_an_admin".to_string()),
            "{uri}"
        );
    }
    let listed = removed(&mut admin).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "Garden");
    assert_eq!(listed[0]["owner"]["sign_in_name"], "ann");
    assert_eq!(listed[0]["folder_present"], true);

    let answer = admin
        .ask("POST", &bring_back(&garden), at_revision(&data))
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(removed(&mut admin).await.len(), 0);
    assert_eq!(names(&listing(&mut ann).await["vaults"]), ["Garden"]);
    assert_eq!(
        names(&listing(&mut ben).await["vaults"]),
        Vec::<&str>::new(),
        "what it was shared as does not come back"
    );
    let entry = &last_entries(&data, 1)[0];
    assert_eq!(entry["action"], "vault_brought_back");
    assert_eq!(entry["actor"], FIRST_ADMIN);
    instance.stop().await;
}

#[tokio::test]
async fn a_name_or_folder_in_use_keeps_a_removed_vault_where_it_is() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    remove(&data, &mut ann, &garden).await;
    let folder = data.path().join("people/ann/Garden");
    let sent = adding(&data, "Beds", json!({ "type": "local", "path": folder }));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let beds = id_of(&body(answer).await["vault"]);
    let came = came_to(&mut admin, "POST", &bring_back(&garden), at_revision(&data)).await;
    assert_eq!(came, (409, "vault_path_overlap".to_string()));
    // Its files are those of a Vault that is there.
    admin.prove(&instance).await;
    let came = came_to(&mut admin, "POST", &delete_files(&garden), Some(json!({}))).await;
    assert_eq!(came, (409, "vault_folder_holds_another".to_string()));
    assert!(folder.is_dir());
    remove(&data, &mut admin, &beds).await;
    assert_eq!(removed(&mut admin).await.len(), 2);
    // One folder, so both are gone with it.
    let came = came_to(&mut admin, "POST", &delete_files(&garden), Some(json!({}))).await;
    assert_eq!(came.0, 204, "{came:?}");
    assert!(!folder.exists());
    assert_eq!(removed(&mut admin).await.len(), 0);
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_deletes_the_files_of_a_removed_vault_after_proving_it_is_them() {
    let data = with_a_people_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let folder = data.path().join("people/ann/Garden");
    note(&folder, "Plan.md");
    let came = came_to(&mut admin, "POST", &delete_files(&garden), Some(json!({}))).await;
    assert_ne!(came.0, 204, "it is not removed yet");
    remove(&data, &mut ann, &garden).await;

    let mut later = Browser::at(&instance, "192.168.1.20", FIREFOX);
    later.cookies = admin.cookies.clone();
    clock.advance(Duration::from_secs(16 * 60));
    let came = came_to(&mut later, "POST", &delete_files(&garden), Some(json!({}))).await;
    assert_eq!(came, (403, "proof_needed".to_string()));
    assert!(folder.join("Plan.md").is_file());

    // An earlier gift could not delete the folder it had copied.
    let was = data.path().join("people/ann/Before");
    std::fs::create_dir(&was).expect("folder");
    note(&was, "Plan.md");
    let route = crate::folder_move::Route::new(&was, &folder).expect("route");
    let on_file = serde_json::to_value(&route).expect("route");
    let aside = std::path::PathBuf::from(on_file["aside"].as_str().expect("path"));
    std::fs::rename(&was, &aside).expect("aside");
    crate::vault_registry::VaultRegistryStore::new(state_file(&data, "vaults.json"))
        .note_move(
            garden.parse().expect("id"),
            crate::vault_registry::MoveUnderWay {
                source: crate::vault_registry::VaultSource::Local { path: was },
                enabled: true,
                route,
                purpose: crate::vault_registry::Purpose::Gift {
                    new_owner: String::new(),
                    given: true,
                },
            },
        )
        .expect("noted");

    let sent = json!({ "proof": instance.next_code() });
    let came = came_to(&mut later, "POST", &delete_files(&garden), Some(sent)).await;
    assert_eq!(came.0, 204, "{came:?}");
    assert!(!folder.exists() && !aside.exists());
    assert!(!state_file(&data, "vaults-on-the-move.json").exists());
    assert!(data.path().join("people/ann").is_dir());
    assert_eq!(removed(&mut admin).await.len(), 0);
    let entry = &last_entries(&data, 1)[0];
    assert_eq!(entry["action"], "vault_files_deleted");
    assert_eq!(entry["vault"]["name"], "Garden");
    instance.stop().await;
}

#[tokio::test]
async fn a_vault_given_away_moves_and_leaves_its_old_owner_out() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, mut ben) = joined(&instance, &mut admin, "ben").await;
    let (cas_id, mut cas) = joined(&instance, &mut admin, "cas").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    note(&data.path().join("people/ann/Garden"), "Plan.md");
    for (person, level) in [(&ben_id, "read"), (&cas_id, "read_write")] {
        let shared = share(&mut ann, &garden, person, level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }

    // Giving away is an admin's, also where it is their own Vault.
    assert_eq!(
        came_to(&mut ann, "PUT", &owner(&garden), to(&data, &ben_id)).await,
        (403, "not_an_admin".to_string())
    );
    let came = came_to(&mut admin, "PUT", &owner(&garden), to(&data, &ben_id)).await;
    assert_eq!(came.0, 200, "{came:?}");

    assert!(data.path().join("people/ben/Garden/Plan.md").is_file());
    assert!(!data.path().join("people/ann/Garden").exists());
    assert_eq!(
        names(&listing(&mut ann).await["vaults"]),
        Vec::<&str>::new()
    );
    let bens = listing(&mut ben).await["vaults"][0].clone();
    assert_eq!(bens["access"]["level"], "owner");
    assert_eq!(bens["enabled"], true);
    let shared_with = bens["access"]["shared_with"].as_array().expect("list");
    assert_eq!(shared_with.len(), 1, "{bens}");
    assert_eq!(
        listing(&mut cas).await["vaults"][0]["access"]["level"],
        "read_write"
    );
    let entry = &last_entries(&data, 2)[0];
    assert_eq!(entry["action"], "vault_given_away");
    assert_eq!(entry["actor"], FIRST_ADMIN);
    assert_eq!(entry["person"], "ben");

    // The new owner can let the old one back in.
    assert_eq!(
        share(&mut ben, &garden, &ann_id, "read").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(names(&listing(&mut ann).await["vaults"]), ["Garden"]);
    instance.stop().await;
}

#[tokio::test]
async fn a_gift_that_cannot_be_made_changes_nothing() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, _) = joined(&instance, &mut admin, "ben").await;
    let (new_id, _) = invite(&mut admin, "new").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let folder = data.path().join("people/ann/Garden");
    note(&folder, "Plan.md");
    std::fs::create_dir(data.path().join("people/ben/garden")).expect("taken");

    for (person, status, code) in [
        (&ben_id, 409, "vault_folder_taken"),
        (&ann_id, 409, "owns_the_vault"),
        (&new_id, 409, "not_joined"),
        (&"nobody".to_string(), 404, "person_not_found"),
    ] {
        let came = came_to(&mut admin, "PUT", &owner(&garden), to(&data, person)).await;
        assert_eq!(came, (status, code.to_string()));
    }
    std::fs::remove_dir(data.path().join("people/ben/garden")).expect("free");

    // Part of a repository someone else made, which the move would tear.
    let repository = git2::Repository::init(data.path().join("vault/all")).expect("repository");
    let part = data.path().join("vault/all/part");
    std::fs::create_dir(&part).expect("folder");
    note(&part, "Home.md");
    let mut index = repository.index().expect("index");
    index.add_path(Path::new("part/Home.md")).expect("add");
    index.write().expect("write");
    let sent = adding(&data, "Part", json!({ "type": "local", "path": part }));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let whole = id_of(&body(answer).await["vault"]);
    let came = came_to(&mut admin, "PUT", &owner(&whole), to(&data, &ben_id)).await;
    assert_eq!(came, (409, "vault_is_part_of_a_repository".to_string()));
    // So its files stay as well.
    remove(&data, &mut admin, &whole).await;
    admin.prove(&instance).await;
    let came = came_to(&mut admin, "POST", &delete_files(&whole), Some(json!({}))).await;
    assert_eq!(came, (409, "vault_is_part_of_a_repository".to_string()));

    assert!(part.join("Home.md").is_file());
    assert!(folder.join("Plan.md").is_file());
    let anns = listing(&mut ann).await["vaults"][0].clone();
    assert_eq!(anns["access"]["level"], "owner");
    assert_eq!(anns["enabled"], true);
    instance.stop().await;
}

#[tokio::test]
async fn without_a_people_folder_nothing_is_given_away() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (ben_id, _) = joined(&instance, &mut admin, "ben").await;
    let bikes = data.path().join("vault/bikes");
    std::fs::create_dir_all(&bikes).expect("folder");
    let sent = adding(&data, "Bikes", json!({ "type": "local", "path": bikes }));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let id = id_of(&body(answer).await["vault"]);
    let came = came_to(&mut admin, "PUT", &owner(&id), to(&data, &ben_id)).await;
    assert_eq!(came, (409, "no_people_folder".to_string()));
    assert!(bikes.is_dir());
    instance.stop().await;
}

#[tokio::test]
async fn a_clone_kept_in_the_state_folder_moves_out_of_it_whole() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let source = json!({
        "type": "managed_git", "repository_url": "https://example.invalid/a.git",
        "mode": "pull_only",
    });
    let sent = adding(&data, "Notes", source);
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let notes = id_of(&body(answer).await["vault"]);
    // The browser holds the server it talks to, and with it the clone.
    let cookies = std::mem::take(&mut admin.cookies);
    drop(admin);
    instance.stop().await;
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    let clone = data.path().join("state/vaults").join(&notes);
    std::fs::create_dir_all(clone.join("repository/.git")).expect("clone");
    note(&clone.join("repository"), "Home.md");

    let instance = start(&data, &stopped_clock()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.cookies = cookies;
    let (ben_id, mut ben) = joined(&instance, &mut admin, "ben").await;
    let came = came_to(&mut admin, "PUT", &owner(&notes), to(&data, &ben_id)).await;
    assert_eq!(came.0, 200, "{came:?}");
    assert!(data.path().join("people/ben/Notes/Home.md").is_file());
    assert!(!clone.join("repository").exists());
    let bens = listing(&mut ben).await["vaults"][0].clone();
    assert_eq!(bens["downloaded"], true, "{bens}");
    assert_eq!(bens["source"]["type"], "existing_git");
    instance.stop().await;
}

#[tokio::test]
async fn removing_a_person_leaves_their_vaults_for_the_admins() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, mut ben) = joined(&instance, &mut admin, "ben").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let beds = id_of(&add_by_name(&data, &mut ann, "Beds").await);
    remove(&data, &mut ann, &beds).await;
    admin.prove(&instance).await;
    let came = came_to(&mut admin, "POST", &removal(&ann_id), Some(json!({}))).await;
    assert!((200..300).contains(&came.0), "{came:?}");

    assert!(data.path().join("people/ann/Garden").is_dir());
    let seen = listing(&mut admin).await;
    assert_eq!(names(&seen["unreadable_vaults"]), ["Garden"]);
    assert!(seen["unreadable_vaults"][0]["access"]["owner"].is_null());
    assert!(removed(&mut admin).await[0]["owner"].is_null());
    let came = came_to(&mut admin, "POST", &bring_back(&beds), at_revision(&data)).await;
    assert_eq!(came.0, 200, "{came:?}");

    let came = came_to(&mut admin, "PUT", &owner(&garden), to(&data, &ben_id)).await;
    assert_eq!(came.0, 200, "{came:?}");
    assert_eq!(names(&listing(&mut ben).await["vaults"]), ["Garden"]);
    // An admin can keep one.
    let me = own_id(&mut admin).await;
    let came = came_to(&mut admin, "PUT", &owner(&beds), to(&data, &me)).await;
    assert_eq!(came.0, 200, "{came:?}");
    assert_eq!(names(&listing(&mut admin).await["vaults"]), ["Beds"]);
    instance.stop().await;
}

#[tokio::test]
async fn files_inside_a_vault_that_is_there_are_not_deleted() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let around = data.path().join("vault/around");
    let inside = around.join("inside");
    std::fs::create_dir_all(&inside).expect("folder");
    note(&inside, "Plan.md");
    let sent = adding(&data, "Inside", json!({ "type": "local", "path": inside }));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let first = id_of(&body(answer).await["vault"]);
    remove(&data, &mut admin, &first).await;
    let sent = adding(&data, "Around", json!({ "type": "local", "path": around }));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    assert_eq!(answer.status(), StatusCode::CREATED);

    admin.prove(&instance).await;
    let came = came_to(&mut admin, "POST", &delete_files(&first), Some(json!({}))).await;
    assert_eq!(came, (409, "vault_folder_holds_another".to_string()));
    assert!(inside.join("Plan.md").is_file());
    instance.stop().await;
}

#[tokio::test]
async fn whoever_a_removed_vault_was_shared_with_stays_out_whatever_is_on_file() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, ben) = joined(&instance, &mut admin, "ben").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let shared = share(&mut ann, &garden, &ben_id, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    let on_file = std::fs::read(state_file(&data, "vault-access.json")).expect("access");
    remove(&data, &mut ann, &garden).await;
    // As a stop just after the removal leaves it.
    let (admins, bens) = (admin.cookies.clone(), ben.cookies.clone());
    drop((admin, ann, ben));
    instance.stop().await;
    std::fs::write(state_file(&data, "vault-access.json"), on_file).expect("access");

    let instance = start(&data, &stopped_clock()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.cookies = admins;
    let mut ben = Browser::at(&instance, "192.168.1.20", FIREFOX);
    ben.cookies = bens;
    let came = came_to(&mut admin, "POST", &bring_back(&garden), at_revision(&data)).await;
    assert_eq!(came.0, 200, "{came:?}");
    assert_eq!(
        names(&listing(&mut ben).await["vaults"]),
        Vec::<&str>::new()
    );
    let said: Vec<_> = last_entries(&data, 2)
        .iter()
        .map(|entry| entry["action"].clone())
        .collect();
    assert_eq!(said, ["vault_brought_back", "vault_sharing_stopped"]);
    instance.stop().await;
}

#[tokio::test]
async fn a_vault_given_to_someone_it_was_shared_with_ends_that_on_the_record() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben_id, _) = joined(&instance, &mut admin, "ben").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let shared = share(&mut ann, &garden, &ben_id, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    let came = came_to(&mut admin, "PUT", &owner(&garden), to(&data, &ben_id)).await;
    assert_eq!(came.0, 200, "{came:?}");
    let entries = last_entries(&data, 2);
    assert_eq!(entries[0]["action"], "vault_given_away");
    assert_eq!(entries[1]["action"], "vault_sharing_stopped");
    assert_eq!(entries[1]["person"], "ben");
    instance.stop().await;
}

#[tokio::test]
async fn a_removed_vault_whose_folder_is_gone_can_leave_the_list() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    remove(&data, &mut ann, &garden).await;
    let uri = format!("/api/v1/removed-vaults/{garden}");
    let came = came_to(&mut admin, "DELETE", &uri, None).await;
    assert_eq!(came, (409, "vault_folder_is_there".to_string()));
    std::fs::remove_dir(data.path().join("people/ann/Garden")).expect("remove");
    let came = came_to(&mut ann, "DELETE", &uri, None).await;
    assert_eq!(came, (403, "not_an_admin".to_string()));
    let came = came_to(&mut admin, "DELETE", &uri, None).await;
    assert_eq!(came.0, 204, "{came:?}");
    assert_eq!(removed(&mut admin).await.len(), 0);
    let entry = &last_entries(&data, 1)[0];
    assert_eq!(entry["action"], "vault_forgotten");
    assert_eq!(entry["vault"]["name"], "Garden");
    instance.stop().await;
}

/// Where a server that was giving ann's Vault to ben can have stopped.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StoppedAt {
    Copying,
    /// And somebody edited the Vault before it could be settled.
    Edited,
    FolderMoved,
    /// On a filesystem that gives a renamed folder another number.
    FolderRenumbered,
    /// And ben, who had written in it, was removed later.
    Given,
}

#[tokio::test]
async fn a_gift_the_server_stopped_in_is_settled_at_the_next_start() {
    use crate::folder_move::Route;
    use crate::vault_registry::{MoveUnderWay, Purpose, VaultRegistryStore, VaultSource};
    for stopped_at in [
        StoppedAt::Copying,
        StoppedAt::Edited,
        StoppedAt::FolderMoved,
        StoppedAt::FolderRenumbered,
        StoppedAt::Given,
    ] {
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
        let (ben_id, ben) = joined(&instance, &mut admin, "ben").await;
        let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
        let canonical = data.path().canonicalize().expect("folder").join("people");
        let place = |home: &str| canonical.join(home).join("Garden");
        note(&place("ann"), "Plan.md");
        let route = Route::new(&place("ann"), &place("ben")).expect("route");
        let on_file = std::fs::read(state_file(&data, "vault-access.json")).expect("access");
        if matches!(stopped_at, StoppedAt::Copying | StoppedAt::Edited) {
            let off = format!(
                "{}/disable?expected_registry_revision={}",
                vault_uri(&garden),
                list_revision(&data)
            );
            assert_eq!(came_to(&mut ann, "POST", &off, None).await.0, 200);
            std::fs::create_dir(&route.copying).expect("the beginning of a copy");
        } else {
            let came = came_to(&mut admin, "PUT", &owner(&garden), to(&data, &ben_id)).await;
            assert_eq!(came.0, 200, "{came:?}");
        }
        if stopped_at == StoppedAt::Given {
            std::fs::write(place("ben").join("Plan.md"), "ben's words").expect("note");
            admin.prove(&instance).await;
            let came = came_to(&mut admin, "POST", &removal(&ben_id), Some(json!({}))).await;
            assert!((200..300).contains(&came.0), "{came:?}");
        }
        let (anns, bens) = (ann.cookies.clone(), ben.cookies.clone());
        drop((admin, ann, ben));
        instance.stop().await;
        let is_moved = [StoppedAt::FolderMoved, StoppedAt::FolderRenumbered];
        if is_moved.contains(&stopped_at) {
            std::fs::write(state_file(&data, "vault-access.json"), on_file).expect("access");
        }
        VaultRegistryStore::new(state_file(&data, "vaults.json"))
            .note_move(
                garden.parse().expect("id"),
                MoveUnderWay {
                    source: VaultSource::Local {
                        path: if stopped_at == StoppedAt::Edited {
                            canonical.join("ann")
                        } else {
                            place("ann")
                        },
                    },
                    enabled: true,
                    route: route.clone(),
                    purpose: Purpose::Gift {
                        new_owner: ben_id,
                        given: stopped_at == StoppedAt::Given,
                    },
                },
            )
            .expect("noted");
        if stopped_at == StoppedAt::FolderRenumbered {
            let file = state_file(&data, "vaults-on-the-move.json");
            let noted = std::fs::read(&file).expect("moves");
            let mut noted: Value = serde_json::from_slice(&noted).expect("json");
            let number = &mut noted["vaults"][&garden]["route"]["folder"]["inode"];
            assert!(number.is_u64());
            *number = json!(1);
            std::fs::write(&file, noted.to_string()).expect("moves");
        }

        let instance = start(&data, &stopped_clock()).await;
        let (has, has_not) = if stopped_at == StoppedAt::Given {
            ("ben", "ann")
        } else {
            ("ann", "ben")
        };
        assert!(place(has).join("Plan.md").is_file(), "{stopped_at:?}");
        assert!(!place(has_not).exists(), "{stopped_at:?}");
        assert!(!route.copying.exists(), "{stopped_at:?}");
        assert!(!state_file(&data, "vaults-on-the-move.json").exists());
        if stopped_at == StoppedAt::Given {
            let kept = std::fs::read_to_string(place("ben").join("Plan.md")).expect("note");
            assert_eq!(kept, "ben's words");
            instance.stop().await;
            continue;
        }
        for (name, cookies) in [("ann", anns), ("ben", bens)] {
            let mut browser = Browser::at(&instance, "192.168.1.20", FIREFOX);
            browser.cookies = cookies;
            let seen = listing(&mut browser).await;
            if name == has {
                let is_on = stopped_at != StoppedAt::Edited;
                assert_eq!(seen["vaults"][0]["enabled"], is_on, "{stopped_at:?}");
                assert_eq!(seen["vaults"][0]["access"]["level"], "owner");
            } else {
                assert_eq!(names(&seen["vaults"]), Vec::<&str>::new());
            }
        }
        instance.stop().await;
    }
}
