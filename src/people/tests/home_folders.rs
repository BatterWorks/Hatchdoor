//! The home folder of each person, through the assembled router of an instance
//! over a temporary people folder.

use super::managing::{invite, joined, name_of, removal};
use super::own_page::{begun, made};
use super::*;

/// The people folder the operator made, before the first start.
pub(super) fn with_a_people_folder() -> TempDir {
    let data = data_folder();
    std::fs::create_dir(data.path().join("people")).expect("people folder");
    data
}

/// The home folders on disk, by name.
fn homes(data: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(data.path().join("people"))
        .expect("people folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn each_person_gets_a_home_folder_named_for_good() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    assert_eq!(homes(&data), [FIRST_ADMIN]);

    let (tomas, _) = joined(&instance, &mut admin, "tomas").await;
    assert_eq!(homes(&data), [FIRST_ADMIN, "tomas"]);

    let renamed = json!({ "sign_in_name": "thomas" });
    assert_eq!(admin.change("PUT", &name_of(&tomas), renamed).await, made());
    assert_eq!(homes(&data), [FIRST_ADMIN, "tomas"], "a rename leaves it");

    let gone = admin.change("POST", &removal(&tomas), json!({})).await;
    assert_eq!(gone, made());
    assert_eq!(homes(&data), [FIRST_ADMIN, "tomas"], "so does a removal");
    instance.stop().await;
}

#[tokio::test]
async fn a_name_nobody_signed_in_with_comes_with_the_folder_it_had() {
    let data = with_a_people_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (bram, _) = invite(&mut admin, "bram").await;
    let kept = data.path().join("people/bram/Plans");
    std::fs::create_dir(&kept).expect("a folder in it");
    let gone = admin.change("POST", &removal(&bram), json!({})).await;
    assert_eq!(gone, made());

    // The same name in other capitals is the same folder.
    invite(&mut admin, "Bram").await;
    assert_eq!(homes(&data), [FIRST_ADMIN, "bram"]);
    assert!(kept.is_dir());
    instance.stop().await;
}

#[tokio::test]
async fn a_people_folder_that_comes_later_gets_a_home_for_everyone_who_is_here() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut admin) = begun(&data, &clock).await;
    let (tomas, _) = joined(&instance, &mut admin, "tomas").await;
    let renamed = json!({ "sign_in_name": "thomas" });
    assert_eq!(admin.change("PUT", &name_of(&tomas), renamed).await, made());
    let (wim, _) = joined(&instance, &mut admin, "wim").await;
    let gone = admin.change("POST", &removal(&wim), json!({})).await;
    assert_eq!(gone, made());
    assert!(
        !data.path().join("people").exists(),
        "Hatchdoor never makes the people folder"
    );
    instance.stop().await;

    std::fs::create_dir(data.path().join("people")).expect("people folder");
    let instance = start(&data, &clock).await;
    assert_eq!(homes(&data), [FIRST_ADMIN, "tomas"]);
    instance.stop().await;
}

#[tokio::test]
async fn a_people_folder_that_is_not_apart_refuses_the_start() {
    for place in [
        "vault",
        "vault/people",
        "state",
        "state/people",
        "cache/x",
        "",
    ] {
        let data = data_folder();
        let path = data.path().join(place).display().to_string();
        let refused = TestInstance::start(
            data.path(),
            &[("HATCHDOOR_PEOPLE_PATH", &path)],
            &stopped_clock(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("'{place}' must refuse the start"));
        assert!(
            refused.reason.contains("HATCHDOOR_PEOPLE_PATH"),
            "{place}: {}",
            refused.reason
        );
    }
}
