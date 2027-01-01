//! What a key at manage and one at admin do that no other key does, and what
//! both are kept from, through the assembled router.

use super::agent_keys::{DAY, *};
use super::managing::{joined, own_id, people, role};
use super::own_page::{Browser, CHROME, FIREFOX, SECOND_KEY, made};
use super::sign_in_service::{CONNECT as CONNECT_SERVICE, arrives, form, prove_as_joined, ties};
use super::stand_in_service::{StandIn, lotte, robin};
use super::vault_access::{came_to, listing, share};
use super::*;
use crate::people::code_shown;
use crate::server::test_instance::mcp_tool_call;
use crate::vault_runtime::{VaultGitStatus, VaultRuntimeError};

/// What a tool answered, once it did.
fn data(answer: &Value) -> &Value {
    assert_eq!(came(answer), "ok", "{answer:#}");
    let answered = &answer["result"]["structuredContent"];
    answered.get("data").unwrap_or(answered)
}

fn revision(here: &Shared) -> u64 {
    super::own_vaults::list_revision(&here.data)
}

fn on(vault: &str) -> Value {
    json!({ "vault_id": vault })
}

fn at_revision(here: &Shared, vault: &str) -> Value {
    json!({ "vault_id": vault, "expected_registry_revision": revision(here) })
}

/// An edit that gives the Vault another name and keeps the rest.
pub(super) fn renamed(here: &Shared, listed: &Value, name: &str) -> Value {
    json!({
        "vault_id": listed["vault_id"],
        "expected_registry_revision": revision(here),
        "name": name,
        "source": listed["source"],
    })
}

pub(super) async fn vault_in_the_list(here: &Shared, secret: &str, vault: &str) -> Value {
    let answer = here.call(secret, "list_vaults", json!({})).await;
    let listed = data(&answer)["vaults"].as_array().expect("Vaults").clone();
    let found = listed.into_iter().find(|each| each["vault_id"] == vault);
    found.unwrap_or_else(|| panic!("{vault} in {answer:#}"))
}

/// Each thing an owner does, with a manage key: on a Vault its person owns it
/// happens, and on one they were only granted the refusal says both levels.
#[tokio::test]
async fn a_manage_key_does_its_owners_work_and_only_on_their_own_vaults() {
    let mut here = shared().await;
    let (_, owners) = here.admins(asked("Keeper", "manage")).await;
    let (_, granted) = here.anns(asked("Ann's keeper", "manage")).await;
    let (family, ann_id) = (here.family.clone(), here.ann_id.clone());

    // Ann has read and write on "Family", and nothing here gets her more.
    let as_she_sees_it = vault_in_the_list(&here, &granted, &family).await;
    assert_eq!(as_she_sees_it["source"], Value::Null);
    let as_the_owner_does = vault_in_the_list(&here, &owners, &family).await;
    assert_eq!(as_the_owner_does["archive_folder"], "old/");
    assert_eq!(as_the_owner_does["access"]["level"], "owner");
    let with_ann = json!({ "vault_id": family, "person_id": ann_id, "level": "read" });
    let without_ann = json!({ "vault_id": family, "person_id": ann_id });
    let before = listing(&mut here.admin).await;
    for (tool, arguments) in [
        ("share_vault", with_ann.clone()),
        (
            "stop_sharing_vault",
            json!({ "vault_id": family, "person_id": "somebody" }),
        ),
        ("edit_vault", renamed(&here, &as_the_owner_does, "Mine now")),
        ("publish_recovery_branch", on(&family)),
        ("disable_vault", at_revision(&here, &family)),
        ("enable_vault", at_revision(&here, &family)),
        ("disconnect_vault", at_revision(&here, &family)),
    ] {
        let refused = here.call(&granted, tool, arguments).await;
        assert_eq!(came(&refused), "vault_access_too_low", "{tool}");
        let said = refused.to_string();
        assert!(
            said.contains("its person has only read and write"),
            "{tool}: {said}"
        );
        assert!(said.contains("needs manage"), "{tool}: {said}");
    }
    assert_eq!(listing(&mut here.admin).await, before);

    let listed = here.call(&owners, "list_people", json!({})).await;
    let people = data(&listed)["people"].as_array().expect("people").clone();
    assert!(
        people
            .iter()
            .any(|each| each["id"] == json!(ann_id) && each["sign_in_name"] == "Ann")
    );
    data(&here.call(&owners, "share_vault", with_ann).await);
    let shared = &vault_in_the_list(&here, &owners, &family).await["access"]["shared_with"];
    assert_eq!(shared[0]["sign_in_name"], "Ann");
    assert_eq!(shared[0]["level"], "read");
    data(&here.call(&owners, "stop_sharing_vault", without_ann).await);
    assert_eq!(here.reads(&granted, &family).await, "vault_not_found");
    let edit = renamed(&here, &as_the_owner_does, "Household");
    assert_eq!(edit["source"], json!({ "type": "local" }));
    let edited = here.does(&owners, "edit_vault", edit).await;
    assert_eq!(edited["vault"]["name"], "Household");
    // It gets as far as the Vault, which has no remote to publish to.
    let published = here
        .call(&owners, "publish_recovery_branch", on(&family))
        .await;
    assert_eq!(came(&published), "capability_unavailable");
    for (tool, enabled) in [("disable_vault", false), ("enable_vault", true)] {
        let turned = here.call(&owners, tool, at_revision(&here, &family)).await;
        assert_eq!(data(&turned)["vault"]["enabled"], enabled, "{tool}");
    }
    data(
        &here
            .call(&owners, "disconnect_vault", at_revision(&here, &family))
            .await,
    );
    assert!(!listing(&mut here.admin).await.to_string().contains(&family));
    here.instance.stop().await;
}

/// An admin key as an admin asks for it: 90 days, as the page suggests.
fn asked_admin(here: &Shared, name: &str) -> Value {
    let mut key = asked(name, "admin");
    key["ends_at"] = end_in(here, 90);
    key
}

fn end_in(here: &Shared, days: u32) -> Value {
    json!(crate::people::written_time(
        here.instance.now() + days * DAY
    ))
}

impl Shared {
    /// The secret of an admin key the first admin makes.
    async fn admin_key(&mut self, name: &str) -> String {
        let key = asked_admin(self, name);
        self.admins(key).await.1
    }

