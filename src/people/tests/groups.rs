//! Groups, and what somebody reaches through one, through the assembled router
//! of an instance over a temporary state folder.

use super::managing::{invite, joined, last_entries, own_id, removal, role};
use super::own_page::{Browser, made};
use super::vault_access::{came_to, listing, names, set_up, share, stop_sharing, with_vaults};
use super::*;

/// Add a group with these people in it, for its ID.
async fn add_group(admin: &mut Browser, name: &str, people: &[&str]) -> String {
    let sent = json!({ "name": name, "person_ids": people });
    let answer = admin.ask("POST", "/api/v1/groups", Some(sent)).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let added = body(answer).await;
    added["id"].as_str().expect("id").to_string()
}

fn at(group: &str) -> String {
    format!("/api/v1/groups/{group}")
}

fn place(group: &str, person: &str) -> String {
    format!("/api/v1/groups/{group}/people/{person}")
}

/// `share` and `stop_sharing` take this where a person's ID goes.
fn as_holder(group: &str) -> String {
    format!("groups/{group}")
}

async fn groups(browser: &mut Browser) -> Vec<Value> {
    let answer = browser.ask("GET", "/api/v1/people", None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let listed = body(answer).await;
    listed["groups"].as_array().expect("groups").clone()
}

/// Each Vault this browser reads, with the level it has there.
async fn reaches(browser: &mut Browser) -> Vec<(String, String)> {
    let listed = listing(browser).await;
    let vaults = listed["vaults"].as_array().expect("vaults");
    let text = |value: &Value| value.as_str().expect("text").to_string();
    let mut reached: Vec<_> = vaults
        .iter()
        .map(|vault| (text(&vault["name"]), text(&vault["access"]["level"])))
        .collect();
    reached.sort_unstable();
    reached
}

fn reached(vaults: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, level): &(&str, &str)| (name.to_string(), level.to_string());
    vaults.iter().map(owned).collect()
}

const DONE: (u16, String) = (204, String::new());

fn no(status: u16, code: &str) -> (u16, String) {
    (status, code.to_string())
}

