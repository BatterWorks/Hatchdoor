//! What a start makes of a server that was killed while the folder of a clone
//! moved: out of the way of another Git address, or to somebody else.

use super::home_folders::with_a_people_folder;
use super::managing::joined;
use super::own_page::{Browser, FIREFOX, begun};
use super::own_vaults::{
    NOTES, a_downloaded_one, add_by_name, adding, downloaded, from_git, id_of, list_revision,
    remote, vault_uri,
};
use super::vault_access::{came_to, listing};
use super::*;
use crate::folder_move::Route;
use crate::git::{HomeClone, home_clone};
use crate::vault_registry::{
    MoveUnderWay, Purpose, VaultGitMode, VaultId, VaultRegistryState, VaultRegistryStore,
    VaultSource,
};
use crate::vault_runtime_state::{GitTurnOutcome, GitTurnRecord, VaultRuntimeStateStore};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

const OTHER: &str = "https://example.invalid/other.git";

fn store(data: &TempDir) -> VaultRegistryStore {
    VaultRegistryStore::new(state_file(data, "vaults.json"))
}

fn source_of(data: &TempDir, id: VaultId) -> VaultSource {
    let Ok(VaultRegistryState::Ready(listed)) = store(data).load() else {
        panic!("no list");
    };
    listed.definition(id).expect("listed").source().clone()
}

fn save(data: &TempDir, id: VaultId, source: VaultSource) {
    let store = store(data);
    let held = store.hold(id).expect("held");
    store.settle(&held, source, false).expect("saved");
}

/// `source` in `folder`, from `url`, with the Vault in `subdirectory` of it.
fn clone_in(folder: &Path, url: &str, subdirectory: Option<&str>) -> VaultSource {
    VaultSource::ExistingGit {
        repository_path: folder.to_path_buf(),
        repository_url: Some(url.to_string()),
        branch: None,
        vault_subdirectory: subdirectory.map(PathBuf::from),
        mode: VaultGitMode::TwoWay,
        poll_interval_secs: 86_400,
    }
}

/// Where the original of a copy goes.
fn aside(route: &Route) -> PathBuf {
    let on_file = serde_json::to_value(route).expect("route");
    PathBuf::from(on_file["aside"].as_str().expect("path"))
}

fn copy(from: &Path, to: &Path) {
    let done = std::process::Command::new("cp")
        .arg("-a")
        .args([from, to])
        .status()
        .expect("cp");
    assert!(done.success());
}

fn commit(folder: &Path, name: &str) {
    std::fs::write(folder.join(name), name).expect("note");
    let repository = git2::Repository::open(folder).expect("repository");
    let mut index = repository.index().expect("index");
    index.add_path(Path::new(name)).expect("add");
    index.write().expect("write");
    let tree = index.write_tree().expect("tree");
    let tree = repository.find_tree(tree).expect("tree");
    let who = git2::Signature::now("Test", "test@example.com").expect("signature");
    let head = repository.head().expect("head").peel_to_commit();
    repository
        .commit(
            Some("HEAD"),
            &who,
            &who,
            name,
            &tree,
            &[&head.expect("commit")],
        )
        .expect("commit");
}

/// As after a change of owner: every ctime is a new one.
fn touch_everything_in(folder: &Path) {
    for entry in std::fs::read_dir(folder).expect("folder") {
        let path = entry.expect("entry").path();
        let mode = std::fs::metadata(&path).expect("entry").permissions();
        std::fs::set_permissions(&path, mode).expect("touched");
    }
}

fn rewrite_noted(data: &TempDir, id: VaultId, change: impl FnOnce(&mut Value)) {
    let file = state_file(data, "vaults-on-the-move.json");
    let noted = std::fs::read(&file).expect("moves");
    let mut noted: Value = serde_json::from_slice(&noted).expect("json");
    change(&mut noted["vaults"][id.to_string()]);
    std::fs::write(&file, noted.to_string()).expect("moves");
}

/// Everything under `folder` that has a name only a move gives.
fn left_behind(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).expect("folder") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".hatchdoor-moved-") || name.starts_with(".hatchdoor-copying-") {
            found.push(entry.path());
        } else if entry.file_type().expect("type").is_dir() {
            found.extend(left_behind(&entry.path()));
        }
    }
    found
}