    /// What a tool answers, once it does. A client may refuse to send what the
    /// tool's own schema does not take, so this sends nothing else.
    async fn does(&self, secret: &str, tool: &str, arguments: Value) -> Value {
        let shown = listed_tools(&self.instance.app, secret).await;
        let shown = shown.iter().find(|each| each["name"] == tool);
        let schema = &shown.unwrap_or_else(|| panic!("{tool} is listed"))["inputSchema"];
        let schema = jsonschema::validator_for(schema).expect("a schema");
        assert!(schema.is_valid(&arguments), "{tool} takes no {arguments:#}");
        data(&self.call(secret, tool, arguments).await).clone()
    }

    async fn comes_to(&self, secret: &str, tool: &str, arguments: Value) -> String {
        came(&self.call(secret, tool, arguments).await)
    }

    /// The entries since `after`, each with its actor's name and key checked.
    fn entries_by(&self, after: usize, person: &str, key: &str) -> Vec<Value> {
        let entries = activity(&self.data).split_off(after);
        for entry in &entries {
            assert_eq!(entry["actor"]["sign_in_name"], person, "{entry}");
            assert_eq!(entry["actor"]["key"]["name"], key, "{entry}");
            assert_eq!(entry["way_in"], "agent_key", "{entry}");
        }
        entries
    }
}

fn new_vault(here: &Shared, name: &str, source: Value) -> Value {
    super::own_vaults::adding(&here.data, name, source)
}

#[tokio::test]
async fn a_vault_an_agent_adds_is_its_persons_and_joins_the_vaults_of_its_key() {
    let mut here = shared_with_homes().await;
    let picks_one =
        json!({ "name": "Gardener", "level": "manage", "vaults": only(&[&here.family]) });
    let (id, secret) = here.anns(picks_one).await;
    let (_, writing) = here.anns(asked("Writer", "read_write")).await;

    let garden = new_vault(&here, "Garden", json!({ "type": "new_folder" }));
    let refused = here.call(&writing, "create_vault", garden.clone()).await;
    assert_eq!(came(&refused), "vault_access_too_low");
    assert!(refused.to_string().contains("needs manage"), "{refused}");

    let before = activity(&here.data).len();
    let added = here.does(&secret, "create_vault", garden).await["vault"].clone();
    assert!(here.data.path().join("people/Ann/Garden").is_dir());
    assert_eq!(added["access"]["level"], "owner");
    assert_eq!(added["access"]["owner"]["sign_in_name"], "Ann");
    assert_eq!(added["source"], json!({ "type": "local" }));
    let from_git = json!({
        "type": "managed_git", "repository_url": "https://example.invalid/n.git", "mode": "two_way"
    });
    let cloned = new_vault(&here, "Cloned", from_git);
    let cloned = here.does(&secret, "create_vault", cloned).await["vault"].clone();
    assert!(here.data.path().join("people/Ann/Cloned").is_dir());
    let actions = here.entries_by(before, "Ann", "Gardener");
    assert_eq!(actions.len(), 2);
    assert!(actions.iter().all(|entry| entry["action"] == "vault_added"));

    // Its Git settings are hers to change, and its recovery branch to ask for.
    let ours = cloned["vault_id"].as_str().expect("an ID").to_string();
    let before = activity(&here.data).len();
    for mode in ["pull_only", "two_way"] {
        let listed = vault_in_the_list(&here, &secret, &ours).await;
        let mut edit = renamed(&here, &listed, "Cloned");
        assert_eq!(edit["source"].get("repository_path"), None);
        edit["source"]["mode"] = json!(mode);
        let edited = here.does(&secret, "edit_vault", edit).await;
        assert_eq!(edited["vault"]["source"]["mode"], mode);
    }
    let running = here.instance.running_vault(ours.parse().expect("an ID"));
    let published = async {
        loop {
            // The first download, which cannot work here, may still end and
            // write its own failure over this one.
            let conflict = VaultRuntimeError {
                code: crate::git::CONFLICT_CODE.to_string(),
                message: "both sides changed".to_string(),
                retryable: true,
                detail: None,
            };
            let stopped = running.set_git_status(VaultGitStatus::Unavailable, Some(conflict));
            stopped.expect("the Vault runs");
            let asked = here.call(&secret, "publish_recovery_branch", on(&ours));
            if came(&asked.await) == "ok" {
                return;
            }
        }
    };
    let published = tokio::time::timeout(std::time::Duration::from_secs(20), published);
    published.await.expect("a recovery branch is asked for");
    let actions = here.entries_by(before, "Ann", "Gardener");
    let actions: Vec<&Value> = actions.iter().map(|entry| &entry["action"]).collect();
    assert_eq!(
        actions,
        [
            "vault_settings_changed",
            "vault_settings_changed",
            "recovery_branch_asked"
        ]
    );

    let own = here.ann.ask("GET", "/api/v1/me", None).await;
    let keys = body(own).await["agent_keys"]
        .as_array()
        .expect("keys")
        .clone();
    let key = keys.into_iter().find(|key| key["id"] == json!(id));
    assert_eq!(
        key.expect("the key")["vaults"],
        json!({ "picked": [here.family, added["vault_id"], cloned["vault_id"]] })
    );
    let garden = added["vault_id"].as_str().expect("an ID");
    vault_in_the_list(&here, &secret, garden).await;
    here.does(&secret, "disable_vault", at_revision(&here, garden))
        .await;
    here.instance.stop().await;
}

