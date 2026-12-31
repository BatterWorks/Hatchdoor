//! An admin changes or disconnects the outside sign-in service, and takes
//! somebody else's account there away (ADR-58 decisions 13 and 14), through the
//! assembled router and against stand-ins for the service.

use super::managing::{invite, joined, last_entries, own_id, removal, role};
use super::own_page::{Browser, CHROME, made, refused};
use super::service_without_a_password::lottes;
use super::sign_in_service::{CONNECT, arrives, connected, form, prove_as_joined, ties};
use super::stand_in_service::{AccountThere, StandIn, lotte, robin};
use super::*;

pub(super) const DISCONNECT: &str = "/api/v1/security/sign-in-service/disconnect";

pub(super) fn account_of(id: &str) -> String {
    format!("/api/v1/people/{id}/sign-in-service/remove")
}

async fn service_of(admin: &mut Browser) -> Value {
    body(admin.ask("GET", "/api/v1/security", None).await).await["service"].clone()
}

/// `account` in a browser of its own.
async fn comes_in(instance: &TestInstance, service: &StandIn, account: &AccountThere) -> Browser {
    let mut browser = Browser::at(instance, "192.168.1.30", CHROME);
    let state = arrives(&mut browser, service, account).await;
    assert_eq!(state, "signed_in");
    browser
}

#[tokio::test]
async fn a_change_at_the_same_address_signs_nobody_out() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut phone = comes_in(&instance, &service, &robin()).await;
    let straight = json!({"direct": true});
    let direct = format!("{CONNECT}/direct");
    assert_eq!(admin.change("POST", &direct, straight).await, made());

    let mut sent = form(&service);
    sent["name"] = json!("Home login");
    sent["address"] = json!(format!("{}/", service.url));
    sent["client_secret"] = json!("");
    sent["strong_words"] = json!(["hwk"]);
    assert_eq!(admin.change("PUT", CONNECT, sent.clone()).await, made());
    let entry = json!({"action": "service_changed", "actor": FIRST_ADMIN, "service": "Home login"});
    assert_eq!(last_entries(&data, 1), [entry]);
    let shown = service_of(&mut admin).await;
    assert_eq!(shown["name"], "Home login");
    assert_eq!(shown["address"], service.url);
    assert_eq!(shown["strong_words"], json!(["hwk"]));
    assert_eq!(shown["direct"], true);
    assert!(phone.is_in().await);
    // The secret it kept still opens the service.
    let mut phone = Browser::at(&instance, "192.168.1.31", CHROME);
    let account = robin().with(json!(["hwk"]));
    assert_eq!(arrives(&mut phone, &service, &account).await, "signed_in");

    // The same again is no change.
    let before = activity(&data).len();
    assert_eq!(admin.change("PUT", CONNECT, sent).await, made());
    assert_eq!(activity(&data).len(), before);
    instance.stop().await;
}

#[tokio::test]
async fn another_address_leaves_the_ties_waiting_and_signs_out_who_came_through_the_old_one() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut lottes = lottes(&instance, &mut admin, &service).await;
    let mut admins_phone = comes_in(&instance, &service, &robin()).await;
    // The admin works in a browser that came through the service itself.
    let mut here = comes_in(&instance, &service, &robin()).await;
    here.prove(&instance).await;

    let other = StandIn::start();
    let mut sent = form(&other);
    sent["name"] = json!("Authelia");
    let mut no_secret = sent.clone();
    no_secret["client_secret"] = json!("");
    let (status, answer) = answered_to(&mut here, no_secret).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["field"], "client_secret");
    assert_eq!(other.asked(), Vec::<String>::new());

    assert_eq!(here.change("PUT", CONNECT, sent.clone()).await, made());
    assert!(here.is_in().await && admin.is_in().await);
    assert!(!admins_phone.is_in().await && !lottes.is_in().await);
    let devices = json!([{"address": "192.168.1.30", "device": CHROME}]);
    let mut entries = last_entries(&data, 3);
    assert_eq!(
        entries.remove(0),
        json!({"action": "service_changed", "actor": FIRST_ADMIN, "service": "Authelia"})
    );
    let own = json!({"action": "sign_ins_ended", "actor": FIRST_ADMIN, "signed_out": devices});
    assert_eq!(entries.remove(0), own);
    assert_eq!(entries[0]["action"], "person_signed_out");
    assert_eq!(entries[0]["person"], "Lotte");
    let waits = json!({"service": "Pocket ID", "account": "robin.k", "waiting": true});
    assert_eq!(admin.page().await["tie"], waits);
    // A different service, even with the same account in it.
    let mut stranger = Browser::at(&instance, "192.168.1.30", CHROME);
    assert_eq!(arrives(&mut stranger, &other, &robin()).await, "stranger");

    // Back to the first one, and the ties work again.
    admin.prove(&instance).await;
    assert_eq!(admin.change("PUT", CONNECT, form(&service)).await, made());
    assert_eq!(admin.page().await["tie"]["waiting"], false);
    comes_in(&instance, &service, &lotte()).await;
    instance.stop().await;
}

