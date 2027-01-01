//! A person adds a Vault of their own, through the assembled router of an
//! instance over a temporary people folder.

use super::home_folders::with_a_people_folder;
use super::managing::{joined, last_entries};
use super::own_page::{Browser, begun};
use super::vault_access::{came_to, listing, names};
use super::*;

/// The revision the Vault list is at.
pub(super) fn list_revision(data: &TempDir) -> u64 {
    let Ok(file) = std::fs::read(state_file(data, "vaults.json")) else {
        return 0;
    };
    let listed: Value = serde_json::from_slice(&file).expect("json");
    listed["revision"].as_u64().expect("revision")
}

pub(super) fn adding(data: &TempDir, name: &str, source: Value) -> Value {
    json!({
        "expected_registry_revision": list_revision(data),
        "name": name,
        "source": source,
    })
}

/// Add a Vault by name. The Vault as whoever added it sees it.
pub(super) async fn add_by_name(data: &TempDir, browser: &mut Browser, name: &str) -> Value {
    let sent = adding(data, name, json!({ "type": "new_folder" }));
    let answer = browser.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let status = answer.status();
    let added = body(answer).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    added["vault"].clone()
}

pub(super) fn id_of(vault: &Value) -> String {
    vault["vault_id"].as_str().expect("vault_id").to_string()
}

pub(super) fn vault_uri(id: &str) -> String {
    format!("/api/v1/vaults/{id}")
}

#[tokio::test]
async fn a_person_adds_a_vault_by_name_in_their_own_folder_and_sees_no_path() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;

    let garden = add_by_name(&data, &mut ann, "Garden").await;
    let folder = data.path().join("people/ann/Garden");
    assert!(folder.is_dir());
    assert_eq!(garden["access"]["level"], "owner");
    assert_eq!(garden["source"], json!({ "type": "local" }));
    let hers = listing(&mut ann).await.to_string();
    assert!(
        !hers.contains(data.path().to_str().expect("path")),
        "{hers}"
    );

    let added = &last_entries(&data, 1)[0];
    assert_eq!(added["action"], "vault_added");
    assert_eq!(added["actor"], "ann");
    assert_eq!(added["vault"]["name"], "Garden");

    // An admin manages it from its folder, and cannot read it.
    let theirs = listing(&mut admin).await;
    assert_eq!(names(&theirs["vaults"]), Vec::<&str>::new());
    let path = folder.canonicalize().expect("folder");
    assert_eq!(
        theirs["unreadable_vaults"][0]["source"]["path"],
        json!(path)
    );

    // The owner changes what is hers without a path either.
    let uri = vault_uri(&id_of(&garden));
    let mut renaming = adding(&data, "Allotment", json!({ "type": "local" }));
    assert_eq!(
        came_to(&mut ann, "PATCH", &uri, Some(renaming.clone()))
            .await
            .0,
        200
    );
    renaming["expected_registry_revision"] = json!(list_revision(&data));
    renaming["source"]["path"] = json!(folder);
    assert_eq!(
        came_to(&mut ann, "PATCH", &uri, Some(renaming)).await,
        (403, "vault_folder_needs_admin".to_string())
    );
    assert!(folder.is_dir(), "a rename of the Vault leaves its folder");
    instance.stop().await;
}

#[tokio::test]
async fn a_name_that_is_no_free_folder_name_adds_nothing() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let home = data.path().join("people/ann");
    std::fs::create_dir(home.join("garden")).expect("a folder that is there");
    std::fs::write(home.join("garden/Plan.md"), "beans").expect("a note");

    let new = json!({ "type": "new_folder" });
    for (name, code, status) in [
        ("Garden", "vault_folder_taken", 409),
        ("../bo", "vault_name_is_no_folder_name", 400),
        ("a/b", "vault_name_is_no_folder_name", 400),
        (".hidden", "vault_name_is_no_folder_name", 400),
        ("..", "vault_name_is_no_folder_name", 400),
    ] {
        let sent = adding(&data, name, new.clone());
        let came = came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await;
        assert_eq!(came, (status, code.to_string()), "{name}");
    }
    // Refused by the Vault list, once the folder was made: it goes again.
    let sent = json!({
        "expected_registry_revision": 40, "name": "Bees", "source": new,
    });
    let came = came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await;
    assert_eq!(came, (409, "registry_revision_conflict".to_string()));

    let kept: Vec<_> = std::fs::read_dir(&home).expect("home").collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        names(&listing(&mut ann).await["vaults"]),
        Vec::<&str>::new()
    );
    instance.stop().await;
}

