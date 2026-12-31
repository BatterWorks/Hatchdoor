//! A 2.x install that starts as 3.0, and the trip back (ADR-61). The records
//! under `records/` were written by the released 2.5.0, 2.8.0 and 2.12.0
//! programs, with `@DATA@` in place of the folder they ran over. Only the
//! `vault-runtime.json` of 2.12.0 was made by hand, in that release's format.

use super::managing::invite;
use super::own_page::{Browser, FIREFOX};
use super::vault_access::{listing, names, share};
use super::*;

const OLD_TOKEN: &str = "the-old-web-token";
pub(super) const OLD_MCP_TOKEN: &str = "the-old-mcp-token-that-is-long-enough";
pub(super) const WITH_THE_TOKEN: &[(&str, &str)] =
    &[WITH_A_PROXY, ("HATCHDOOR_WEB_BEARER_TOKEN", OLD_TOKEN)];
const WITHOUT_A_TOKEN: &[(&str, &str)] = &[WITH_A_PROXY];

pub(super) struct Record {
    pub version: &'static str,
    /// What its saved copy is called.
    label: &'static str,
    files: &'static [(&'static str, &'static str)],
}

pub(super) const RECORDS: [Record; 3] = [
    Record {
        version: "2.5.0",
        label: "2.7-or-older",
        files: &[
            (
                "state/vaults.json",
                include_str!("records/2.5.0/vaults.json"),
            ),
            (
                "cache/settings.json",
                include_str!("records/2.5.0/settings.json"),
            ),
        ],
    },
    Record {
        version: "2.8.0",
        label: "2.8.0",
        files: &[
            (
                "state/vaults.json",
                include_str!("records/2.8.0/vaults.json"),
            ),
            (
                "state/instance.json",
                include_str!("records/2.8.0/instance.json"),
            ),
            (
                "cache/settings.json",
                include_str!("records/2.8.0/settings.json"),
            ),
        ],
    },
    Record {
        version: "2.12.0",
        label: "2.12.0",
        files: &[
            (
                "state/vaults.json",
                include_str!("records/2.12.0/vaults.json"),
            ),
            (
                "state/instance.json",
                include_str!("records/2.12.0/instance.json"),
            ),
            (
                "state/vault-runtime.json",
                include_str!("records/2.12.0/vault-runtime.json"),
            ),
            (
                "cache/settings.json",
                include_str!("records/2.12.0/settings.json"),
            ),
        ],
    },
];

/// The data folder `record` came out of, with two notes in its local Vault.
pub(super) fn left_by(record: &Record) -> TempDir {
    let data = data_folder();
    let family = data.path().join("vault/family");
    std::fs::create_dir_all(&family).expect("Vault folder");
    std::fs::write(family.join("Welcome.md"), "# Welcome\n\nSee [[Boiler]].\n").expect("note");
    std::fs::write(family.join("Boiler.md"), "# Boiler\n\nPress reset.\n").expect("note");
    for (file, contents) in record.files {
        let path = data.path().join(file);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        let root = data.path().display().to_string();
        std::fs::write(path, contents.replace("@DATA@", &root)).expect("record");
    }
    data
}

pub(super) fn latest() -> &'static Record {
    &RECORDS[2]
}

pub(super) async fn start_with(
    data: &TempDir,
    settings: &[(&str, &str)],
    clock: &Clock,
) -> TestInstance {
    TestInstance::start(data.path(), settings, clock)
        .await
        .expect("start")
}

/// The saved copies, oldest first.
pub(super) fn copies(data: &TempDir) -> Vec<std::path::PathBuf> {
    let Ok(folder) = std::fs::read_dir(state_file(data, "saved-copies")) else {
        return Vec::new();
    };
    let mut copies: Vec<_> = folder.map(|entry| entry.expect("entry").path()).collect();
    copies.sort();
    copies
}

pub(super) fn read_json(path: impl AsRef<Path>) -> Value {
    let path = path.as_ref();
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_slice(&bytes).expect("json file")
}

/// The Vaults on the list, as 2.x wrote them.
fn listed(data: &TempDir) -> Value {
    read_json(state_file(data, "vaults.json"))["vaults"].clone()
}