/// The clone with a commit its remote never got and a note in no commit.
fn assert_whole(folder: &Path, when: &str) {
    for note in ["Home.md", "Sent.md", "New.md"] {
        assert!(folder.join(note).is_file(), "{note} {when}");
    }
    let repository = git2::Repository::open(folder).expect("repository");
    let head = repository.head().expect("head").peel_to_commit();
    assert_eq!(head.expect("commit").message(), Ok("Sent.md"), "{when}");
    let status = repository.status_file(Path::new("New.md")).expect("status");
    assert!(status.is_wt_new(), "{when}");
}

fn retired(data: &TempDir, id: &str) -> usize {
    let folder = data.path().join("state/vaults").join(id);
    std::fs::read_dir(folder.join("retired-checkouts")).map_or(0, Iterator::count)
}

/// The steps of a changed Git address, and where a stop can be in each.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StoppedAt {
    Noted,
    Copying,
    Copied,
    PutAside,
    Moved,
    /// The empty clone has a `.git` and nothing in it yet.
    Begun,
    /// And then the mark.
    Marked,
    Prepared,
    /// With the original of a copy still there.
    PreparedBesideTheOriginal,
    /// Where a folder's number goes by its path, and something touched every
    /// note since.
    PreparedOverItsNumber,
    Saved,
    SavedBesideTheOriginal,
}

#[tokio::test]
async fn a_changed_address_the_server_stopped_in_ends_at_the_next_start() {
    use StoppedAt::*;
    for stopped_at in [
        Noted,
        Copying,
        Copied,
        PutAside,
        Moved,
        Begun,
        Marked,
        Prepared,
        PreparedBesideTheOriginal,
        PreparedOverItsNumber,
        Saved,
        SavedBesideTheOriginal,
    ] {
        let when = format!("{stopped_at:?}");
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
        let (uri, notes) = a_downloaded_one(&data, &mut ann).await;
        let cookies = ann.cookies.clone();
        drop((admin, ann));
        instance.stop().await;
        let id: VaultId = id_of(&notes).parse().expect("id");
        let VaultSource::ExistingGit {
            repository_path: folder,
            ..
        } = source_of(&data, id)
        else {
            panic!("a clone in a home folder");
        };
        commit(&folder, "Sent.md");
        std::fs::write(folder.join("New.md"), "in no commit").expect("note");
        let remembered = VaultRuntimeStateStore::beside_registry(&state_file(&data, "vaults.json"));
        let turn = GitTurnRecord {
            completed_at: std::time::SystemTime::now(),
            outcome: GitTurnOutcome::Synchronized,
        };
        remembered.record_git_turn(id, turn).expect("remembered");

        let next = clone_in(&folder, OTHER, Some("beds"));
        let way = set_aside(&data, id, &folder, &next).expect("set aside");
        let old = aside(&way);
        let clear = || {
            home_clone::discard(&folder, Some(Path::new("beds"))).expect("discard");
            std::fs::remove_dir(&folder).expect("empty");
        };
        let back = || std::fs::rename(&way.to, &folder).expect("back");
        match stopped_at {
            Noted | Copying | Copied | PutAside => {
                clear();
                back();
            }
            Moved | Begun | Marked => clear(),
            PreparedBesideTheOriginal | SavedBesideTheOriginal => {
                std::fs::rename(&way.to, &old).expect("aside");
                copy(&old, &way.to);
            }
            Prepared | PreparedOverItsNumber | Saved => {}
        }
        match stopped_at {
            Noted => std::fs::remove_dir(way.to.parent().expect("archive")).expect("not made"),
            Copying => {
                std::fs::create_dir_all(way.copying.join(".git")).expect("the beginning");
                std::fs::write(way.copying.join("Home.md"), "porr").expect("half a note");
            }
            Copied => copy(&folder, &way.to),
            PutAside => {
                copy(&folder, &way.to);
                std::fs::rename(&folder, &old).expect("aside");
            }
            Begun | Marked => {
                std::fs::create_dir_all(folder.join(".git")).expect("begun");
                if stopped_at == Marked {
                    std::fs::write(folder.join(".git/hatchdoor-to-download"), "").expect("mark");
                }
            }
            PreparedOverItsNumber => {
                touch_everything_in(&way.to);
                let number = std::fs::metadata(&folder).expect("folder").ino();
                rewrite_noted(&data, id, |noted| {
                    noted["route"]["folder"]["inode"] = json!(number);
                });
            }
            Saved | SavedBesideTheOriginal => save(&data, id, next),
            _ => {}
        }

        let instance = start(&data, &stopped_clock()).await;
        assert!(
            !state_file(&data, "vaults-on-the-move.json").exists(),
            "{when}"
        );
        assert_eq!(left_behind(data.path()), Vec::<PathBuf>::new(), "{when}");
        let mut ann = Browser::at(&instance, "192.168.1.20", FIREFOX);
        ann.cookies = cookies;
        let seen = listing(&mut ann).await["vaults"][0].clone();
        assert_eq!(seen["enabled"], false, "{when}");
        assert_eq!(seen["downloaded"], true, "{when}");
        if matches!(stopped_at, Saved | SavedBesideTheOriginal) {
            assert_eq!(seen["source"]["repository_url"], OTHER, "{when}");
            assert_whole(&way.to, &when);
            assert!(home_clone::is_to_download(&folder), "{when}");
            assert!(folder.join("beds").is_dir(), "{when}");
            assert_eq!(remembered.last_git_turn(id), None, "{when}");
        } else {
            assert_eq!(seen["source"]["repository_url"], NOTES, "{when}");
            assert_whole(&folder, &when);
            assert!(!folder.join("beds").exists(), "{when}");
            assert_eq!(retired(&data, &id.to_string()), 0, "{when}");
            assert!(remembered.last_git_turn(id).is_some(), "{when}");

            // And the change can be made again.
            let mut edit = adding(&data, "Notes", from_git(OTHER));
            edit["confirm_identity_change"] = json!(true);
            let came = came_to(&mut ann, "PATCH", &uri, Some(edit)).await;
            assert_eq!(came.0, 200, "{when} {came:?}");
            assert_eq!(retired(&data, &id.to_string()), 1, "{when}");
        }
        instance.stop().await;
    }
}