#[tokio::test]
async fn without_a_people_folder_the_answer_says_what_line_to_add() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;

    let sent = adding(&data, "Garden", json!({ "type": "new_folder" }));
    for browser in [&mut ann, &mut admin] {
        let answer = browser
            .ask("POST", "/api/v1/vaults", Some(sent.clone()))
            .await;
        assert_eq!(answer.status(), StatusCode::CONFLICT);
        let refused = body(answer).await;
        assert_eq!(refused["code"], "no_people_folder");
        let line = format!("- ./people:{}", data.path().join("people").display());
        let message = refused["message"].as_str().expect("message");
        assert!(message.contains(&line), "{message}");
    }
    let git = json!({
        "type": "managed_git", "repository_url": "https://example.invalid/a.git",
        "mode": "pull_only",
    });
    let sent = adding(&data, "Garden", git);
    assert_eq!(
        came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await,
        (409, "no_people_folder".to_string())
    );
    assert!(!data.path().join("people").exists());

    let bikes = data.path().join("vault/bikes");
    std::fs::create_dir_all(&bikes).expect("folder");
    let sent = adding(&data, "Bikes", json!({ "type": "local", "path": bikes }));
    assert_eq!(
        came_to(&mut admin, "POST", "/api/v1/vaults", Some(sent))
            .await
            .0,
        201
    );
    instance.stop().await;
}

#[tokio::test]
async fn who_is_no_admin_sends_no_path_and_sees_no_folder() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let bikes = data.path().join("vault/bikes");
    std::fs::create_dir_all(&bikes).expect("folder");

    for source in [
        json!({ "type": "local", "path": bikes }),
        json!({ "type": "local", "path": data.path().join("people/ann") }),
        json!({ "type": "existing_git", "repository_path": bikes, "mode": "local_history" }),
    ] {
        let sent = adding(&data, "Bikes", source.clone());
        assert_eq!(
            came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await,
            (403, "vault_folder_needs_admin".to_string()),
            "{source}"
        );
    }
    let sent = adding(
        &data,
        "Bikes",
        json!({ "type": "new_folder", "path": bikes }),
    );
    assert_eq!(
        came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent))
            .await
            .0,
        422
    );
    for (method, sent) in [
        ("GET", None),
        ("POST", Some(json!({ "parent": "", "name": "x" }))),
    ] {
        let came = came_to(&mut ann, method, "/api/v1/folders", sent).await;
        assert_eq!(came.0, 403, "{method}");
    }

    // Turning on Local history keeps the notes where they are.
    let garden = add_by_name(&data, &mut ann, "Garden").await;
    let uri = vault_uri(&id_of(&garden));
    let off = format!(
        "{uri}/disable?expected_registry_revision={}",
        list_revision(&data)
    );
    assert_eq!(came_to(&mut ann, "POST", &off, None).await.0, 200);
    let mut history = adding(
        &data,
        "Garden",
        json!({ "type": "existing_git", "mode": "local_history" }),
    );
    history["confirm_identity_change"] = json!(true);
    assert_eq!(came_to(&mut ann, "PATCH", &uri, Some(history)).await.0, 200);
    assert!(data.path().join("people/ann/Garden/.git").is_dir());
    instance.stop().await;
}