#[tokio::test]
async fn an_admin_key_connects_a_folder_inside_the_mount_and_a_manage_key_none() {
    let mut here = shared_with_homes().await;
    let admins = here.admin_key("House keeper").await;
    let (_, manages) = here.admins(asked("Keeper", "manage")).await;
    let folder = |name: &str| {
        let folder = here.data.path().join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        json!({ "type": "local", "path": folder })
    };
    let (inside, outside) = (folder("vault/recipes"), folder("elsewhere"));
    let elsewhere = folder("vault/recipes-2");

    let connect = |source: &Value| new_vault(&here, "Recipes", source.clone());
    for source in [&inside, &outside] {
        let refused = here.call(&manages, "create_vault", connect(source)).await;
        assert_eq!(came(&refused), "vault_folder_needs_admin");
        let said = "This agent key has manage, and that needs admin.";
        assert!(refused.to_string().contains(said), "{refused}");
    }
    let came = here
        .comes_to(&admins, "create_vault", connect(&outside))
        .await;
    assert_eq!(came, "vault_path_outside_mount");
    let made = here.does(&admins, "create_vault", connect(&inside)).await["vault"].clone();
    assert_eq!(made["access"]["level"], "owner");
    let recipes = made["vault_id"].as_str().expect("an ID").to_string();

    // The same for the folder of a Vault that is there.
    here.does(&admins, "disable_vault", at_revision(&here, &recipes))
        .await;
    for (secret, source, comes_to) in [
        (&manages, &elsewhere, "vault_folder_needs_admin"),
        (&manages, &outside, "vault_folder_needs_admin"),
        (&admins, &outside, "vault_path_outside_mount"),
        (&admins, &elsewhere, "ok"),
    ] {
        let mut edit = at_revision(&here, &recipes);
        edit["name"] = json!("Recipes");
        edit["source"] = source.clone();
        edit["confirm_identity_change"] = json!(true);
        let came = here.comes_to(secret, "edit_vault", edit).await;
        assert_eq!(came, comes_to, "{source}");
    }
    here.instance.stop().await;
}

#[tokio::test]
async fn an_admin_key_reads_another_persons_vault_only_after_a_grant_that_shows() {
    let mut here = shared_with_homes().await;
    let secret = here.admin_key("House keeper").await;
    let garden = super::own_vaults::add_by_name(&here.data, &mut here.ann, "Garden").await;
    let garden = super::own_vaults::id_of(&garden);
    std::fs::write(
        here.data.path().join("people/Ann/Garden/Home.md"),
        "# Home\n",
    )
    .expect("note");

    let listed = here.does(&secret, "list_vaults", json!({})).await;
    assert_eq!(listed["unreadable_vaults"][0]["vault_id"], json!(garden));
    assert_eq!(here.reads(&secret, &garden).await, "vault_not_found");
    let everywhere = json!({ "scope": "all", "text": "Home" });
    let found = here.call(&secret, "find_text", everywhere).await;
    assert!(!found.to_string().contains(&garden), "{found}");

    let me = own_id(&mut here.admin).await;
    let to_itself = json!({ "vault_id": garden, "person_id": me, "level": "read" });
    let before = activity(&here.data).len();
    here.does(&secret, "share_vault", to_itself).await;
    let entries = here.entries_by(before, FIRST_ADMIN, "House keeper");
    assert_eq!(entries[0]["action"], "vault_shared");
    assert_eq!(entries[0]["person"]["sign_in_name"], FIRST_ADMIN);
    assert_eq!(here.reads(&secret, &garden).await, "ok");
    let hers = listing(&mut here.ann).await;
    let hers = hers["vaults"].as_array().expect("Vaults").iter();
    let shown = hers
        .clone()
        .find(|vault| vault["vault_id"] == json!(garden));
    let with = &shown.expect("Garden")["access"]["shared_with"][0];
    assert_eq!(with["sign_in_name"], FIRST_ADMIN);
    assert_eq!(with["level"], "read");
    here.instance.stop().await;
}