fn note(
    data: &TempDir,
    id: VaultId,
    source: VaultSource,
    next: &VaultSource,
    route: &Route,
    downloaded: bool,
) -> std::io::Result<()> {
    let under_way = MoveUnderWay {
        source,
        enabled: false,
        route: route.clone(),
        purpose: Purpose::SetAside {
            next: next.clone(),
            downloaded,
            saved: false,
        },
    };
    let noted = store(data).note_move(id, under_way);
    noted.map_err(std::io::Error::other)
}

/// What an edit does up to the save, in the clone at `folder`.
fn set_aside(data: &TempDir, id: VaultId, folder: &Path, next: &VaultSource) -> Option<Route> {
    let subdirectory = match next {
        VaultSource::ExistingGit {
            vault_subdirectory, ..
        } => vault_subdirectory.as_deref(),
        _ => None,
    };
    let source = source_of(data, id);
    let mut way = None;
    crate::git::retire_home_clone(
        &data.path().join("state"),
        id,
        &HomeClone {
            repository: folder,
            vault_subdirectory: None,
            next_subdirectory: subdirectory,
        },
        // So that the new note stays in no commit.
        Some(VaultGitMode::PullOnly),
        "Test",
        "test@example.com",
        |route, downloaded| {
            way = Some(route.clone());
            note(data, id, source, next, route, downloaded)
        },
    )
    .expect("set aside");
    way
}