#[tokio::test]
async fn the_people_folder_and_a_home_folder_are_no_vaults() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    for place in ["people", "people/Robin", "people/nobody"] {
        let path = data.path().join(place);
        std::fs::create_dir_all(&path).expect("folder");
        let sent = adding(&data, "All", json!({ "type": "local", "path": path }));
        assert_eq!(
            came_to(&mut admin, "POST", "/api/v1/vaults", Some(sent)).await,
            (400, "vault_folder_is_a_home".to_string()),
            "{place}"
        );
    }
    // A folder inside a home folder is one an admin can connect.
    let old = data.path().join("people/nobody/Old");
    std::fs::create_dir(&old).expect("folder");
    let sent = adding(&data, "Old", json!({ "type": "local", "path": old }));
    assert_eq!(
        came_to(&mut admin, "POST", "/api/v1/vaults", Some(sent))
            .await
            .0,
        201
    );
    instance.stop().await;
}

/// A repository on disk with one commit on `main`, holding `Home.md`.
pub(super) fn remote(data: &TempDir, text: &str) -> String {
    let folder = data.path().join("remotes").join(text);
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("Home.md"), text).expect("note");
    let repository = git2::Repository::init(&folder).expect("repository");
    let mut index = repository.index().expect("index");
    index
        .add_path(std::path::Path::new("Home.md"))
        .expect("add");
    let tree = index.write_tree().expect("tree");
    let tree = repository.find_tree(tree).expect("tree");
    let who = git2::Signature::now("Test", "test@example.com").expect("signature");
    repository
        .commit(Some("refs/heads/main"), &who, &who, "first", &tree, &[])
        .expect("commit");
    repository.set_head("refs/heads/main").expect("head");
    folder.display().to_string()
}

pub(super) fn from_git(url: &str) -> Value {
    json!({ "type": "managed_git", "repository_url": url, "mode": "two_way" })
}

pub(super) const NOTES: &str = "https://example.invalid/notes.git";

/// What the first turn of the Vault does, from a remote on this disk.
pub(super) fn downloaded(folder: &std::path::Path, url: &str) {
    crate::git::home_clone::download(&crate::git::home_clone::FirstDownload {
        repository: folder,
        repository_url: url,
        branch: None,
        vault_subdirectory: None,
        credentials: None,
    })
    .expect("download");
}

#[tokio::test]
async fn a_git_address_is_cloned_into_the_home_folder_of_whoever_gives_it() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;

    for (browser, home) in [(&mut ann, "ann"), (&mut admin, FIRST_ADMIN)] {
        let name = format!("Notes of {home}");
        let mut sent = adding(&data, &name, from_git(NOTES));
        sent["https_credentials"] = json!({ "username": "ann", "token": "s3cret" });
        let answer = browser.ask("POST", "/api/v1/vaults", Some(sent)).await;
        let status = answer.status();
        let added = body(answer).await["vault"].clone();
        assert_eq!(status, StatusCode::CREATED, "{added}");
        assert_eq!(added["access"]["level"], "owner");
        assert_eq!(added["downloaded"], true);
        assert_eq!(added["source"]["type"], "existing_git");
        assert_eq!(added["source"]["repository_url"], NOTES);
        assert_eq!(added["credential_configured"], true);
        // There is nothing to read or to write in before the download.
        assert_eq!(added["local_content"], "unavailable");
        assert_eq!(added["capabilities"]["mutate"], false);
        assert!(data.path().join("people").join(home).join(&name).is_dir());
        assert_eq!(
            added["source"]["repository_path"].is_null(),
            home == "ann",
            "{added}"
        );
    }

    let sent = adding(&data, "Notes", from_git("http://example.invalid/a.git"));
    let came = came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await;
    assert_eq!(came, (400, "invalid_vault_definition".to_string()));
    assert!(!data.path().join("people/ann/Notes").exists());
    instance.stop().await;
}

#[tokio::test]
async fn without_a_people_folder_an_admins_import_goes_where_it_went() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let sent = adding(&data, "Notes", from_git(NOTES));
    let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let added = body(answer).await["vault"].clone();
    assert_eq!(added["source"]["type"], "managed_git", "{added}");
    assert!(added.get("downloaded").is_none());
    instance.stop().await;
}