async fn answered_to(admin: &mut Browser, sent: Value) -> (StatusCode, Value) {
    let answer = admin.ask("PUT", CONNECT, Some(sent)).await;
    (answer.status(), body(answer).await)
}

#[tokio::test]
async fn disconnecting_says_whose_only_way_in_it_is_and_the_tick_decides_who_stays() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let (_, mut nora) = joined(&instance, &mut admin, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    let noras = AccountThere::new("account-3", "nora", "phr");
    ties(&mut nora, &service, &noras).await;
    invite(&mut admin, "Tom").await;
    assert_eq!(service_of(&mut admin).await["only_way_in"], json!([]));
    let mut lottes = lottes(&instance, &mut admin, &service).await;
    // Neither Nora, who has a password too, nor Tom, who has yet to join.
    assert_eq!(
        service_of(&mut admin).await["only_way_in"],
        json!(["Lotte"])
    );
    let mut noras_phone = comes_in(&instance, &service, &noras).await;

    let refusal = refused(StatusCode::FORBIDDEN, "not_an_admin");
    assert_eq!(nora.change("POST", DISCONNECT, json!({})).await, refusal);
    assert_eq!(nora.change("PUT", CONNECT, form(&service)).await, refusal);
    instance.advance(Duration::from_secs(16 * 60));
    let refusal = refused(StatusCode::FORBIDDEN, "proof_needed");
    assert_eq!(admin.change("POST", DISCONNECT, json!({})).await, refusal);
    assert_eq!(admin.change("PUT", CONNECT, form(&service)).await, refusal);

    // Without the tick they stay in, and so do they after it comes back.
    let sent = json!({"sign_out": false, "proof": instance.next_code()});
    assert_eq!(admin.change("POST", DISCONNECT, sent).await, made());
    let entry =
        json!({"action": "service_disconnected", "actor": FIRST_ADMIN, "service": "Pocket ID"});
    assert_eq!(last_entries(&data, 1), std::slice::from_ref(&entry));
    assert_eq!(service_of(&mut admin).await, Value::Null);
    assert!(lottes.is_in().await && noras_phone.is_in().await);
    let gone = refused(StatusCode::CONFLICT, "no_sign_in_service");
    assert_eq!(admin.change("POST", DISCONNECT, json!({})).await, gone);
    assert_eq!(admin.change("PUT", CONNECT, form(&service)).await, gone);
    assert_eq!(nora.page().await["tie"]["waiting"], true);

    assert_eq!(admin.change("POST", CONNECT, form(&service)).await, made());
    assert_eq!(nora.page().await["tie"]["waiting"], false);
    assert_eq!(admin.change("POST", DISCONNECT, json!({})).await, made());
    assert!(!lottes.is_in().await && !noras_phone.is_in().await);
    assert!(nora.is_in().await && admin.is_in().await);
    assert_eq!(last_entries(&data, 3)[0], entry);
    instance.stop().await;
    // It stays gone.
    let instance = start(&data, &clock).await;
    admin.moves_to(&instance);
    assert_eq!(service_of(&mut admin).await, Value::Null);
    instance.stop().await;
}

/// Nobody takes their own last way in away (ADR-58 decision 14).
#[tokio::test]
async fn an_admin_keeps_the_service_that_is_their_own_only_way_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &clock, &service).await;
    ties(&mut admin, &service, &robin()).await;
    let gone = admin.change("POST", "/api/v1/me/password/remove", json!({}));
    assert_eq!(gone.await, made());
    let refusal = refused(StatusCode::CONFLICT, "service_is_only_way_in");
    assert_eq!(admin.change("POST", DISCONNECT, json!({})).await, refusal);
    let other = StandIn::start();
    assert_eq!(admin.change("PUT", CONNECT, form(&other)).await, refusal);
    let mut renamed = form(&service);
    renamed["name"] = json!("Home login");
    assert_eq!(admin.change("PUT", CONNECT, renamed).await, made());
    let added = json!({"new_password": "four green herons by the water"});
    let added = admin.change("POST", "/api/v1/me/password", added).await;
    assert_eq!(added, made());
    assert_eq!(admin.change("POST", DISCONNECT, json!({})).await, made());
    instance.stop().await;
}