/// Without a people folder a clone is in the state folder, with a receipt
/// beside it.
#[tokio::test]
async fn a_clone_in_the_state_folder_ends_at_the_next_start_too() {
    for is_saved in [false, true] {
        let data = data_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let mut sent = adding(&data, "Notes", from_git(NOTES));
        sent["enabled"] = json!(false);
        let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
        let id: VaultId = id_of(&body(answer).await["vault"]).parse().expect("id");
        let cookies = admin.cookies.clone();
        drop(admin);
        instance.stop().await;

        let own = data.path().join("state/vaults").join(id.to_string());
        let folder = own.join("repository");
        std::fs::create_dir_all(&own).expect("folder");
        copy(Path::new(&remote(&data, "porridge")), &folder);
        let repository = git2::Repository::open(&folder).expect("repository");
        repository.remote("origin", NOTES).expect("origin");
        let receipt = own.join(".hatchdoor-managed-checkout.json");
        let about = json!({ "repository_url": NOTES, "resolved_branch": "main", "vault_subdirectory": null });
        std::fs::write(&receipt, about.to_string()).expect("receipt");
        commit(&folder, "Sent.md");
        std::fs::write(folder.join("New.md"), "in no commit").expect("note");
        let remembered = VaultRuntimeStateStore::beside_registry(&state_file(&data, "vaults.json"));
        let turn = GitTurnRecord {
            completed_at: std::time::SystemTime::now(),
            outcome: GitTurnOutcome::Synchronized,
        };
        remembered.record_git_turn(id, turn).expect("remembered");

        let source = source_of(&data, id);
        let mut next = source.clone();
        let VaultSource::ManagedGit { repository_url, .. } = &mut next else {
            panic!("a clone in the state folder");
        };
        *repository_url = OTHER.to_string();
        let mut way = None;
        crate::git::retire_managed_checkout(
            &data.path().join("state"),
            id,
            VaultGitMode::PullOnly,
            "Test",
            "test@example.com",
            |route| {
                way = Some(route.clone());
                note(&data, id, source, &next, route, true)
            },
        )
        .expect("set aside")
        .expect("a checkout");
        let way = way.expect("noted");
        assert!(!folder.exists() && !receipt.exists());
        if is_saved {
            save(&data, id, next);
        }

        let instance = start(&data, &stopped_clock()).await;
        assert!(!state_file(&data, "vaults-on-the-move.json").exists());
        assert_eq!(left_behind(data.path()), Vec::<PathBuf>::new());
        let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
        admin.cookies = cookies;
        let seen = listing(&mut admin).await["vaults"][0].clone();
        let (whole, gone, address) = if is_saved {
            (&way.to, &folder, OTHER)
        } else {
            (&folder, &way.to, NOTES)
        };
        assert_eq!(seen["source"]["repository_url"], address);
        assert_whole(whole, address);
        assert!(!gone.exists());
        assert_eq!(receipt.exists(), !is_saved);
        assert_eq!(retired(&data, &id.to_string()), usize::from(is_saved));
        assert_eq!(remembered.last_git_turn(id).is_some(), !is_saved);
        instance.stop().await;
    }
}

/// A start could not end the change, its disk was away say, and the Vault ran
/// afterwards.
#[tokio::test]
async fn a_clone_downloaded_since_the_stop_stays_a_clone() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (_, notes) = a_downloaded_one(&data, &mut ann).await;
    drop((admin, ann));
    instance.stop().await;
    let id: VaultId = id_of(&notes).parse().expect("id");
    let folder = data.path().canonicalize().expect("data");
    let folder = folder.join("people/ann/Notes");
    commit(&folder, "Sent.md");
    std::fs::write(folder.join("New.md"), "in no commit").expect("note");
    let route = Route::new(&folder, &folder).expect("route");
    let next = clone_in(&folder, OTHER, None);
    note(&data, id, source_of(&data, id), &next, &route, false).expect("noted");

    let instance = start(&data, &stopped_clock()).await;
    assert!(!state_file(&data, "vaults-on-the-move.json").exists());
    assert!(!home_clone::is_to_download(&folder));
    assert_whole(&folder, "downloaded since");
    instance.stop().await;
}

/// The change was saved, something of the old clone could not be deleted, and
/// the Vault got a third address meanwhile.
#[tokio::test]
async fn an_older_change_does_not_come_back_over_a_later_one() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (_, notes) = a_downloaded_one(&data, &mut ann).await;
    drop((admin, ann));
    instance.stop().await;
    let id: VaultId = id_of(&notes).parse().expect("id");
    let folder = data.path().canonicalize().expect("data");
    let folder = folder.join("people/ann/Notes");
    commit(&folder, "Sent.md");
    std::fs::write(folder.join("New.md"), "in no commit").expect("note");
    let way = set_aside(&data, id, &folder, &clone_in(&folder, OTHER, None)).expect("noted");
    save(
        &data,
        id,
        clone_in(&folder, "https://example.invalid/third.git", None),
    );

    let instance = start(&data, &stopped_clock()).await;
    assert!(!state_file(&data, "vaults-on-the-move.json").exists());
    assert_whole(&way.to, "in its archive");
    assert!(home_clone::is_to_download(&folder));
    instance.stop().await;
}