#[tokio::test]
async fn an_update_first_saves_a_copy_of_the_record_it_leaves() {
    for record in &RECORDS {
        let data = left_by(record);
        let what = record.version;
        let before = contents_under(data.path());
        let list_before = std::fs::read(state_file(&data, "vaults.json")).expect("Vault list");
        let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
        instance.stop().await;

        let copies = copies(&data);
        let [copy] = copies.as_slice() else {
            panic!("{what}: {copies:?}");
        };
        let name = copy
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        assert_eq!(name, format!("{}_20270115T080000Z", record.label), "{what}");
        let mut copied = contents_under(copy);
        copied.sort();
        let mut wanted: Vec<_> = before
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|kind| kind == "json"))
            .map(|(path, contents)| (copy.join(path.file_name().unwrap()), contents.clone()))
            .collect();
        wanted.sort();
        assert_eq!(copied, wanted, "{what}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(copy), 0o700, "{what}");
            assert!(copied.iter().all(|(file, _)| mode(file) == 0o600), "{what}");
        }

        // What 2.x reads on the way back is as it was.
        assert_eq!(
            std::fs::read(state_file(&data, "vaults.json")).expect("Vault list"),
            list_before,
            "{what}"
        );
        let old_settings = data.path().join("cache/settings.json");
        let was = before.iter().find(|(path, _)| *path == old_settings);
        assert_eq!(
            std::fs::read(&old_settings).ok().as_ref(),
            was.map(|(_, was)| was)
        );

        // Nothing changed format since, so the next start copies nothing.
        let again = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
        again.stop().await;
        assert_eq!(self::copies(&data).len(), 1, "{what}");
    }
}

/// Without the copy there is no way back, so nothing else happens either.
#[tokio::test]
async fn an_update_that_cannot_save_its_copy_changes_nothing() {
    let data = left_by(latest());
    std::fs::write(state_file(&data, "saved-copies"), "in the way").expect("in the way");
    let before = contents_under(data.path());
    let refused = TestInstance::start(data.path(), WITH_THE_TOKEN, &stopped_clock())
        .await
        .err()
        .expect("no copy, no start");
    assert!(
        refused.reason.contains("saved-copies"),
        "{}",
        refused.reason
    );
    assert_eq!(contents_under(data.path()), before);

    std::fs::remove_file(state_file(&data, "saved-copies")).expect("out of the way");
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    instance.stop().await;
    assert_eq!(copies(&data).len(), 1);
}