/// The people's work, the groups', the keys', the Vaults' and the settings',
/// each with what it writes into the record.
#[tokio::test]
async fn an_admin_key_does_an_admins_work_and_each_act_is_on_record() {
    let mut here = shared_with_homes().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let secret = here.admin_key("House keeper").await;
    let text = |value: &Value| value.as_str().expect("text").to_string();
    let (family, ann) = (here.family.clone(), here.ann_id.clone());
    let begun = activity(&here.data).len();

    let added = json!({ "sign_in_name": "Ben" });
    let ben = here.does(&secret, "add_person", added).await;
    assert!(text(&ben["invite"]["link"]).starts_with("http://localhost/invite#"));
    let ben = text(&ben["person_id"]);
    let him = json!({ "person_id": ben });
    here.does(&secret, "make_invite_link", him.clone()).await;
    let renamed = json!({ "person_id": ben, "sign_in_name": "Benjamin" });
    here.does(&secret, "rename_person", renamed).await;
    let link = here
        .does(&secret, "make_reset_link", json!({ "person_id": ann }))
        .await;
    assert!(text(&link["link"]).starts_with("http://localhost/reset#"));
    here.does(&secret, "cancel_reset_link", json!({ "person_id": ann }))
        .await;
    here.does(&secret, "remove_authenticator", json!({ "person_id": ann }))
        .await;

    let group = json!({ "name": "Cooks", "person_ids": [ann] });
    let group = text(&here.does(&secret, "add_group", group).await["group_id"]);
    let renamed = json!({ "group_id": group, "name": "Bakers" });
    here.does(&secret, "rename_group", renamed).await;
    let in_it = json!({ "group_id": group, "person_id": ben });
    here.does(&secret, "add_person_to_group", in_it.clone())
        .await;
    here.does(&secret, "remove_person_from_group", in_it).await;
    let with_them = json!({ "vault_id": here.diary, "group_id": group, "level": "read" });
    here.does(&secret, "share_vault", with_them).await;
    here.does(&secret, "remove_group", json!({ "group_id": group }))
        .await;

    let mut key = asked("Ann's reader", "read");
    key["person_id"] = json!(ann);
    let key = here.does(&secret, "make_agent_key", key).await;
    assert_eq!(key["address"], "http://localhost/mcp");
    let anns = text(&key["key"]);
    assert_eq!(here.reads(&anns, &family).await, "ok");
    let its = json!({ "person_id": ann, "key_id": key["key_id"] });
    let mut change = its.clone();
    change["level"] = json!("read_write");
    here.does(&secret, "change_agent_key", change).await;
    assert_eq!(here.writes(&anns, &family).await, "ok");
    here.does(&secret, "cancel_agent_key", its).await;
    assert_eq!(
        received(&here.instance.app, &anns).await,
        StatusCode::UNAUTHORIZED
    );

    let listed = vault_in_the_list(&here, &secret, &family).await;
    here.does(
        &secret,
        "edit_vault",
        renamed_whole(&here, &listed, "Household"),
    )
    .await;
    let turned = [("disable_vault", &family), ("enable_vault", &family)];
    for (tool, vault) in turned {
        here.does(&secret, tool, at_revision(&here, vault)).await;
    }
    let mut give = at_revision(&here, &family);
    give["person_id"] = json!(ann);
    here.does(&secret, "give_vault", give).await;
    assert!(here.data.path().join("people/Ann/family/Home.md").is_file());
    // All of it on a Vault that is not its admin's own any more.
    let listed = here.does(&secret, "list_vaults", json!({})).await;
    let listed = listed["unreadable_vaults"][0].clone();
    assert_eq!(listed["vault_id"], json!(family));
    let mut edit = renamed_whole(&here, &listed, "Household");
    edit["archive_folder"] = json!("attic");
    let edited = here.does(&secret, "edit_vault", edit).await;
    assert_eq!(edited["vault"]["archive_folder"], "attic/");
    for tool in ["disable_vault", "enable_vault"] {
        here.does(&secret, tool, at_revision(&here, &family)).await;
    }
    let mut with_him = json!({ "vault_id": family, "person_id": ben, "level": "read" });
    here.does(&secret, "share_vault", with_him.clone()).await;
    with_him.as_object_mut().expect("an object").remove("level");
    here.does(&secret, "stop_sharing_vault", with_him).await;
    here.does(&secret, "disconnect_vault", at_revision(&here, &family))
        .await;
    let removed = here.does(&secret, "list_removed_vaults", json!({})).await;
    assert_eq!(removed["vaults"][0]["owner"]["sign_in_name"], "Ann");
    here.does(&secret, "bring_back_vault", at_revision(&here, &family))
        .await;

    let settings = json!({ "HATCHDOOR_NOTE_WIDTH": "wide" });
    let saved = here
        .does(&secret, "change_settings", json!({ "settings": settings }))
        .await;
    let width = |settings: &Value| {
        let all = settings["settings"].as_array().expect("settings").clone();
        let width = all
            .into_iter()
            .find(|each| each["key"] == "HATCHDOOR_NOTE_WIDTH");
        width.expect("the width")["value"].clone()
    };
    assert_eq!(width(&saved), "wide");
    assert_eq!(
        width(&here.does(&secret, "get_settings", json!({})).await),
        "wide"
    );
    here.does(&secret, "remove_person", him).await;
    let left = people(&mut here.admin).await;
    assert!(left.iter().all(|person| person["id"] != json!(ben)));

    let entries = here.entries_by(begun, FIRST_ADMIN, "House keeper");
    let actions: Vec<&str> = entries
        .iter()
        .filter_map(|each| each["action"].as_str())
        .collect();
    assert_eq!(
        actions,
        [
            "person_added",
            "invite_made_again",
            "person_renamed",
            "reset_link_made",
            "reset_link_cancelled",
            "authenticator_removed",
            "group_added",
            "person_put_in_group",
            "group_renamed",
            "person_put_in_group",
            "person_taken_out_of_group",
            "vault_shared",
            "group_removed",
            "vault_sharing_stopped",
            "key_made",
            "key_changed",
            "key_cancelled",
            "vault_renamed",
            "vault_turned_off",
            "vault_turned_on",
            "vault_given_away",
            "vault_sharing_stopped",
            "vault_settings_changed",
            "vault_turned_off",
            "vault_turned_on",
            "vault_shared",
            "vault_sharing_stopped",
            "vault_removed",
            "vault_brought_back",
            "instance_settings_changed",
            "person_removed",
        ]
    );
    let settings = &entries[entries.len() - 2]["settings"];
    assert_eq!(*settings, json!(["HATCHDOOR_NOTE_WIDTH"]));
    here.instance.stop().await;
}

/// [`renamed`] for whoever sees the folder.
fn renamed_whole(here: &Shared, listed: &Value, name: &str) -> Value {
    let mut edit = renamed(here, listed, name);
    for kept in ["exclude_patterns", "archive_folder", "commit_identity"] {
        edit[kept] = listed[kept].clone();
    }
    edit
}