#[tokio::test]
async fn another_git_address_sets_the_old_clone_aside() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let sent = adding(&data, "Notes", from_git(NOTES));
    let answer = ann.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let notes = body(answer).await["vault"].clone();
    let uri = vault_uri(&id_of(&notes));
    let folder = data.path().join("people/ann/Notes");
    let off = format!(
        "{uri}/disable?expected_registry_revision={}",
        list_revision(&data)
    );
    let came = came_to(&mut ann, "POST", &off, None).await;
    assert_eq!(came.0, 200, "{came:?}");
    downloaded(&folder, &remote(&data, "porridge"));
    std::fs::write(folder.join("New.md"), "not on the remote").expect("note");

    let mut moving = adding(&data, "Notes", notes["source"].clone());
    moving["source"]["repository_url"] = json!("https://example.invalid/other.git");
    moving["confirm_identity_change"] = json!(true);
    let answer = ann.ask("PATCH", &uri, Some(moving)).await;
    let status = answer.status();
    let moved = body(answer).await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let kept = moved["retired_checkout"].clone();
    assert_eq!(kept["committed"], true, "{moved}");
    assert_eq!(moved["vault"]["downloaded"], true);

    assert!(!folder.join("Home.md").exists());
    let asides = data.path().join("state/vaults").join(id_of(&notes));
    let aside = std::fs::read_dir(asides.join("retired-checkouts"))
        .expect("set aside")
        .next()
        .expect("one")
        .expect("entry")
        .path();
    assert!(aside.join("repository/New.md").is_file());
    instance.stop().await;
}

async fn home_folders(browser: &mut Browser) -> Value {
    browser.page().await["home_folders"].clone()
}

#[tokio::test]
async fn the_own_page_says_whether_there_are_home_folders_and_what_is_missing() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let volume = format!("- ./people:{}", data.path().join("people").display());
    assert_eq!(
        home_folders(&mut admin).await,
        json!({ "ready": false, "to_add": { "volume": volume } })
    );
    assert_eq!(home_folders(&mut ann).await, json!({ "ready": false }));
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    assert_eq!(home_folders(&mut ann).await, json!({ "ready": true }));
    instance.stop().await;
}