#[tokio::test]
async fn a_clone_still_to_be_downloaded_waits_for_its_old_address_again() {
    for stopped_at in [
        StoppedAt::Noted,
        StoppedAt::Moved,
        StoppedAt::Begun,
        StoppedAt::Prepared,
        StoppedAt::Saved,
    ] {
        let when = format!("{stopped_at:?}");
        let data = with_a_people_folder();
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
        let mut sent = adding(&data, "Notes", from_git(NOTES));
        sent["enabled"] = json!(false);
        let answer = ann.ask("POST", "/api/v1/vaults", Some(sent)).await;
        let id: VaultId = id_of(&body(answer).await["vault"]).parse().expect("id");
        drop((admin, ann));
        instance.stop().await;
        let folder = data.path().canonicalize().expect("data");
        let folder = folder.join("people/ann/Notes");

        let next = clone_in(&folder, OTHER, Some("beds"));
        set_aside(&data, id, &folder, &next).expect("noted");
        match stopped_at {
            StoppedAt::Saved => save(&data, id, next),
            StoppedAt::Prepared => {}
            _ => {
                home_clone::discard(&folder, Some(Path::new("beds"))).expect("discard");
                match stopped_at {
                    StoppedAt::Noted => home_clone::prepare(&folder, None).expect("prepare"),
                    StoppedAt::Begun => std::fs::create_dir(folder.join(".git")).expect("begun"),
                    _ => std::fs::remove_dir(&folder).expect("empty"),
                }
            }
        }

        let instance = start(&data, &stopped_clock()).await;
        assert!(
            !state_file(&data, "vaults-on-the-move.json").exists(),
            "{when}"
        );
        assert!(home_clone::is_to_download(&folder), "{when}");
        let is_saved = stopped_at == StoppedAt::Saved;
        assert_eq!(folder.join("beds").exists(), is_saved, "{when}");
        if !is_saved {
            downloaded(&folder, &remote(&data, "porridge"));
            assert!(folder.join("Home.md").is_file(), "{when}");
        }
        instance.stop().await;
    }
}

/// How the Vault came to be on the folder it was given, of which the gift never
/// ended.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kept {
    /// Its clone was copied from a home folder, and notes changed in the copy.
    HomeClone,
    /// The same, from the state folder.
    StateClone,
    /// Its first download was still to come, and somebody edited the Vault.
    ToDownload,
}