#[tokio::test]
async fn an_admin_key_touches_no_admin_no_admin_key_and_no_protection_setting() {
    let mut here = shared().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let (key_id, secret) = here.admins(asked_admin(&here, "House keeper")).await;
    let ann = here.ann_id.clone();
    let me = own_id(&mut here.admin).await;
    let (bens_id, mut ben) = joined(&here.instance, &mut here.admin, "Ben").await;
    let proof = here.instance.next_code();
    let raise = json!({ "admin": true, "proof": proof });
    assert_eq!(
        came_to(&mut here.admin, "PUT", &role(&bens_id), Some(raise))
            .await
            .0,
        204
    );
    let (ordinary, _) = here.admins(asked("Reader", "read")).await;
    let (second, _) = here.admins(asked_admin(&here, "Night shift")).await;
    let mut bens = Vec::new();
    for asked in [
        asked("Ben's reader", "read"),
        asked_admin(&here, "Ben's own"),
    ] {
        let made = make_at(&mut ben, &here.instance, SECOND_KEY, KEYS, asked).await;
        bens.push(made.0);
    }
    let everyone = people(&mut here.admin).await;
    let record = activity(&here.data).len();

    let mut tried = Vec::new();
    for admin in [&me, &bens_id] {
        let them = json!({ "person_id": admin });
        let with = |more: Value| {
            let mut arguments = them.clone();
            for (name, value) in more.as_object().expect("an object") {
                arguments[name] = value.clone();
            }
            arguments
        };
        tried.extend([
            ("rename_person", with(json!({ "sign_in_name": "Nobody" }))),
            ("remove_person", them.clone()),
            ("make_reset_link", them.clone()),
            ("cancel_reset_link", them.clone()),
            ("remove_authenticator", them.clone()),
            ("remove_outside_account", them.clone()),
            ("make_agent_key", with(asked_admin(&here, "Mine"))),
        ]);
        // Of its own admin no admin key, itself included, and of another admin
        // no key at all.
        let keys = if admin == &me {
            vec![&key_id, &second]
        } else {
            bens.iter().collect()
        };
        for key in keys {
            for change in [
                json!({ "name": "Mine" }),
                json!({ "ends_at": end_in(&here, 10) }),
                json!({ "ends_at": end_in(&here, 300) }),
                json!({ "level": "read" }),
                json!({ "level": "read", "vaults": only(&[&here.family]) }),
                json!({ "level": "admin" }),
            ] {
                let mut change = with(change);
                change["key_id"] = json!(key);
                tried.push(("change_agent_key", change));
            }
            tried.push(("cancel_agent_key", with(json!({ "key_id": key }))));
        }
    }
    let for_ben = |level: &str| {
        let mut key = asked("Mine", level);
        key["person_id"] = json!(bens_id);
        key
    };
    tried.extend(["read", "read_write", "manage"].map(|level| ("make_agent_key", for_ben(level))));
    let raise = json!({
        "person_id": me, "key_id": ordinary, "level": "admin", "ends_at": end_in(&here, 10),
    });
    tried.push(("change_agent_key", raise));
    let mut for_ann = asked_admin(&here, "Mine");
    for_ann["person_id"] = json!(ann);
    tried.push(("make_agent_key", for_ann));
    for (tool, arguments) in tried {
        let came = here.comes_to(&secret, tool, arguments.clone()).await;
        assert_eq!(came, "not_for_an_agent_key", "{tool} {arguments}");
    }
    // Nor does a key of somebody else become one.
    let (anns, _) = here.anns(asked("Ann's", "read")).await;
    let raise = json!({ "person_id": ann, "key_id": anns, "level": "admin" });
    let raised = here.comes_to(&secret, "change_agent_key", raise).await;
    assert_eq!(raised, "not_for_an_agent_key");

    for (key, value) in [
        ("HATCHDOOR_MCP_ENABLED", "false"),
        ("HATCHDOOR_MCP_WRITE_ENABLED", "false"),
        ("HATCHDOOR_MCP_ALLOWED_ORIGINS", "https://example.com"),
        ("HATCHDOOR_PUBLIC_URL", "https://example.com"),
        ("HATCHDOOR_USAGE_REPORT_ENABLED", "true"),
    ] {
        // Not even beside one it may change.
        let both = json!({ "settings": { "HATCHDOOR_NOTE_WIDTH": "full", key: value } });
        let refused = here.call(&secret, "change_settings", both).await;
        assert_eq!(came(&refused), "not_for_an_agent_key", "{key}");
        assert!(refused.to_string().contains(key), "{refused}");
    }
    let settings = here
        .does(&secret, "get_settings", json!({}))
        .await
        .to_string();
    assert!(!settings.contains("full"), "{settings}");
    assert!(!settings.contains("HATCHDOOR_PUBLIC_URL"), "{settings}");

    // No tool deletes the files of a removed Vault, and the web app's own
    // address for it takes no key.
    here.does(&secret, "disconnect_vault", at_revision(&here, &here.diary))
        .await;
    let delete = format!("/api/v1/removed-vaults/{}/delete-files", here.diary);
    let app = &here.instance.app;
    assert_eq!(
        over_the_web(app, &secret, "POST", &delete).await,
        StatusCode::UNAUTHORIZED
    );
    assert!(here.data.path().join("vault/diary/Home.md").is_file());

    // The admins and their keys are as they were.
    let admins = |people: &[Value]| -> Vec<Value> {
        let admins = people.iter().filter(|person| person["admin"] == true);
        let kept = admins.cloned().map(|mut person| {
            for key in person["agent_keys"].as_array_mut().expect("keys") {
                key["last_used_at"] = Value::Null;
            }
            person
        });
        kept.collect()
    };
    let now = people(&mut here.admin).await;
    assert_eq!(admins(&now).len(), 2);
    assert_eq!(admins(&now), admins(&everyone));
    let since = activity(&here.data).split_off(record);
    let actions: Vec<&Value> = since.iter().map(|each| &each["action"]).collect();
    assert_eq!(actions, ["key_made", "vault_removed"]);
    here.instance.stop().await;
}

/// The person of the agent is an admin, and its key reaches what a key they
/// made themselves would.
#[tokio::test]
async fn an_admin_key_makes_its_own_admin_ordinary_keys_that_reach_no_more_than_others() {
    let mut here = shared_with_homes().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let secret = here.admin_key("Claude Code").await;
    let me = own_id(&mut here.admin).await;
    let garden = super::own_vaults::add_by_name(&here.data, &mut here.ann, "Garden").await;
    let garden = super::own_vaults::id_of(&garden);
    let (family, diary) = (here.family.clone(), here.diary.clone());

    for (level, writes, manages) in [
        ("read", "vault_access_too_low", "vault_access_too_low"),
        ("read_write", "ok", "vault_access_too_low"),
        ("manage", "ok", "ok"),
    ] {
        let mut asking = asked("Codex", level);
        asking["person_id"] = json!(me);
        asking["vaults"] = only(&[&family]);
        let made = here.does(&secret, "make_agent_key", asking).await;
        let codex = made["key"].as_str().expect("a key").to_string();
        assert_eq!(here.reads(&codex, &family).await, "ok", "{level}");
        assert_eq!(here.writes(&codex, &family).await, writes, "{level}");
        for other in [&diary, &garden] {
            assert_eq!(here.reads(&codex, other).await, "vault_not_found");
        }
        for tool in ["disable_vault", "enable_vault"] {
            let came = here.comes_to(&codex, tool, at_revision(&here, &family));
            assert_eq!(came.await, manages, "{level}: {tool}");
        }
        // Not one of the three tools, which are an admin key's.
        let shown = tools(&here, &codex).await;
        let its = json!({ "person_id": me, "key_id": made["key_id"], "name": "Mine" });
        let mut another = asked("Mine", "read");
        another["person_id"] = json!(me);
        for (tool, arguments) in [
            ("make_agent_key", another),
            ("change_agent_key", its.clone()),
            (
                "cancel_agent_key",
                json!({ "person_id": me, "key_id": made["key_id"] }),
            ),
        ] {
            assert!(shown.iter().all(|each| each["name"] != tool), "{level}");
            let came = here.comes_to(&codex, tool, arguments).await;
            assert_eq!(came, "vault_access_too_low", "{level}: {tool}");
        }
    }
    here.instance.stop().await;
}