#[tokio::test]
async fn a_vault_from_before_in_the_place_of_home_folders_goes_first() {
    let data = with_a_people_folder();
    let old = data.path().join("people/journal");
    std::fs::create_dir(&old).expect("folder");
    let listed = crate::vault_registry::VaultRegistryStore::new(state_file(&data, "vaults.json"))
        .add(
            0,
            crate::vault_registry::NewVaultDefinition {
                name: "Journal".to_string(),
                enabled: true,
                source: crate::vault_registry::VaultSource::Local { path: old },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("a Vault from before");
    let id = listed.vault_ids().next().expect("id").to_string();

    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    assert_eq!(
        home_folders(&mut admin).await,
        json!({ "ready": false, "in_the_way": [{ "vault_id": id, "name": "Journal" }] })
    );
    assert_eq!(home_folders(&mut ann).await, json!({ "ready": false }));
    let sent = adding(&data, "Garden", json!({ "type": "new_folder" }));
    let answer = ann.ask("POST", "/api/v1/vaults", Some(sent.clone())).await;
    assert_eq!(answer.status(), StatusCode::CONFLICT);
    let refused = body(answer).await;
    assert_eq!(refused["code"], "no_people_folder");
    assert!(!refused.to_string().contains("Journal"), "{refused}");
    let refused = body(admin.ask("POST", "/api/v1/vaults", Some(sent)).await).await;
    assert!(refused.to_string().contains("Journal"), "{refused}");
    // The Vault goes on as before.
    assert_eq!(names(&listing(&mut admin).await["vaults"]), ["Journal"]);
    instance.stop().await;
}

#[tokio::test]
async fn a_removed_vault_in_the_place_of_home_folders_stays_removed() {
    let data = data_folder();
    let old = data.path().join("people/journal");
    std::fs::create_dir_all(&old).expect("folder");
    let store = crate::vault_registry::VaultRegistryStore::new(state_file(&data, "vaults.json"));
    let added = crate::vault_registry::NewVaultDefinition {
        name: "Journal".to_string(),
        enabled: true,
        source: crate::vault_registry::VaultSource::Local { path: old },
        exclude_patterns: Vec::new(),
        https_credentials: None,
        archive_folder: None,
        commit_identity: None,
    };
    let listed = store.add(0, added).expect("a Vault from before");
    let id = listed.vault_ids().next().expect("id");
    store
        .remove(listed.revision(), id, "2026-12-30T10:00:00Z".to_string())
        .expect("removed");
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let uri = format!("/api/v1/removed-vaults/{id}/bring-back");
    let sent = json!({ "expected_registry_revision": list_revision(&data) });
    let came = came_to(&mut admin, "POST", &uri, Some(sent)).await;
    assert_eq!(came, (400, "vault_folder_is_a_home".to_string()));
    instance.stop().await;
}

/// Everything an owner is told, for whom no answer names a folder.
async fn told(browser: &mut Browser, method: &str, uri: &str, sent: Option<Value>) -> String {
    let answer = browser.ask(method, uri, sent).await;
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
    let said = String::from_utf8(bytes.expect("body").to_vec()).expect("text");
    assert!(!said.is_empty(), "{method} {uri} {status}");
    format!("{method} {uri} {status} {said}")
}

#[tokio::test]
async fn an_owner_whose_folder_is_gone_is_not_told_where_it_was() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let garden = id_of(&add_by_name(&data, &mut ann, "Garden").await);
    let uri = vault_uri(&garden);
    let at = |data: &TempDir| format!("expected_registry_revision={}", list_revision(data));
    for step in ["disable", "enable"] {
        let folder = data.path().join("people/ann/Garden");
        if step == "enable" {
            std::fs::remove_dir(&folder).expect("remove");
        }
        let switch = format!("{uri}/{step}?{}", at(&data));
        let said = told(&mut ann, "POST", &switch, None).await;
        assert!(!said.contains("people"), "{said}");
    }
    std::fs::create_dir(data.path().join("people/ann/Garden")).expect("back");
    let switch = format!("{uri}/enable?{}", at(&data));
    assert_eq!(came_to(&mut ann, "POST", &switch, None).await.0, 200);
    std::fs::remove_dir(data.path().join("people/ann/Garden")).expect("remove");

    let mut history = adding(
        &data,
        "Garden",
        json!({
            "type": "existing_git", "repository_url": null, "branch": null,
            "vault_subdirectory": "not/there", "mode": "local_history",
        }),
    );
    history["confirm_identity_change"] = json!(true);
    for (method, uri, sent) in [
        // Before anything looked at the folder again.
        ("GET", format!("{uri}/notes/plan"), None),
        ("GET", format!("{uri}/notes/plan/links"), None),
        ("POST", format!("{uri}/retry"), None),
        ("GET", "/api/v1/vaults".to_string(), None),
        ("GET", format!("{uri}/tree"), None),
        ("GET", format!("{uri}/search?q=plan"), None),
        ("GET", "/api/v1/vaults/all/search?q=plan".to_string(), None),
        ("GET", format!("{uri}/notes/plan"), None),
        ("PATCH", uri.clone(), Some(history)),
    ] {
        let said = told(&mut ann, method, &uri, sent).await;
        assert!(!said.contains("people"), "{said}");
    }
    instance.stop().await;
}

/// Add a Vault from Git for this browser, download it from a remote on this
/// disk, and turn it off. Its page address and its folder.
pub(super) async fn a_downloaded_one(data: &TempDir, ann: &mut Browser) -> (String, Value) {
    let sent = adding(data, "Notes", from_git(NOTES));
    let answer = ann.ask("POST", "/api/v1/vaults", Some(sent)).await;
    let notes = body(answer).await["vault"].clone();
    let uri = vault_uri(&id_of(&notes));
    let off = format!(
        "{uri}/disable?expected_registry_revision={}",
        list_revision(data)
    );
    let came = came_to(ann, "POST", &off, None).await;
    assert_eq!(came.0, 200, "{came:?}");
    let folder = data.path().join("people/ann/Notes");
    downloaded(&folder, &remote(data, "porridge"));
    (uri, notes)
}

#[tokio::test]
async fn an_own_clone_stays_where_it_is_when_only_its_mode_changes() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (uri, notes) = a_downloaded_one(&data, &mut ann).await;
    let folder = data.path().join("people/ann/Notes");
    for mode in ["local_history", "two_way"] {
        let mut edit = adding(&data, "Notes", notes["source"].clone());
        edit["source"]["mode"] = json!(mode);
        let answer = ann.ask("PATCH", &uri, Some(edit)).await;
        let status = answer.status();
        let edited = body(answer).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        assert!(edited["retired_checkout"].is_null(), "{edited}");
        assert!(folder.join("Home.md").is_file(), "{mode}");
    }
    instance.stop().await;
}