/// A start cut short after its copy finds the same record again. A restart loop
/// must not push the good copy out with more of the same.
#[tokio::test]
async fn the_same_record_is_copied_once_and_the_three_newest_copies_stay() {
    let data = left_by(latest());
    let clock = stopped_clock();
    let forget = || {
        for file in [
            "people.json",
            "sign-ins.json",
            "vault-access.json",
            "agent-keys.json",
        ] {
            std::fs::remove_file(state_file(&data, file)).expect("people file");
        }
        let root = data.path().display().to_string();
        let first = include_str!("records/2.12.0/instance.json").replace("@DATA@", &root);
        std::fs::write(state_file(&data, "instance.json"), first).expect("instance.json");
    };
    for _ in 0..3 {
        start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
        forget();
        clock.advance(HOUR);
    }
    assert_eq!(copies(&data).len(), 1);

    let old_settings = data.path().join("cache/settings.json");
    for prefix in ["one/", "two/", "three/"] {
        let mut settings = read_json(&old_settings);
        settings["values"]["HATCHDOOR_ARCHIVE_PREFIX"] = prefix.into();
        std::fs::write(&old_settings, settings.to_string()).expect("settings");
        start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
        forget();
        clock.advance(HOUR);
    }
    let kept: Vec<_> = copies(&data)
        .iter()
        .map(|copy| {
            let settings = read_json(copy.join("settings.json"));
            settings["values"]["HATCHDOOR_ARCHIVE_PREFIX"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(kept, ["one/", "two/", "three/"]);
}

/// Trade the old token for the code of a setup link.
async fn trade(app: &Router, token: &str) -> Response {
    send(
        app,
        post_json("/api/v1/setup/old-token", json!({"token": token})),
    )
    .await
}

async fn code_for(app: &Router, token: &str) -> String {
    let traded = trade(app, token).await;
    assert_eq!(traded.status(), StatusCode::OK);
    body(traded).await["code"]
        .as_str()
        .expect("code")
        .to_string()
}

#[tokio::test]
async fn the_old_web_token_opens_the_setup_until_it_is_finished_and_nothing_after() {
    for record in &RECORDS {
        let data = left_by(record);
        let what = record.version;
        let clock = stopped_clock();
        let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
        let app = &instance.app;
        let waiting = session(app, None).await;
        assert_eq!(
            waiting,
            json!({
                "state": "not_set_up",
                "old_web_token": true,
                "agents_of_2x_until": "2027-02-14T08:00:00Z",
            }),
            "{what}"
        );
        let people = std::fs::read(state_file(&data, "people.json")).expect("people");
        assert!(
            !holds(&people, OLD_TOKEN),
            "{what}: only a fingerprint is kept"
        );

        // It opens the setup page and nothing else.
        let bearer = Request::builder()
            .uri(GUARDED)
            .header("host", "localhost")
            .header("authorization", format!("Bearer {OLD_TOKEN}"))
            .body(Body::empty())
            .expect("request");
        assert_eq!(
            send(app, bearer).await.status(),
            StatusCode::UNAUTHORIZED,
            "{what}"
        );

        let wrong = trade(app, "not-the-token").await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED, "{what}");
        assert_eq!(body(wrong).await["code"], "wrong_old_token", "{what}");

        // Also after a restart, and longer than a setup link lasts.
        let first = code_for(app, &format!(" {OLD_TOKEN}\n")).await;
        assert_eq!(first, setup_code(data.path(), "setup-link.txt"), "{what}");
        clock.advance(HOUR * 25);
        let later = code_for(app, OLD_TOKEN).await;
        assert_ne!(first, later, "{what}");
        instance.stop().await;
        let instance = start_with(&data, WITHOUT_A_TOKEN, &clock).await;
        let app = &instance.app;
        assert_eq!(code_for(app, OLD_TOKEN).await, later, "{what}");
        assert_eq!(
            finish_setup(&instance, &later).await.status(),
            StatusCode::OK,
            "{what}"
        );

        let dead = trade(app, OLD_TOKEN).await;
        assert_eq!(dead.status(), StatusCode::GONE, "{what}");
        assert_eq!(body(dead).await["code"], "old_token_dead", "{what}");
        assert_eq!(
            session(app, None).await,
            json!({"state": "signed_out"}),
            "{what}"
        );
        let people = read_json(state_file(&data, "people.json"));
        assert_eq!(people.get("old_web_token"), None, "{what}");
        fresh_setup_link(&environment(data.path(), WITH_THE_TOKEN)).expect_err(what);
        instance.stop().await;

        // Nor does a restart with the token still in the environment bring it back.
        let instance = start_with(&data, WITH_THE_TOKEN, &clock).await;
        assert_eq!(
            trade(&instance.app, OLD_TOKEN).await.status(),
            StatusCode::GONE,
            "{what}"
        );
        instance.stop().await;
    }
}

#[tokio::test]
async fn guesses_at_the_old_web_token_are_slowed_like_any_other() {
    let data = left_by(latest());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let mut tries = 0;
    let slowed = loop {
        let answer = trade(&instance.app, &format!("guess-{tries}")).await;
        if answer.status() == StatusCode::TOO_MANY_REQUESTS {
            break answer;
        }
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
        tries += 1;
        assert!(tries < 100, "never slowed");
    };
    assert!(slowed.headers().contains_key("retry-after"));
    // The right one waits too: a guesser must not learn it from that.
    let right = trade(&instance.app, OLD_TOKEN).await;
    assert_eq!(right.status(), StatusCode::TOO_MANY_REQUESTS);
    instance.stop().await;
    let counted = read_json(state_file(&data, "instance.json"))["wrong_guesses"].to_string();
    assert!(counted.contains(&format!("\"links\":{tries}")), "{counted}");
    assert!(
        !counted.contains(&format!("\"nobody\":{tries}")),
        "{counted}"
    );
}

#[tokio::test]
async fn without_an_old_web_token_only_the_setup_link_opens_the_setup() {
    let fresh = data_folder();
    let updated = left_by(latest());
    let blank = left_by(latest());
    let set_to_nothing = [WITH_A_PROXY, ("HATCHDOOR_WEB_BEARER_TOKEN", "  ")];
    for (what, data, settings) in [
        ("a fresh install", &fresh, WITH_THE_TOKEN),
        ("an update without one", &updated, WITHOUT_A_TOKEN),
        ("an empty one", &blank, &set_to_nothing[..]),
    ] {
        let instance = start_with(data, settings, &stopped_clock()).await;
        let waiting = session(&instance.app, None).await;
        assert_eq!(waiting["state"], "not_set_up", "{what}");
        assert_eq!(waiting["old_web_token"], Value::Null, "{what}");
        for token in [OLD_TOKEN, ""] {
            let refused = trade(&instance.app, token).await;
            assert_eq!(refused.status(), StatusCode::GONE, "{what}");
        }
        let code = setup_code(data.path(), "setup-link.txt");
        assert_eq!(
            finish_setup(&instance, &code).await.status(),
            StatusCode::OK,
            "{what}"
        );
        instance.stop().await;
    }
}

/// The browser that signed in with `cookie`.
pub(super) fn browser_with(instance: &TestInstance, cookie: &str) -> Browser {
    let mut browser = Browser::at(instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("name and value");
    browser.cookies.push((name.to_string(), value.to_string()));
    browser
}

/// The settings an instance reads, by key.
async fn settings_of(app: &Router, cookie: &str) -> Vec<Value> {
    let request = Request::builder()
        .uri("/api/settings")
        .header("host", "localhost")
        .header("cookie", cookie)
        .body(Body::empty())
        .expect("request");
    let answer = body(send(app, request).await).await;
    answer["settings"].as_array().expect("settings").clone()
}

#[tokio::test]
async fn an_update_carries_the_settings_over_and_leaves_the_old_file() {
    let data = left_by(latest());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let cookie = instance.set_up(data.path()).await;
    let new_file = state_file(&data, "settings.json");
    assert_eq!(
        read_json(&new_file),
        json!({"schema": 1, "values": {
            "HATCHDOOR_ARCHIVE_PREFIX": "attic/",
            "HATCHDOOR_MCP_ENABLED": "true",
            // What 2.x did without a word in the file. A fresh 3.0 has it on.
            "HATCHDOOR_MCP_WRITE_ENABLED": "false",
        }})
    );
    let settings = settings_of(&instance.app, &cookie).await;
    let prefix = settings
        .iter()
        .find(|each| each["key"] == "HATCHDOOR_ARCHIVE_PREFIX");
    assert_eq!(prefix.expect("setting")["value"], "attic/");
    instance.stop().await;

    // Moved aside, it starts afresh: the old file was for the update alone.
    std::fs::remove_file(&new_file).expect("settings");
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let settings = settings_of(&instance.app, &cookie).await;
    let prefix = settings
        .iter()
        .find(|each| each["key"] == "HATCHDOOR_ARCHIVE_PREFIX");
    assert_ne!(prefix.expect("setting")["value"], "attic/");
    instance.stop().await;
}

#[tokio::test]
async fn a_chosen_settings_file_stays_where_it_is() {
    let data = left_by(latest());
    let chosen = data.path().join("config/mine.json");
    std::fs::create_dir(data.path().join("config")).expect("folder");
    std::fs::rename(data.path().join("cache/settings.json"), &chosen).expect("settings");
    let before = std::fs::read(&chosen).expect("settings");
    let place = chosen.display().to_string();
    let settings = [WITH_A_PROXY, ("HATCHDOOR_SETTINGS_FILE", place.as_str())];
    start_with(&data, &settings, &stopped_clock())
        .await
        .stop()
        .await;

    let copies = copies(&data);
    assert_eq!(
        std::fs::read(copies[0].join("mine.json")).expect("copy"),
        before
    );
    assert!(!state_file(&data, "settings.json").exists());
    let values = read_json(&chosen)["values"].clone();
    // 2.x reads the same file on the way back, its token included.
    assert_eq!(values["HATCHDOOR_MCP_BEARER_TOKEN"], OLD_MCP_TOKEN);
    assert_eq!(values["HATCHDOOR_MCP_WRITE_ENABLED"], "false");
}

#[tokio::test]
async fn a_return_from_2x_leaves_the_settings_of_3_0_alone() {
    let data = left_by(latest());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    instance.set_up(data.path()).await;
    instance.stop().await;
    let file = state_file(&data, "settings.json");
    // Begun afresh, so note changes are on as in every new 3.0.
    let fresh = json!({"schema": 1, "values": {"HATCHDOOR_ARCHIVE_PREFIX": "mine/"}});
    std::fs::write(&file, fresh.to_string()).expect("settings");
    put_back(&data, &copies(&data)[0]);
    start_with(&data, WITH_THE_TOKEN, &stopped_clock())
        .await
        .stop()
        .await;
    assert_eq!(read_json(&file), fresh);
}

/// A move to a later 2.x during the trip is one more version to go back to.
#[tokio::test]
async fn each_version_that_is_left_gets_a_copy_of_its_own() {
    let data = left_by(latest());
    let clock = stopped_clock();
    start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
    put_back(&data, &copies(&data)[0]);
    let mut state = read_json(state_file(&data, "instance.json"));
    state["versions"]["current"] = "2.11.0".into();
    std::fs::write(state_file(&data, "instance.json"), state.to_string()).expect("version");
    // Something of the operator's own, in the same folder.
    std::fs::create_dir(state_file(&data, "saved-copies").join("my_backup")).expect("folder");
    clock.advance(HOUR);
    start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
    let named: Vec<_> = copies(&data)
        .iter()
        .filter_map(|copy| Some(copy.file_name()?.to_str()?.split_once('_')?.0.to_string()))
        .collect();
    assert_eq!(named, ["2.11.0", "2.12.0", "my"]);
}

/// Two folders of the shipped Compose file can be one on the disk.
#[cfg(unix)]
#[tokio::test]
async fn an_update_with_cache_and_state_mounted_from_one_folder_changes_no_setting() {
    let data = left_by(latest());
    let cache = data.path().join("cache");
    std::fs::rename(
        cache.join("settings.json"),
        state_file(&data, "settings.json"),
    )
    .expect("move");
    std::fs::remove_dir_all(&cache).expect("cache");
    std::os::unix::fs::symlink(data.path().join("state"), &cache).expect("one folder");
    start_with(&data, WITH_THE_TOKEN, &stopped_clock())
        .await
        .stop()
        .await;
    let values = read_json(state_file(&data, "settings.json"))["values"].clone();
    assert_eq!(values["HATCHDOOR_MCP_WRITE_ENABLED"], "false");
    assert_eq!(values["HATCHDOOR_ARCHIVE_PREFIX"], "attic/");
}

/// The same with both files named in the one folder.
#[tokio::test]
async fn an_update_with_cache_and_state_in_one_folder_changes_no_setting() {
    let data = left_by(latest());
    std::fs::rename(
        data.path().join("cache/settings.json"),
        state_file(&data, "settings.json"),
    )
    .expect("one folder");
    let index = state_file(&data, "index.sqlite3").display().to_string();
    let settings = [WITH_THE_TOKEN, &[("HATCHDOOR_CACHE_DB", index.as_str())]].concat();
    start_with(&data, &settings, &stopped_clock())
        .await
        .stop()
        .await;
    let values = read_json(state_file(&data, "settings.json"))["values"].clone();
    assert_eq!(values["HATCHDOOR_MCP_WRITE_ENABLED"], "false");
    assert_eq!(values["HATCHDOOR_ARCHIVE_PREFIX"], "attic/");
    assert!(copies(&data)[0].join("settings.json").exists());
}

#[tokio::test]
async fn the_first_admin_owns_every_vault_in_place() {
    for record in &RECORDS {
        let data = left_by(record);
        let what = record.version;
        let before = listed(&data);
        let instance = TestInstance::start_indexed(data.path(), WITH_THE_TOKEN, &stopped_clock())
            .await
            .expect("start");
        let code = code_for(&instance.app, OLD_TOKEN).await;
        let made = finish_setup(&instance, &code).await;
        let cookie = sign_in_cookie_of(&made);
        assert_eq!(listed(&data), before, "{what}");
        let people = read_json(state_file(&data, "people.json"));
        let access = read_json(state_file(&data, "vault-access.json"));
        let vaults = access["vaults"].as_array().expect("vaults");
        assert_eq!(vaults.len(), 2, "{what}");
        for vault in vaults {
            assert_eq!(vault["owner"], people["people"][0]["id"], "{what}");
            assert!(
                before.get(vault["vault_id"].as_str().unwrap()).is_some(),
                "{what}"
            );
        }
        let mut admin = browser_with(&instance, &cookie);
        let shown = listing(&mut admin).await;
        assert!(
            names(&shown["vaults"]).contains(&"Recipes"),
            "{what}: {shown}"
        );
        let found = admin
            .ask("GET", "/api/v1/vaults/all/search?q=boiler", None)
            .await;
        assert_eq!(found.status(), StatusCode::OK, "{what}");
        assert!(body(found).await.to_string().contains("Boiler"), "{what}");
        instance.stop().await;
    }
}

/// Put the copy back as the manual says: its files over the ones 2.x reads.
pub(super) fn put_back(data: &TempDir, copy: &Path) {
    for (file, folder) in [
        ("vaults.json", "state"),
        ("instance.json", "state"),
        ("vault-runtime.json", "state"),
        ("settings.json", "cache"),
    ] {
        let to = data.path().join(folder).join(file);
        if copy.join(file).exists() {
            std::fs::copy(copy.join(file), to).expect("put back");
        } else {
            let _ = std::fs::remove_file(to);
        }
    }
}

pub(super) fn revision(data: &TempDir) -> u64 {
    let list = read_json(state_file(data, "vaults.json"));
    list["revision"].as_u64().expect("revision")
}

/// What 2.x does to its Vault list between two starts of 3.0.
pub(super) fn edit_the_list(
    data: &TempDir,
    edit: impl FnOnce(&mut serde_json::Map<String, Value>),
) {
    let file = state_file(data, "vaults.json");
    let mut list = read_json(&file);
    edit(list["vaults"].as_object_mut().expect("Vaults"));
    list["revision"] = json!(list["revision"].as_u64().expect("revision") + 1);
    std::fs::write(file, list.to_string()).expect("Vault list");
}

#[tokio::test]
async fn back_from_2x_people_are_as_they_were_and_gone_vaults_are_shared_with_nobody() {
    let data = left_by(latest());
    let clock = stopped_clock();
    // Rules that differ from the default: they did not change either.
    let settings = [WITH_THE_TOKEN, &[("HATCHDOOR_SECOND_STEP", "admins")]].concat();
    let instance = start_with(&data, &settings, &clock).await;
    let cookie = instance.set_up(data.path()).await;
    let family = listed(&data)
        .as_object()
        .expect("Vaults")
        .iter()
        .find(|(_, vault)| vault["name"] == "Family")
        .map(|(id, _)| id.clone())
        .expect("Family");
    let mut admin = browser_with(&instance, &cookie);
    let (anna, _) = invite(&mut admin, "Anna").await;
    assert_eq!(
        share(&mut admin, &family, &anna, "read_write").await,
        StatusCode::NO_CONTENT
    );
    instance.stop().await;
    let files = [
        "people.json",
        "sign-ins.json",
        "agent-keys.json",
        "settings.json",
    ];
    let now = |data: &TempDir| files.map(|file| std::fs::read(state_file(data, file)).expect(file));
    let before = now(&data);
    let recorded = activity(&data).len();

    put_back(&data, &copies(&data)[0]);
    let added = "0b9c5a0e-6a51-4a3c-9d2b-1f2e3d4c5b6a";
    let garden = data.path().join("vault/garden");
    std::fs::create_dir(&garden).expect("Vault folder");
    edit_the_list(&data, |vaults| {
        vaults.clear();
        vaults.insert(
            added.to_string(),
            json!({"name": "Garden", "enabled": true, "exclude_patterns": [],
                "source": {"type": "local", "path": garden}}),
        );
    });

    clock.advance(HOUR);
    let instance = start_with(&data, &settings, &clock).await;
    assert_eq!(now(&data), before);
    assert_eq!(
        session(&instance.app, Some(&cookie)).await["state"],
        "signed_in"
    );
    assert_eq!(
        trade(&instance.app, OLD_TOKEN).await.status(),
        StatusCode::GONE
    );
    let access = read_json(state_file(&data, "vault-access.json"));
    let on_file = |id: &str| {
        let vaults = access["vaults"].as_array().expect("vaults");
        vaults
            .iter()
            .find(|vault| vault["vault_id"] == *id)
            .cloned()
    };
    assert_eq!(on_file(added), None, "nobody owns what 2.x added");
    assert_eq!(on_file(&family).expect("on file")["grants"], json!([]));
    let entries = activity(&data);
    let [entry] = &entries[recorded..] else {
        panic!("one entry: {:?}", &entries[recorded..]);
    };
    assert_eq!(entry["action"], "vault_sharing_stopped");
    assert_eq!(
        entry["vault"],
        json!({"vault_id": family, "name": "Family"})
    );
    assert_eq!(entry["person"]["sign_in_name"], "Anna");
    instance.stop().await;
    start_with(&data, &settings, &clock).await.stop().await;
    assert_eq!(activity(&data).len(), entries.len(), "it ended once");
}

/// Hatchdoor writes an empty list when the file is gone. The right one can still
/// come back.
#[tokio::test]
async fn a_lost_vault_list_ends_no_sharing() {
    let data = left_by(latest());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    let cookie = instance.set_up(data.path()).await;
    let vault = listed(&data)
        .as_object()
        .expect("Vaults")
        .keys()
        .next()
        .cloned();
    let mut admin = browser_with(&instance, &cookie);
    let (anna, _) = invite(&mut admin, "Anna").await;
    assert_eq!(
        share(&mut admin, &vault.expect("Vault"), &anna, "read").await,
        StatusCode::NO_CONTENT
    );
    // One that can still be brought back is no sign that the list is whole.
    let other = listed(&data)
        .as_object()
        .expect("Vaults")
        .keys()
        .next_back()
        .cloned();
    let removed = format!(
        "/api/v1/vaults/{}?expected_registry_revision={}",
        other.expect("Vault"),
        revision(&data)
    );
    let removed = admin.ask("DELETE", &removed, None).await;
    assert!(removed.status().is_success(), "{}", body(removed).await);
    instance.stop().await;
    let access = || read_json(state_file(&data, "vault-access.json"));
    let before = access();
    std::fs::remove_file(state_file(&data, "vaults.json")).expect("lost");
    start_with(&data, WITH_THE_TOKEN, &stopped_clock())
        .await
        .stop()
        .await;
    assert_eq!(listed(&data), json!({}));
    assert_eq!(access(), before);
}

/// Neither a demo that gets people nor an instance whose bookkeeping file
/// somebody deleted ever ran 2.x.
#[tokio::test]
async fn an_instance_that_began_on_3_0_is_never_taken_for_an_update() {
    let data = data_folder();
    let demo = [WITH_THE_TOKEN, &[("HATCHDOOR_DEMO_MODE", "true")]].concat();
    start_with(&data, &demo, &stopped_clock())
        .await
        .stop()
        .await;
    assert!(state_file(&data, "vaults.json").exists());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "not_set_up"})
    );
    let cookie = instance.set_up(data.path()).await;
    let changes = |settings: Vec<Value>| {
        let mut all = settings.into_iter();
        all.find(|each| each["key"] == "HATCHDOOR_MCP_WRITE_ENABLED")
            .expect("setting")
    };
    assert_eq!(
        changes(settings_of(&instance.app, &cookie).await)["value"],
        "true"
    );
    instance.stop().await;

    std::fs::remove_file(state_file(&data, "instance.json")).expect("deleted");
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    assert_eq!(
        changes(settings_of(&instance.app, &cookie).await)["value"],
        "true"
    );
    instance.stop().await;
    assert_eq!(copies(&data).len(), 0);
}