/// What they are told of the keys of theirs, as "what by by_agent name".
fn told_of_keys(page: &Value) -> Vec<String> {
    let notices = page["notices"].as_array().expect("notices").iter();
    let about_keys = notices.filter(|notice| !notice["key"].is_null());
    about_keys
        .map(|notice| {
            let fields = [
                &notice["what"],
                &notice["by"],
                &notice["by_agent"],
                &notice["key"]["name"],
            ];
            fields.map(|field| field.as_str().unwrap_or("-")).join(" ")
        })
        .collect()
}

#[tokio::test]
async fn an_admin_hears_what_their_own_agent_did_to_their_keys() {
    let mut here = shared().await;
    let secret = here.admin_key("Claude").await;
    let me = own_id(&mut here.admin).await;
    let (laptop, laptop_secret) = here.admins(asked("Laptop", "read")).await;
    let before = activity(&here.data).len();

    let mut asking = asked("Codex", "read");
    asking["person_id"] = json!(me);
    let made = here.does(&secret, "make_agent_key", asking).await;
    let more = json!({
        "person_id": me, "key_id": laptop, "level": "read_write",
        "vaults": only(&[&here.family]), "ends_at": end_in(&here, 30),
    });
    here.does(&secret, "change_agent_key", more).await;
    assert_eq!(here.writes(&laptop_secret, &here.family).await, "ok");
    assert_eq!(
        here.reads(&laptop_secret, &here.work).await,
        "vault_not_found"
    );
    let page = here.admin.page().await;
    let keys = page["agent_keys"].as_array().expect("keys");
    let codex = keys.iter().find(|key| key["id"] == made["key_id"]);
    // Nobody else made it.
    assert_eq!(codex.expect("the key")["made_by"], Value::Null);
    let cancel = json!({ "person_id": me, "key_id": laptop });
    here.does(&secret, "cancel_agent_key", cancel).await;
    let app = &here.instance.app;
    assert_eq!(
        received(app, &laptop_secret).await,
        StatusCode::UNAUTHORIZED
    );

    // On the device they made the admin key with too: they did none of it.
    let page = here.admin.page().await;
    assert_eq!(
        told_of_keys(&page),
        [
            format!("key_made {FIRST_ADMIN} Claude Codex"),
            format!("key_changed {FIRST_ADMIN} Claude Laptop"),
            format!("key_cancelled {FIRST_ADMIN} Claude Laptop"),
        ]
    );
    let entries = here.entries_by(before, FIRST_ADMIN, "Claude");
    let short: Vec<String> = entries
        .iter()
        .map(|entry| {
            let fields = [
                &entry["action"],
                &entry["person"]["sign_in_name"],
                &entry["key"]["name"],
                &entry["level"],
            ];
            fields.map(|field| field.as_str().unwrap_or("-")).join(" ")
        })
        .collect();
    assert_eq!(
        short,
        [
            format!("key_made {FIRST_ADMIN} Codex read"),
            format!("key_changed {FIRST_ADMIN} Laptop read_write"),
            format!("key_cancelled {FIRST_ADMIN} Laptop read_write"),
        ]
    );

    // Another agent's change to the same key hides none of the first one's.
    let other = here.admin_key("Night shift").await;
    for (by, name) in [(&secret, "Codex 2"), (&other, "Codex 3"), (&other, "Codex")] {
        let rename = json!({ "person_id": me, "key_id": made["key_id"], "name": name });
        here.does(by, "change_agent_key", rename).await;
    }
    assert_eq!(
        told_of_keys(&here.admin.page().await)[3..],
        [
            format!("key_changed {FIRST_ADMIN} Claude Codex 2"),
            format!("key_changed {FIRST_ADMIN} Night shift Codex"),
        ]
    );

    // Somebody else hears of the admin alone, in a notice as it was before
    // agents were named in one.
    let mut asking = asked("Helper", "read");
    asking["person_id"] = json!(here.ann_id);
    here.does(&secret, "make_agent_key", asking).await;
    let told_ann = [format!("key_made {FIRST_ADMIN} - Helper")];
    assert_eq!(told_of_keys(&here.ann.page().await), told_ann);
    let file = state_file(&here.data, "people.json");
    let on_file = std::fs::read_to_string(file).expect("the people");
    assert_eq!(on_file.matches("\"by_agent\"").count(), 5, "{on_file}");
    let mut here = here.starts_again(&[]).await;
    assert_eq!(told_of_keys(&here.ann.page().await), told_ann);
    assert_eq!(told_of_keys(&here.admin.page().await).len(), 5);
    here.instance.stop().await;
}

/// A leaked admin key could otherwise hide a key it leaves behind, and a
/// sign-in of whoever has it.
#[tokio::test]
async fn keys_an_agent_makes_and_cancels_push_out_no_other_notice() {
    let mut here = shared().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let secret = here.admin_key("Claude").await;
    let me = own_id(&mut here.admin).await;
    // The browser that set it up hears of this one.
    let mut phone = Browser::at(&here.instance, "192.168.1.40", CHROME);
    here.instance.next_code();
    let signing_in = json!({
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_code": code_shown(FIRST_KEY, here.instance.now()),
        "keep_signed_in": true,
    });
    let signed_in = phone.ask("POST", "/api/v1/sign-in", Some(signing_in)).await;
    assert_eq!(signed_in.status(), StatusCode::OK);

    let make = |name: &str| {
        let mut key = asked(name, "read");
        key["person_id"] = json!(me);
        key
    };
    here.does(&secret, "make_agent_key", make("Stays")).await;
    let many = crate::people::NOTICES_KEPT + 1;
    // One after the other, all at once, and with an end that passes instead.
    let mut alive = Vec::new();
    for number in 0..3 * many {
        let mut key = make("Goes");
        if number >= 2 * many {
            key["ends_at"] = end_in(&here, 1);
        }
        let made = here.does(&secret, "make_agent_key", key).await;
        let cancel = json!({ "person_id": me, "key_id": made["key_id"] });
        if number < many {
            here.does(&secret, "cancel_agent_key", cancel).await;
        } else {
            alive.push(cancel);
        }
    }
    let told = told_of_keys(&here.admin.page().await);
    let stays = format!("key_made {FIRST_ADMIN} Claude Stays");
    assert_eq!(told[0], stays, "{told:?}");
    here.instance.advance(2 * DAY);
    for cancel in alive {
        here.does(&secret, "cancel_agent_key", cancel).await;
    }
    let page = here.admin.page().await;
    let told = told_of_keys(&page);
    assert_eq!(told[0], stays, "{told:?}");
    // The rest is about keys that are gone or ended, and makes room.
    assert_eq!(told.len(), crate::people::NOTICES_KEPT + 1, "{told:?}");
    // The oldest of those went, not the latest.
    let latest = format!("key_cancelled {FIRST_ADMIN} Claude Goes");
    assert_eq!(told.last(), Some(&latest), "{told:?}");
    let notices = page["notices"].as_array().expect("notices");
    let devices = notices.iter().filter(|each| each["what"] == "new_device");
    assert_eq!(devices.count(), 1, "{page}");
    here.instance.stop().await;
}