#[tokio::test]
async fn an_own_clone_named_as_a_git_address_stays_in_the_home_folder() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (uri, _) = a_downloaded_one(&data, &mut ann).await;
    let mut edit = adding(
        &data,
        "Notes",
        from_git("https://example.invalid/other.git"),
    );
    edit["confirm_identity_change"] = json!(true);
    for browser in [&mut ann, &mut admin] {
        let mut edit = edit.clone();
        edit["expected_registry_revision"] = json!(list_revision(&data));
        let answer = browser.ask("PATCH", &uri, Some(edit)).await;
        let status = answer.status();
        let edited = body(answer).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        assert_eq!(edited["vault"]["source"]["type"], "existing_git");
        assert_eq!(edited["vault"]["downloaded"], true);
    }
    assert!(data.path().join("people/ann/Notes/.git").is_dir());
    instance.stop().await;
}

#[tokio::test]
async fn the_git_folder_of_a_clone_is_no_vault() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    for subdirectory in [".git", ".git/hooks", "sub/.GIT"] {
        let mut source = from_git(NOTES);
        source["vault_subdirectory"] = json!(subdirectory);
        let sent = adding(&data, "Notes", source);
        let came = came_to(&mut ann, "POST", "/api/v1/vaults", Some(sent)).await;
        assert_eq!(came, (400, "invalid_vault_definition".to_string()));
        assert!(!data.path().join("people/ann/Notes").exists());
    }
    // Nor by another name.
    let (uri, _) = a_downloaded_one(&data, &mut ann).await;
    let folder = data.path().join("people/ann/Notes");
    std::os::unix::fs::symlink(".git", folder.join("x")).expect("link");
    let mut source = from_git(NOTES);
    source["vault_subdirectory"] = json!("x");
    source["type"] = json!("existing_git");
    source["mode"] = json!("local_history");
    let mut edit = adding(&data, "Notes", source);
    edit["confirm_identity_change"] = json!(true);
    let came = came_to(&mut ann, "PATCH", &uri, Some(edit)).await;
    assert_eq!(came, (400, "invalid_vault_definition".to_string()));
    instance.stop().await;
}

#[tokio::test]
async fn a_people_folder_hatchdoor_cannot_write_in_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    for (browser, home) in [(&mut ann, "ann"), (&mut admin, FIRST_ADMIN)] {
        let home = data.path().join("people").join(home);
        let mode = |mode| std::fs::set_permissions(&home, std::fs::Permissions::from_mode(mode));
        mode(0o555).expect("closed");
        let sent = adding(&data, "Garden", json!({ "type": "new_folder" }));
        let answer = browser.ask("POST", "/api/v1/vaults", Some(sent)).await;
        mode(0o755).expect("open");
        assert_eq!(answer.status(), StatusCode::CONFLICT);
        let refused = body(answer).await;
        assert_eq!(refused["code"], "people_folder_not_writable");
        assert_eq!(
            refused["message"]
                .as_str()
                .expect("words")
                .contains("chown"),
            home.ends_with(FIRST_ADMIN),
            "{refused}"
        );
    }
    instance.stop().await;
}