#[tokio::test]
async fn someone_reaches_what_their_group_opens_for_as_long_as_they_are_in_it() {
    let (data, ids) = with_vaults(&["Family", "Garden", "Work"]);
    let (instance, mut admin) = set_up(&data).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let choir = add_group(&mut admin, "Choir", &[]).await;
    for (vault, level) in [(&ids[0], "read"), (&ids[1], "read_write")] {
        let shared = share(&mut admin, vault, &as_holder(&choir), level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    assert_eq!(reaches(&mut ann).await, reached(&[]));
    let note = format!("/api/v1/vaults/{}/notes/home", ids[0]);
    let before = came_to(&mut ann, "GET", &note, None).await;
    assert_eq!(before, no(404, "vault_not_found"));

    let put = came_to(&mut admin, "PUT", &place(&choir, &ann_id), None).await;
    assert_eq!(put, DONE);
    let through = reached(&[("Family", "read"), ("Garden", "read_write")]);
    assert_eq!(reaches(&mut ann).await, through);
    assert_eq!(came_to(&mut ann, "GET", &note, None).await.0, 200);
    let written = json!({ "relative_path": "new.md", "content": "# New" });
    for (vault, came) in [(&ids[0], 403), (&ids[1], 200)] {
        let uri = format!("/api/v1/vaults/{vault}/notes");
        let made = came_to(&mut ann, "POST", &uri, Some(written.clone())).await;
        assert_eq!(made.0, came, "{made:?}");
    }
    // A place somebody has already is no news.
    let entries = activity(&data).len();
    let again = came_to(&mut admin, "PUT", &place(&choir, &ann_id), None).await;
    assert_eq!(again, DONE);
    assert_eq!(activity(&data).len(), entries);

    // Nobody leaves a group, or a Vault it lets them into, by themselves.
    let left = came_to(&mut ann, "DELETE", &place(&choir, &ann_id), None).await;
    assert_eq!(left, no(403, "not_an_admin"));
    let own = format!("/api/v1/vaults/{}/access/{ann_id}", ids[0]);
    let left = came_to(&mut ann, "DELETE", &own, None).await;
    assert_eq!(left, no(404, "vault_not_shared"));

    let revision = listing(&mut admin).await["collection_revision"].clone();
    let out = came_to(&mut admin, "DELETE", &place(&choir, &ann_id), None).await;
    assert_eq!(out, DONE);
    assert_eq!(came_to(&mut ann, "GET", &note, None).await, before);
    assert_eq!(reaches(&mut ann).await, reached(&[]));
    let now = listing(&mut admin).await["collection_revision"].clone();
    assert_ne!(now, revision, "open pages hear of it");
    instance.stop().await;
}

#[tokio::test]
async fn the_highest_of_several_routes_counts_and_the_list_says_which_gives_what() {
    let (data, ids) = with_vaults(&["Family"]);
    let vault = &ids[0];
    let (instance, mut admin) = set_up(&data).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let (bo_id, _) = invite(&mut admin, "bo").await;
    let readers = add_group(&mut admin, "Readers", &[&ann_id]).await;
    let writers = add_group(&mut admin, "Writers", &[&ann_id, &bo_id]).await;
    let (readers_in, writers_in) = (as_holder(&readers), as_holder(&writers));
    for (holder, level) in [
        (&ann_id, "read"),
        (&readers_in, "read"),
        (&writers_in, "read_write"),
    ] {
        let shared = share(&mut admin, vault, holder, level).await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    assert_eq!(
        reaches(&mut ann).await,
        reached(&[("Family", "read_write")])
    );
    // An open page names people and groups, so it hears of a new name.
    let revision = listing(&mut admin).await["collection_revision"].clone();
    let name = json!({ "sign_in_name": "bob" });
    let renaming = format!("/api/v1/people/{bo_id}/sign-in-name");
    let renamed = came_to(&mut admin, "PUT", &renaming, Some(name)).await;
    assert_eq!(renamed, DONE);
    let now = listing(&mut admin).await["collection_revision"].clone();
    assert_ne!(now, revision);
    // Out and in again changes nothing, their place in the list included.
    for method in ["DELETE", "PUT"] {
        let moved = came_to(&mut admin, method, &place(&writers, &ann_id), None).await;
        assert_eq!(moved, DONE);
    }
    let listed = listing(&mut ann).await;
    let person = |id: &str, name: &str, you: bool, joined: bool| json!({ "person_id": id, "sign_in_name": name, "you": you, "joined": joined });
    let mut own = person(&ann_id, "ann", true, true);
    own["level"] = json!("read");
    let ann_in = person(&ann_id, "ann", true, true);
    let bo_in = person(&bo_id, "bob", false, false);
    assert_eq!(
        listed["vaults"][0]["access"]["shared_with"],
        json!([
            own,
            { "group_id": readers, "name": "Readers", "level": "read", "people": [ann_in] },
            { "group_id": writers, "name": "Writers", "level": "read_write", "people": [ann_in, bo_in] },
        ])
    );

    // Each route that ends leaves the highest of the others.
    let ended = stop_sharing(&mut admin, vault, &writers_in).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(reaches(&mut ann).await, reached(&[("Family", "read")]));
    let own = share(&mut admin, vault, &ann_id, "read_write").await;
    assert_eq!(own, StatusCode::NO_CONTENT);
    assert_eq!(
        reaches(&mut ann).await,
        reached(&[("Family", "read_write")])
    );
    // Leaving ends their own grant. The group still lets them in.
    let left = stop_sharing(&mut ann, vault, &ann_id).await;
    assert_eq!(left, StatusCode::NO_CONTENT);
    assert_eq!(reaches(&mut ann).await, reached(&[("Family", "read")]));
    instance.stop().await;
}

#[tokio::test]
async fn an_owner_shares_with_a_group_they_are_not_in_and_a_reader_does_not() {
    let (data, ids) = with_vaults(&["Family"]);
    let vault = &ids[0];
    let (instance, mut owner) = set_up(&data).await;
    let owner_id = own_id(&mut owner).await;
    let (bo_id, mut bo) = joined(&instance, &mut owner, "bo").await;
    let (ann_id, mut ann) = joined(&instance, &mut owner, "ann").await;
    let (_, mut sam) = joined(&instance, &mut owner, "sam").await;
    let choir = add_group(&mut owner, "Choir", &[&ann_id]).await;
    owner.prove(&instance).await;
    for (person, admin) in [(&bo_id, true), (&owner_id, false)] {
        let role = role(person);
        let changed = owner.change("PUT", &role, json!({ "admin": admin })).await;
        assert_eq!(changed, made());
    }

    let group = as_holder(&choir);
    let shared = share(&mut owner, vault, &group, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);
    let uri = format!("/api/v1/vaults/{vault}/access/{group}");
    let more = json!({ "level": "read_write" });
    for (browser, came) in [
        (&mut ann, no(403, "vault_access_too_low")),
        (&mut sam, no(404, "vault_not_found")),
    ] {
        assert_eq!(
            came_to(browser, "PUT", &uri, Some(more.clone())).await,
            came
        );
        assert_eq!(came_to(browser, "DELETE", &uri, None).await, came);
    }
    assert_eq!(reaches(&mut ann).await, reached(&[("Family", "read")]));
    // An admin who cannot read the Vault manages it, its groups included.
    assert_eq!(came_to(&mut bo, "PUT", &uri, Some(more)).await, DONE);
    assert_eq!(came_to(&mut bo, "DELETE", &uri, None).await, DONE);
    let gone = came_to(&mut bo, "DELETE", &uri, None).await;
    assert_eq!(gone, no(404, "vault_not_shared"));
    let nowhere = format!("/api/v1/vaults/{vault}/access/groups/nobody");
    let level = Some(json!({ "level": "read" }));
    let none = came_to(&mut bo, "PUT", &nowhere, level).await;
    assert_eq!(none, no(404, "group_not_found"));

    let vaulted = json!({ "vault_id": vault, "name": "Family" });
    let grouped = json!({ "group_id": choir, "name": "Choir" });
    assert_eq!(
        last_entries(&data, 3),
        [
            json!({ "action": "vault_shared", "actor": FIRST_ADMIN, "vault": vaulted, "group": grouped, "level": "read" }),
            json!({ "action": "vault_access_changed", "actor": "bo", "vault": vaulted, "group": grouped, "level": "read_write", "earlier_level": "read" }),
            json!({ "action": "vault_sharing_stopped", "actor": "bo", "vault": vaulted, "group": grouped, "earlier_level": "read_write" }),
        ]
    );
    instance.stop().await;
}

#[tokio::test]
async fn only_an_admin_changes_groups_and_everyone_sees_who_is_in_them() {
    let (data, ids) = with_vaults(&["Secret"]);
    let (instance, mut admin) = set_up(&data).await;
    let admin_id = own_id(&mut admin).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let choir = add_group(&mut admin, "Choir", &[&admin_id]).await;
    let group = as_holder(&choir);
    let shared = share(&mut admin, &ids[0], &group, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);

    let name = json!({ "name": "Band" });
    let sent = [
        ("POST", "/api/v1/groups".to_string(), Some(name.clone())),
        ("PUT", format!("{}/name", at(&choir)), Some(name)),
        ("PUT", place(&choir, &ann_id), None),
        ("DELETE", place(&choir, &admin_id), None),
        ("DELETE", at(&choir), None),
    ];
    let entries = activity(&data).len();
    for (method, uri, sent) in sent {
        let came = came_to(&mut ann, method, &uri, sent).await;
        assert_eq!(came, no(403, "not_an_admin"), "{method} {uri}");
    }
    assert_eq!(activity(&data).len(), entries);
    // Of what it opens, someone outside learns nothing.
    let listed = groups(&mut ann).await;
    let choir = json!({ "id": choir, "name": "Choir", "people": [admin_id] });
    assert_eq!(listed, [choir]);
    assert_eq!(
        names(&listing(&mut ann).await["vaults"]),
        Vec::<&str>::new()
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_renamed_group_keeps_its_people_and_grants_and_no_two_share_a_name() {
    let (data, ids) = with_vaults(&["Family"]);
    let (instance, mut admin) = set_up(&data).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let choir = add_group(&mut admin, "  Zoë's   choir ", &[&ann_id]).await;
    let band = add_group(&mut admin, "Band", &[]).await;
    let group = as_holder(&choir);
    let shared = share(&mut admin, &ids[0], &group, "read").await;
    assert_eq!(shared, StatusCode::NO_CONTENT);

    let naming = |id: &str| format!("{}/name", at(id));
    let called = |name: &str| Some(json!({ "name": name }));
    for (name, came) in [
        ("zoe\u{308}'s CHOIR", no(409, "group_name_taken")),
        ("  ", no(422, "unusable")),
        ("a\u{202e}b", no(422, "unusable")),
        (&"n".repeat(61), no(422, "unusable")),
    ] {
        let added = came_to(&mut admin, "POST", "/api/v1/groups", called(name)).await;
        assert_eq!(added.0, came.0, "{name:?}: {added:?}");
        let renamed = came_to(&mut admin, "PUT", &naming(&band), called(name)).await;
        assert_eq!(renamed, added, "{name:?}");
    }
    // Its own name in other capitals is a rename like any other.
    for name in ["ZOË'S CHOIR", "Singers"] {
        let renamed = came_to(&mut admin, "PUT", &naming(&choir), called(name)).await;
        assert_eq!(renamed, DONE, "{name}");
    }
    let [entry] = last_entries(&data, 1).try_into().expect("one entry");
    let was = json!({ "group_id": choir, "name": "ZOË'S CHOIR" });
    assert_eq!(
        entry,
        json!({ "action": "group_renamed", "actor": FIRST_ADMIN, "group": was, "new_name": "Singers" })
    );
    let kept = json!({ "id": choir, "name": "Singers", "people": [ann_id] });
    assert_eq!(groups(&mut admin).await[0], kept);
    assert_eq!(reaches(&mut ann).await, reached(&[("Family", "read")]));
    let freed = came_to(&mut admin, "PUT", &naming(&band), called("Zoë's choir")).await;
    assert_eq!(freed, DONE);
    instance.stop().await;
}

#[tokio::test]
async fn removing_a_group_ends_what_it_opened_and_gives_nobody_a_grant() {
    let (data, ids) = with_vaults(&["Family", "Garden"]);
    let (instance, mut admin) = set_up(&data).await;
    let (ann_id, mut ann) = joined(&instance, &mut admin, "ann").await;
    let choir = add_group(&mut admin, "Choir", &[&ann_id]).await;
    let group = as_holder(&choir);
    for vault in &ids {
        let shared = share(&mut admin, vault, &group, "read_write").await;
        assert_eq!(shared, StatusCode::NO_CONTENT);
    }
    let own = share(&mut admin, &ids[1], &ann_id, "read").await;
    assert_eq!(own, StatusCode::NO_CONTENT);

    assert_eq!(came_to(&mut admin, "DELETE", &at(&choir), None).await, DONE);
    assert_eq!(reaches(&mut ann).await, reached(&[("Garden", "read")]));
    assert_eq!(groups(&mut admin).await, Vec::<Value>::new());
    let mut entries = last_entries(&data, 3);
    let grouped = json!({ "group_id": choir, "name": "Choir" });
    let removed = json!({ "action": "group_removed", "actor": FIRST_ADMIN, "group": grouped });
    assert_eq!(entries.remove(0), removed);
    for entry in entries {
        assert_eq!(entry["action"], "vault_sharing_stopped");
        assert_eq!(entry["group"], grouped);
        assert_eq!(entry["earlier_level"], "read_write");
        assert!(
            ["Family", "Garden"]
                .map(Value::from)
                .contains(&entry["vault"]["name"])
        );
    }
    let again = came_to(&mut admin, "DELETE", &at(&choir), None).await;
    assert_eq!(again, no(404, "group_not_found"));
    instance.stop().await;
}

#[tokio::test]
async fn a_removed_person_leaves_every_group_and_a_new_one_can_start_in_some() {
    let data = data_folder();
    let (instance, mut admin) = set_up(&data).await;
    let (ann_id, _) = joined(&instance, &mut admin, "ann").await;
    let choir = add_group(&mut admin, "Choir", &[&ann_id]).await;
    let band = add_group(&mut admin, "Band", &[&ann_id]).await;

    let gone = came_to(&mut admin, "POST", &removal(&ann_id), Some(json!({}))).await;
    assert_eq!(gone, DONE);
    for group in groups(&mut admin).await {
        assert_eq!(group["people"], json!([]), "{group}");
    }
    let named = |id: &str, name: &str| json!({ "group_id": id, "name": name });
    let taken_out = |group: Value| json!({ "action": "person_taken_out_of_group", "actor": FIRST_ADMIN, "person": "ann", "group": group });
    assert_eq!(
        last_entries(&data, 3)[1..],
        [
            taken_out(named(&choir, "Choir")),
            taken_out(named(&band, "Band"))
        ]
    );
    let back = came_to(&mut admin, "PUT", &place(&choir, &ann_id), None).await;
    assert_eq!(back, no(404, "person_not_found"));

    // A group that went meanwhile adds nobody.
    let with = |group_ids: Value| Some(json!({ "sign_in_name": "bo", "group_ids": group_ids }));
    let uri = "/api/v1/people";
    let refused = came_to(&mut admin, "POST", uri, with(json!([band, "gone"]))).await;
    assert_eq!(refused, no(404, "group_not_found"));
    assert_eq!(groups(&mut admin).await[1]["people"], json!([]));
    let answer = admin.ask("POST", uri, with(json!([band]))).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let bo_id = body(answer).await["id"].clone();
    assert_eq!(groups(&mut admin).await[1]["people"], json!([bo_id]));
    let put = json!({ "action": "person_put_in_group", "actor": FIRST_ADMIN, "person": "bo", "group": named(&band, "Band") });
    assert_eq!(last_entries(&data, 1), [put]);

    // The next start has them, and an instance from before groups has none.
    let kept = groups(&mut admin).await;
    instance.stop().await;
    let file = state_file(&data, "people.json");
    let written = std::fs::read_to_string(&file).expect("the people");
    let instance = TestInstance::start(data.path(), &[], &stopped_clock())
        .await
        .expect("start");
    admin.moves_to(&instance);
    assert_eq!(groups(&mut admin).await, kept);
    instance.stop().await;
    let mut older: Value = serde_json::from_str(&written).expect("json");
    older.as_object_mut().expect("people").remove("groups");
    std::fs::write(&file, older.to_string()).expect("the people");
    let instance = TestInstance::start(data.path(), &[], &stopped_clock())
        .await
        .expect("start");
    admin.moves_to(&instance);
    assert_eq!(groups(&mut admin).await, Vec::<Value>::new());
    instance.stop().await;
}