#[tokio::test]
async fn an_admin_key_needs_an_end_within_a_year_and_stops_with_the_role() {
    let mut here = shared().await;
    let (bens_id, mut ben) = joined(&here.instance, &mut here.admin, "Ben").await;
    let mut asking = asked_admin(&here, "House keeper");
    asking["proof"] = json!(here.instance.next_code());
    // Ben is no admin yet.
    let came = came_to(&mut ben, "POST", KEYS, Some(asking.clone())).await;
    assert_eq!(came, no(403, "not_an_admin"));
    for (field, value) in [
        ("ends_at", Value::Null),
        ("ends_at", end_in(&here, 367)),
        ("vaults", only(&[&here.family])),
    ] {
        let mut wrong = asking.clone();
        wrong[field] = value;
        let answer = here.admin.ask("POST", KEYS, Some(wrong)).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body(answer).await["field"], field);
    }
    // Nor for somebody else, an admin or not.
    let came = came_to(&mut here.admin, "POST", &keys_of(&bens_id), Some(asking)).await;
    assert_eq!(came, no(422, "unusable"));

    let shared = share(&mut here.admin, &here.family, &bens_id, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    let raise = json!({ "admin": true, "proof": here.instance.next_code() });
    let raised = came_to(&mut here.admin, "PUT", &role(&bens_id), Some(raise)).await;
    assert_eq!(raised, DONE);
    let app = SECOND_KEY;
    let (key_id, secret) = make_at(
        &mut ben,
        &here.instance,
        app,
        KEYS,
        asked_admin(&here, "Ben's"),
    )
    .await;
    let ordinary = make_at(&mut ben, &here.instance, app, KEYS, asked("Reader", "read")).await;
    here.does(&secret, "get_settings", json!({})).await;
    // It keeps an end within the year.
    for end in [Value::Null, end_in(&here, 400)] {
        let change = json!({ "ends_at": end });
        let came = came_to(&mut ben, "PATCH", &key_at(&key_id), Some(change)).await;
        assert_eq!(came, no(422, "unusable"));
    }
    // An ordinary key becomes one only with an end too, and then has every Vault.
    let raise = |more: Value| {
        let mut change = json!({ "level": "admin", "proof": code_shown(app, here.instance.now()) });
        if !more.is_null() {
            change["ends_at"] = more;
        }
        change
    };
    let (picky, _) = make_at(
        &mut ben,
        &here.instance,
        app,
        KEYS,
        json!({ "name": "Picky", "level": "read", "vaults": only(&[&here.family]) }),
    )
    .await;
    let came = came_to(&mut ben, "PATCH", &key_at(&picky), Some(raise(Value::Null))).await;
    assert_eq!(came, no(422, "unusable"));
    let came = came_to(
        &mut ben,
        "PATCH",
        &key_at(&picky),
        Some(raise(end_in(&here, 30))),
    )
    .await;
    assert_eq!(came, DONE);

    let before = activity(&here.data).len();
    let lower = json!({ "admin": false, "proof": here.instance.next_code() });
    let lowered = came_to(&mut here.admin, "PUT", &role(&bens_id), Some(lower)).await;
    assert_eq!(lowered, DONE);
    let app = &here.instance.app;
    assert_eq!(received(app, &secret).await, StatusCode::UNAUTHORIZED);
    assert_eq!(received(app, &ordinary.1).await, StatusCode::OK);
    let since = activity(&here.data).split_off(before);
    let actions: Vec<&Value> = since.iter().map(|each| &each["action"]).collect();
    assert_eq!(actions, ["admin_unmade", "key_cancelled", "key_cancelled"]);
    // Being an admin again does not bring it back.
    let raise = json!({ "admin": true, "proof": here.instance.next_code() });
    assert_eq!(
        came_to(&mut here.admin, "PUT", &role(&bens_id), Some(raise)).await,
        DONE
    );
    assert_eq!(
        received(&here.instance.app, &secret).await,
        StatusCode::UNAUTHORIZED
    );
    here.instance.stop().await;
}

/// A reset link stays in the conversation of the agent that made it, and no
/// agent helps an admin back in.
#[tokio::test]
async fn a_reset_link_an_agent_made_stops_once_its_person_is_an_admin() {
    let mut here = shared().await;
    let secret = here.admin_key("House keeper").await;
    let ann = here.ann_id.clone();
    let link = here
        .does(&secret, "make_reset_link", json!({ "person_id": ann }))
        .await;
    let link = link["link"].as_str().expect("a link");
    let code = json!({ "code": link.split_once('#').expect("a code").1 });
    let check = "/api/v1/reset/check";
    let mut anyone = Browser::at(&here.instance, "192.168.1.40", FIREFOX);
    let opened = anyone.ask("POST", check, Some(code.clone())).await;
    assert_eq!(opened.status(), StatusCode::OK);

    let before = activity(&here.data).len();
    let raise = json!({ "admin": true, "proof": here.instance.next_code() });
    let raised = came_to(&mut here.admin, "PUT", &role(&ann), Some(raise)).await;
    assert_eq!(raised, DONE);
    let came = came_to(&mut anyone, "POST", check, Some(code)).await;
    assert_eq!(came.1, "reset_link_dead");
    let since = activity(&here.data).split_off(before);
    let actions: Vec<&Value> = since.iter().map(|each| &each["action"]).collect();
    assert_eq!(actions, ["admin_made", "reset_link_cancelled"]);
    here.instance.stop().await;
}