#[tokio::test]
async fn a_clone_that_keeps_the_folder_of_a_stopped_gift_starts_over_there() {
    for kept in [Kept::HomeClone, Kept::StateClone, Kept::ToDownload] {
        let when = format!("{kept:?}");
        let data = if kept == Kept::StateClone {
            data_folder()
        } else {
            with_a_people_folder()
        };
        let (instance, mut admin) = begun(&data, &stopped_clock()).await;
        let mut sent = adding(&data, "Notes", from_git(NOTES));
        sent["enabled"] = json!(false);
        let answer = admin.ask("POST", "/api/v1/vaults", Some(sent)).await;
        let id: VaultId = id_of(&body(answer).await["vault"]).parse().expect("id");
        let cookies = admin.cookies.clone();
        drop(admin);
        instance.stop().await;

        let source = source_of(&data, id);
        let root = data.path().canonicalize().expect("data");
        let from = match &source {
            VaultSource::ExistingGit {
                repository_path, ..
            } => repository_path.clone(),
            _ => root
                .join("state/vaults")
                .join(id.to_string())
                .join("repository"),
        };
        let to = root.join("people/ben/Notes");
        std::fs::create_dir_all(root.join("people/ben")).expect("home");
        if kept == Kept::ToDownload {
            std::fs::remove_dir_all(&from).expect("nothing there");
        } else {
            std::fs::create_dir_all(&from).expect("folder");
            home_clone::prepare(&from, None).expect("prepare");
            downloaded(&from, &remote(&data, "porridge"));
        }
        let route = Route::new(&from, &to).expect("route");
        let under_way = MoveUnderWay {
            source,
            enabled: true,
            route,
            purpose: Purpose::Gift {
                new_owner: "ben".to_string(),
                given: false,
            },
        };
        store(&data).note_move(id, under_way).expect("noted");
        if kept == Kept::ToDownload {
            std::fs::create_dir(&to).expect("folder");
            home_clone::prepare(&to, Some(Path::new("beds"))).expect("prepare");
            save(&data, id, clone_in(&to, NOTES, Some("beds")));
        } else {
            copy(&from, &to);
            std::fs::write(to.join("Later.md"), "written in the copy").expect("note");
            save(&data, id, clone_in(&to, NOTES, None));
        }

        let instance = start(&data, &stopped_clock()).await;
        assert!(
            !state_file(&data, "vaults-on-the-move.json").exists(),
            "{when}"
        );
        let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
        admin.cookies = cookies;
        let seen = listing(&mut admin).await["vaults"][0].clone();
        assert_eq!(seen["downloaded"], true, "{when} {seen}");
        let mut edit = adding(&data, "Notes", from_git(OTHER));
        edit["confirm_identity_change"] = json!(true);
        let uri = vault_uri(&id.to_string());
        let answer = admin.ask("PATCH", &uri, Some(edit)).await;
        let status = answer.status();
        let edited = body(answer).await;
        assert_eq!(status, StatusCode::OK, "{when} {edited}");
        assert!(home_clone::is_to_download(&to), "{when}");
        assert!(!to.join("Later.md").exists(), "{when}");
        let set_aside = usize::from(kept != Kept::ToDownload);
        assert_eq!(retired(&data, &id.to_string()), set_aside, "{when}");
        instance.stop().await;
    }
}

/// A clone whose way back is closed stays where it is, and nothing else moves
/// it meanwhile.
#[tokio::test]
async fn a_change_that_cannot_be_ended_yet_holds_back_the_next_one() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben, _) = joined(&instance, &mut admin, "ben").await;
    let (uri, notes) = a_downloaded_one(&data, &mut ann).await;
    let (admins, anns) = (admin.cookies.clone(), ann.cookies.clone());
    drop((admin, ann));
    instance.stop().await;
    let id: VaultId = id_of(&notes).parse().expect("id");
    let root = data.path().canonicalize().expect("data");
    let folder = root.join("people/ann/Notes");
    commit(&folder, "Sent.md");
    std::fs::write(folder.join("New.md"), "in no commit").expect("note");
    let way = set_aside(&data, id, &folder, &clone_in(&folder, OTHER, None)).expect("noted");
    std::fs::write(folder.join("Mine.md"), "somebody's own").expect("in its place");
    // So that only the empty clone in its place says that the old one left.
    touch_everything_in(&way.to);
    rewrite_noted(&data, id, |noted| {
        noted["route"]["folder"]["inode"] = json!(1);
    });

    let instance = start(&data, &stopped_clock()).await;
    assert!(state_file(&data, "vaults-on-the-move.json").exists());
    assert_whole(&way.to, "in its archive");
    assert!(folder.join("Mine.md").is_file());
    let mut ann = Browser::at(&instance, "192.168.1.20", FIREFOX);
    ann.cookies = anns;
    let mut edit = adding(
        &data,
        "Notes",
        from_git("https://example.invalid/third.git"),
    );
    edit["confirm_identity_change"] = json!(true);
    let came = came_to(&mut ann, "PATCH", &uri, Some(edit)).await;
    assert_eq!(came, (409, "checkout_set_aside_failed".to_string()));
    // Nor may the Vault become a plain folder: what it was says where its
    // clone goes.
    let plain = json!({ "type": "local" });
    let mut edit = adding(&data, "Notes", plain);
    edit["confirm_identity_change"] = json!(true);
    let came = came_to(&mut ann, "PATCH", &uri, Some(edit)).await;
    assert_eq!(came, (409, "checkout_set_aside_failed".to_string()));
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    admin.cookies = admins;
    let sent = json!({ "expected_registry_revision": list_revision(&data), "person_id": ben });
    let came = came_to(&mut admin, "PUT", &format!("{uri}/owner"), Some(sent)).await;
    assert_eq!(came, (500, "vault_folder_not_moved".to_string()));
    drop((admin, ann));
    instance.stop().await;

    std::fs::remove_file(folder.join("Mine.md")).expect("out of the way");
    let instance = start(&data, &stopped_clock()).await;
    assert!(!state_file(&data, "vaults-on-the-move.json").exists());
    assert_whole(&folder, "back");
    instance.stop().await;
}