/// The poll times of Git Vaults change between starts.
#[tokio::test]
async fn starts_over_a_damaged_people_file_keep_the_copy_there_is() {
    let data = left_by(latest());
    start_with(&data, WITH_THE_TOKEN, &stopped_clock())
        .await
        .stop()
        .await;
    let first = copies(&data);
    put_back(&data, &first[0]);
    std::fs::write(state_file(&data, "people.json"), "{").expect("damage");
    let clock = stopped_clock();
    for round in 0..4 {
        clock.advance(HOUR);
        let runtime = json!({"schema_version": 1, "round": round}).to_string();
        std::fs::write(state_file(&data, "vault-runtime.json"), runtime).expect("poll times");
        start_with(&data, WITH_THE_TOKEN, &clock).await.stop().await;
    }
    assert_eq!(copies(&data), first);
}

#[tokio::test]
async fn a_damaged_people_file_is_named_with_the_saved_copies() {
    let data = left_by(latest());
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    instance.set_up(data.path()).await;
    instance.stop().await;
    let copy = copies(&data)[0].display().to_string();
    std::fs::write(
        state_file(&data, "people.json"),
        "{\"schema_version\": 1, \"peo",
    )
    .unwrap();

    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::ERROR));
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    drop(guard);
    let settings = environment(data.path(), WITH_THE_TOKEN);
    for said in [
        logs.lines().join("\n"),
        fresh_setup_link(&settings).expect_err("damaged"),
        reset_link(&settings, FIRST_ADMIN).expect_err("damaged"),
    ] {
        assert!(said.contains("people.json"), "{said}");
        assert!(said.contains(&copy), "{said}");
        assert!(said.contains("no people in it"), "{said}");
    }
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "damaged"})
    );
    let traded = trade(&instance.app, OLD_TOKEN).await;
    assert_eq!(traded.status(), StatusCode::SERVICE_UNAVAILABLE);
    instance.stop().await;
}