/// The licence of the search model is a setting of the instance, whoever
/// answers it.
#[tokio::test]
async fn choosing_the_search_model_is_on_record_for_an_admin_key_and_an_admin() {
    let kept = data_folder();
    // A file where the model's folder goes, so that the test downloads none.
    std::fs::create_dir_all(kept.path().join("models")).expect("models");
    std::fs::write(kept.path().join("models/nomic-embed-text-v1.5"), "").expect("file");
    let clock = stopped_clock();
    let instance = TestInstance::start(kept.path(), &[], &clock).await;
    let instance = instance.expect("start");
    let cookie = instance.set_up(kept.path()).await;
    let mut admin = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let (name, value) = cookie.split_once('=').expect("name and value");
    admin.cookies.push((name.to_string(), value.to_string()));
    flip(&mut admin, &instance, CONNECT, "true").await;
    let mut key = asked("House keeper", "admin");
    key["ends_at"] = json!(crate::people::written_time(instance.now() + 90 * DAY));
    let (_, secret) = make_at(&mut admin, &instance, FIRST_KEY, KEYS, key).await;

    let before = activity(&kept).len();
    let chosen = mcp_tool_call(&instance.app, &secret, "decline_gemma_terms", json!({})).await;
    assert_eq!(data(&chosen)["accepted"], false);
    let chosen = async {
        // The first setup has to fail before another one starts.
        while admin
            .ask("POST", "/api/model/decline-gemma", None)
            .await
            .status()
            != StatusCode::ACCEPTED
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let chosen = tokio::time::timeout(std::time::Duration::from_secs(20), chosen);
    chosen.await.expect("the web app's choice is taken");
    let entries = activity(&kept).split_off(before);
    assert_eq!(entries.len(), 2, "{entries:#?}");
    for entry in &entries {
        assert_eq!(entry["action"], "instance_settings_changed");
        assert_eq!(entry["settings"], json!(["search_model"]));
        assert_eq!(entry["actor"]["sign_in_name"], FIRST_ADMIN);
    }
    assert_eq!(entries[0]["actor"]["key"]["name"], "House keeper");
    assert_eq!(entries[1]["actor"].get("key"), None);
    instance.stop().await;
}

/// The list a client is shown and what runs come from two places in the code.
#[tokio::test]
async fn every_managing_tool_an_admin_key_is_shown_has_an_answer() {
    let mut here = shared().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let secret = here.admin_key("House keeper").await;
    let app = here.instance.app.clone();
    let shown = listed_tools(&app, &secret).await;
    assert!(shown.iter().any(|tool| tool["name"] == "give_vault"));
    for tool in shown {
        let name = tool["name"].as_str().expect("a name");
        let answer = here.call(&secret, name, json!({})).await.to_string();
        assert!(!answer.contains("no dispatch"), "{name}: {answer}");
        assert!(!answer.contains("Unknown"), "{name}: {answer}");
    }
    here.instance.stop().await;
}

#[tokio::test]
async fn with_changes_off_a_manage_key_and_an_admin_key_only_read() {
    let mut here = shared().await;
    here.set("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "false").await;
    let admins = here.admin_key("House keeper").await;
    let (_, manages) = here.admins(asked("Keeper", "manage")).await;
    let (_, reads) = here.admins(asked("Reader", "read")).await;
    let full = tools(&here, &admins).await;
    assert!(full.len() > tools(&here, &manages).await.len());
    here.set(CHANGE_NOTES, "false").await;

    let reading = tools(&here, &reads).await;
    for secret in [&admins, &manages] {
        assert_eq!(tools(&here, secret).await, reading);
        assert_eq!(here.reads(secret, &here.family).await, "ok");
        let listed = vault_in_the_list(&here, secret, &here.family).await;
        assert_eq!(listed["source"], Value::Null);
        for tool in full.iter().filter(|tool| !reading.contains(tool)) {
            let name = tool["name"].as_str().expect("a name");
            let answer = here.call(secret, name, least(tool, &here.family)).await;
            let said = answer.to_string();
            assert!(
                said.contains("HATCHDOOR_MCP_WRITE_ENABLED"),
                "{name}: {said}"
            );
        }
    }
    here.set(CHANGE_NOTES, "true").await;
    assert_eq!(tools(&here, &admins).await, full);
    here.instance.stop().await;
}

async fn tools(here: &Shared, secret: &str) -> Vec<Value> {
    listed_tools(&here.instance.app, secret).await
}

/// Ann's account at the outside sign-in service, and then the admin's own.
#[tokio::test]
async fn an_admin_key_takes_away_the_outside_account_of_a_person_and_of_no_admin() {
    let mut here = shared().await;
    let secret = here.admin_key("House keeper").await;
    let service = StandIn::start();
    here.admin.prove(&here.instance).await;
    let connected = here.admin.change("POST", CONNECT_SERVICE, form(&service));
    assert_eq!(connected.await, made());
    prove_as_joined(&mut here.ann, &here.instance).await;
    ties(&mut here.ann, &service, &lotte()).await;
    here.admin.prove(&here.instance).await;
    ties(&mut here.admin, &service, &robin()).await;
    let mut anns_phone = Browser::at(&here.instance, "192.168.1.30", CHROME);
    let came = arrives(&mut anns_phone, &service, &lotte()).await;
    assert_eq!(came, "signed_in");

    let before = activity(&here.data).len();
    let me = own_id(&mut here.admin).await;
    let mine = json!({ "person_id": me });
    let refused = here.comes_to(&secret, "remove_outside_account", mine).await;
    assert_eq!(refused, "not_for_an_agent_key");
    assert_eq!(activity(&here.data).len(), before);

    let anns = json!({ "person_id": here.ann_id });
    here.does(&secret, "remove_outside_account", anns).await;
    assert!(!anns_phone.is_in().await && here.ann.is_in().await);
    assert_eq!(here.ann.page().await["tie"], Value::Null);
    let entries = here.entries_by(before, FIRST_ADMIN, "House keeper");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["action"], "tie_removed");
    assert_eq!(entries[0]["person"]["sign_in_name"], "Ann");
    assert_eq!(here.admin.page().await["tie"]["account"], "robin.k");
}