fn noted(data: &TempDir, id: VaultId) -> Option<MoveUnderWay> {
    let mut moves = store(data).moves_under_way().expect("moves");
    moves.remove(&id)
}

/// The change was made, and the disk of the new place is away at the next
/// start, so the original of the copy has to wait.
#[tokio::test]
async fn a_change_that_was_made_is_known_as_made_while_its_disk_is_away() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (_, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (ben, _) = joined(&instance, &mut admin, "ben").await;
    let (_, notes) = a_downloaded_one(&data, &mut ann).await;
    let garden = add_by_name(&data, &mut ann, "Garden").await;
    let uri = format!("{}/owner", vault_uri(&id_of(&garden)));
    let sent = json!({ "expected_registry_revision": list_revision(&data), "person_id": ben });
    assert_eq!(came_to(&mut admin, "PUT", &uri, Some(sent)).await.0, 200);
    drop((admin, ann));
    instance.stop().await;
    let id: VaultId = id_of(&notes).parse().expect("id");
    let garden: VaultId = id_of(&garden).parse().expect("id");
    let people = data.path().canonicalize().expect("data").join("people");
    let away = people.join("away");

    // A new address, saved, with the original of the copy still there.
    let folder = people.join("ann/Notes");
    let remembered = VaultRuntimeStateStore::beside_registry(&state_file(&data, "vaults.json"));
    let turn = GitTurnRecord {
        completed_at: std::time::SystemTime::now(),
        outcome: GitTurnOutcome::Synchronized,
    };
    remembered.record_git_turn(id, turn).expect("remembered");
    let next = clone_in(&folder, OTHER, None);
    let clone = set_aside(&data, id, &folder, &next).expect("noted");
    std::fs::rename(&clone.to, aside(&clone)).expect("only the original");
    save(&data, id, next);
    // A gift, with its new owner on file.
    let to = people.join("ben/Garden");
    let gift = Route::new(&people.join("ann/Garden"), &to).expect("route");
    std::fs::create_dir(aside(&gift)).expect("the original");
    std::fs::rename(&to, &away).expect("away");
    let source = source_of(&data, garden);
    let under_way = MoveUnderWay {
        source,
        enabled: true,
        route: gift.clone(),
        purpose: Purpose::Gift {
            new_owner: ben.clone(),
            given: false,
        },
    };
    store(&data).note_move(garden, under_way).expect("noted");

    start(&data, &stopped_clock()).await.stop().await;
    assert!(aside(&clone).join("Home.md").is_file());
    let purpose = noted(&data, id).expect("noted").purpose;
    assert!(matches!(purpose, Purpose::SetAside { saved: true, .. }));
    assert_eq!(remembered.last_git_turn(id), None);
    assert!(aside(&gift).is_dir());
    let given = Purpose::Gift {
        new_owner: ben,
        given: true,
    };
    assert_eq!(noted(&data, garden).expect("noted").purpose, given);

    // The next one leaves a sync with the new address alone.
    let turn = GitTurnRecord {
        completed_at: std::time::SystemTime::now(),
        outcome: GitTurnOutcome::UpToDate,
    };
    remembered.record_git_turn(id, turn).expect("remembered");
    std::fs::rename(&away, &to).expect("and back");
    start(&data, &stopped_clock()).await.stop().await;
    assert!(!aside(&gift).exists());
    assert!(noted(&data, garden).is_none());
    assert!(remembered.last_git_turn(id).is_some());

    // Nor does one after the Vault got its old address again take the first
    // change back.
    save(&data, id, clone_in(&folder, NOTES, None));
    copy(&aside(&clone), &clone.to);
    start(&data, &stopped_clock()).await.stop().await;
    assert!(noted(&data, id).is_none());
    assert!(!aside(&clone).exists());
    assert!(clone.to.join("Home.md").is_file());
    assert!(home_clone::is_to_download(&folder));
}