#[tokio::test]
async fn without_its_state_folder_an_instance_is_a_fresh_install() {
    let data = left_by(latest());
    let home = data.path().join("people/Anna/Diary");
    std::fs::create_dir_all(&home).expect("home folder");
    std::fs::write(home.join("Today.md"), "# Today\n").expect("note");
    std::fs::remove_dir_all(data.path().join("state")).expect("lost");
    let kept = || ["vault", "people"].map(|folder| contents_under(&data.path().join(folder)));
    let before = kept();
    let instance = start_with(&data, WITH_THE_TOKEN, &stopped_clock()).await;
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "not_set_up"})
    );
    assert_eq!(listed(&data), json!({}));
    assert_eq!(copies(&data).len(), 0);
    instance.set_up(data.path()).await;
    instance.stop().await;
    let mut after = kept();
    // The first admin got a home folder of their own, with nothing in it.
    after.iter_mut().for_each(|files| files.sort());
    let mut before = before;
    before.iter_mut().for_each(|files| files.sort());
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_start_from_before_2_5_stops_and_names_the_two_steps() {
    let data = data_folder();
    let settings = data.path().join("cache/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).expect("folder");
    std::fs::write(
        &settings,
        json!({"schema": 1, "values": {"HATCHDOOR_GIT_REMOTE": "https://127.0.0.1:9/a.git"}})
            .to_string(),
    )
    .expect("settings");
    let before = contents_under(data.path());
    let refused = TestInstance::start(data.path(), WITH_THE_TOKEN, &stopped_clock())
        .await
        .err()
        .expect("too old");
    assert!(
        refused.reason.contains("2.5.0 to 2.7.x"),
        "{}",
        refused.reason
    );
    assert_eq!(contents_under(data.path()), before);
}