/// What one admin asks for was judged against a service that another one changed
/// in the meantime.
#[tokio::test]
async fn a_change_does_not_undo_the_one_another_admin_just_made() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    let mut here = comes_in(&instance, &service, &robin()).await;
    here.prove(&instance).await;
    let other = StandIn::start();
    let (asked, go_on) = other.holds_its_next_answer();
    let moves = admin.change("PUT", CONNECT, form(&other));
    let renames = async {
        asked.await.expect("the other service is asked");
        let mut renamed = form(&service);
        renamed["name"] = json!("Home login");
        assert_eq!(here.change("PUT", CONNECT, renamed).await, made());
        go_on.send(()).expect("it waits");
    };
    let (moved, ()) = tokio::join!(moves, renames);
    let refusal = refused(StatusCode::CONFLICT, "service_changed_meanwhile");
    assert_eq!(moved, refusal);
    // And the same for a page that was open for longer.
    let mut late = form(&other);
    late["current_address"] = json!(other.url);
    assert_eq!(admin.change("PUT", CONNECT, late).await, refusal);
    let gone = json!({"current_address": other.url});
    assert_eq!(admin.change("POST", DISCONNECT, gone).await, refusal);
    let now = service_of(&mut admin).await;
    assert_eq!(
        (&now["name"], &now["address"]),
        (&json!("Home login"), &json!(service.url))
    );
    // A move that is sent again, when its answer got lost.
    let mut again = form(&service);
    again["current_address"] = json!(other.url);
    assert_eq!(admin.change("PUT", CONNECT, again).await, made());
    instance.stop().await;
}

/// Another admin with no way in left cannot take over.
#[tokio::test]
async fn the_last_admin_who_can_sign_in_keeps_the_role() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    let mut lottes = lottes(&instance, &mut admin, &service).await;
    let lotte = own_id(&mut lottes).await;
    let up = json!({"admin": true});
    assert_eq!(admin.change("PUT", &role(&lotte), up).await, made());
    let account = account_of(&lotte);
    let removed = admin.change("POST", &account, json!({})).await;
    assert_eq!(removed, made());
    let own = own_id(&mut admin).await;
    let last = refused(StatusCode::CONFLICT, "last_admin");
    let down = json!({"admin": false});
    assert_eq!(admin.change("PUT", &role(&own), down.clone()).await, last);
    let gone = admin.change("POST", &removal(&own), json!({})).await;
    assert_eq!(gone, last);
    // The one who cannot sign in can go.
    assert_eq!(admin.change("PUT", &role(&lotte), down).await, made());
    instance.stop().await;
}

#[tokio::test]
async fn an_admin_takes_somebody_elses_account_away_even_when_it_is_their_only_way_in() {
    let data = data_folder();
    let service = StandIn::start();
    let (instance, mut admin) = connected(&data, &stopped_clock(), &service).await;
    ties(&mut admin, &service, &robin()).await;
    let (nora_id, mut nora) = joined(&instance, &mut admin, "Nora").await;
    prove_as_joined(&mut nora, &instance).await;
    ties(&mut nora, &service, &lotte()).await;
    // Another admin's too.
    let raise = json!({"admin": true});
    let raised = admin.change("PUT", &role(&nora_id), raise).await;
    assert_eq!(raised, made());
    let mut phone = comes_in(&instance, &service, &lotte()).await;

    let own = own_id(&mut admin).await;
    assert_eq!(
        admin.change("POST", &account_of(&own), json!({})).await,
        refused(StatusCode::FORBIDDEN, "not_yourself")
    );
    instance.advance(Duration::from_secs(16 * 60));
    assert_eq!(
        admin.change("POST", &account_of(&nora_id), json!({})).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    let proof = json!({"proof": instance.next_code()});
    let removed = admin.change("POST", &account_of(&nora_id), proof).await;
    assert_eq!(removed, made());
    assert!(!phone.is_in().await);
    assert!(nora.is_in().await && admin.is_in().await);
    assert_eq!(
        last_entries(&data, 1),
        [json!({
            "action": "tie_removed", "actor": FIRST_ADMIN, "person": "Nora",
            "service": "Pocket ID",
            "signed_out": [{"address": "192.168.1.30", "device": CHROME}],
        })]
    );
    let page = nora.page().await;
    assert_eq!(page["tie"], Value::Null);
    let news = page["notices"].as_array().expect("notices");
    let told = news.iter().find(|each| each["what"] == "tie_removed");
    let told = told.expect("it is told");
    assert_eq!(
        (&told["by"], &told["service"]),
        (&json!(FIRST_ADMIN), &json!("Pocket ID"))
    );
    // The other admins get the mark on Security, as when a code is taken away.
    let security = body(admin.ask("GET", "/api/v1/security", None).await).await;
    let event = &security["events"][0];
    assert_eq!(
        (&event["what"], &event["person"]),
        (&json!("account_removed"), &json!("Nora"))
    );
    // Asked for twice, it is one change.
    let before = activity(&data).len();
    let again = admin.change("POST", &account_of(&nora_id), json!({})).await;
    assert_eq!((again, activity(&data).len()), (made(), before));

    // Somebody who has nothing else.
    let mut lottes = lottes(&instance, &mut admin, &service).await;
    let id = own_id(&mut lottes).await;
    let removed = admin.change("POST", &account_of(&id), json!({})).await;
    assert_eq!(removed, made());
    assert!(!lottes.is_in().await);
    let link = super::getting_back_in::link_for(&mut admin, &instance, &id).await;
    assert!(!link.is_empty());
    instance.stop().await;
}
