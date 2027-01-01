//! Setting up, signing in and signing out, through the assembled router of an
//! instance started over a temporary state folder.

use std::path::Path;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::clock::Clock;
use crate::config::log_capture::CapturedLogs;
use crate::server::test_instance::{
    FIRST_ADMIN, FIRST_KEY, FIRST_PASSWORD, TestInstance, environment, post_json, setup_code,
    sign_in_cookie_of, stopped_clock,
};
use crate::server::{fresh_setup_link, reset_link};

const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// A route behind the sign-in that needs no Vault.
const GUARDED: &str = "/api/v1/vaults";

fn data_folder() -> TempDir {
    TempDir::new_in("/tmp").expect("data folder")
}

/// The proxy [`start`] names. Whoever comes from outside comes through it.
const PROXY: &str = "10.11.12.13";
const WITH_A_PROXY: (&str, &str) = (crate::arrival::TRUSTED_PROXY, PROXY);

async fn start(data: &TempDir, clock: &Clock) -> TestInstance {
    TestInstance::start(data.path(), &[WITH_A_PROXY], clock)
        .await
        .expect("start")
}

async fn send(app: &Router, request: Request<Body>) -> Response {
    app.clone().oneshot(request).await.expect("response")
}

async fn body(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json body")
}

async fn get(app: &Router, uri: &str, cookie: Option<&str>) -> Response {
    let mut request = Request::builder().uri(uri).header("host", "localhost");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    send(app, request.body(Body::empty()).expect("request")).await
}

async fn status(app: &Router, uri: &str, cookie: Option<&str>) -> StatusCode {
    get(app, uri, cookie).await.status()
}

/// What the web app is told about whoever holds `cookie`, without how long a
/// sign-in lasts here.
async fn session(app: &Router, cookie: Option<&str>) -> Value {
    let mut session = body(get(app, "/api/v1/session", cookie).await).await;
    let days = session
        .as_object_mut()
        .expect("session")
        .remove("sign_in_days");
    assert!(days.is_some(), "{session}");
    session
}

async fn finish_setup(instance: &TestInstance, code: &str) -> Response {
    let request = json!({
        "code": code,
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_key": FIRST_KEY,
        "authenticator_code": instance.code(),
    });
    send(&instance.app, post_json("/api/v1/setup", request)).await
}

async fn check_setup(app: &Router, code: &str) -> StatusCode {
    let request = post_json("/api/v1/setup/check", json!({ "code": code }));
    send(app, request).await.status()
}

/// Sign in with the next code of the first admin's app, 30 seconds from now.
async fn sign_in(instance: &TestInstance, name: &str, password: &str, keep: bool) -> Response {
    let request = json!({
        "sign_in_name": name,
        "password": password,
        "authenticator_code": instance.next_code(),
        "keep_signed_in": keep,
    });
    send(&instance.app, post_json("/api/v1/sign-in", request)).await
}

fn state_file(data: &TempDir, name: &str) -> std::path::PathBuf {
    data.path().join("state").join(name)
}

/// The activity record, oldest entry first.
fn activity(data: &TempDir) -> Vec<Value> {
    std::fs::read_to_string(state_file(data, "activity.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("entry"))
        .collect()
}

/// Every file under `folder` with what it holds.
fn contents_under(folder: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    std::fs::read_dir(folder)
        .expect("folder")
        .flat_map(|entry| {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                contents_under(&path)
            } else {
                let contents = std::fs::read(&path).expect("file");
                vec![(path, contents)]
            }
        })
        .collect()
}

fn holds(contents: &[u8], secret: &str) -> bool {
    contents
        .windows(secret.len())
        .any(|window| window == secret.as_bytes())
}

#[tokio::test]
async fn a_fresh_start_writes_a_setup_link_and_the_log_names_its_file() {
    let data = data_folder();
    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
    // No web token, and an address the whole network can reach.
    let instance = TestInstance::start(data.path(), &[("HOST", "0.0.0.0")], &stopped_clock())
        .await
        .expect("start");
    drop(guard);

    let file = state_file(&data, "setup-link.txt");
    let code = setup_code(data.path(), "setup-link.txt");
    let logged = logs.lines().join("\n");
    assert!(logged.contains(&file.display().to_string()), "{logged}");
    assert!(!logged.contains(&code), "the log holds no working link");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).expect("file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "not_set_up"})
    );
    assert_eq!(
        status(&instance.app, GUARDED, None).await,
        StatusCode::UNAUTHORIZED
    );
    let early = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await;
    assert_eq!(early.status(), StatusCode::CONFLICT);
    assert_eq!(body(early).await["code"], "not_set_up");
    instance.stop().await;
}

#[tokio::test]
async fn the_setup_link_starts_with_the_public_address() {
    let data = data_folder();
    let settings = [("HATCHDOOR_PUBLIC_URL", "https://notes.example.com")];
    let instance = TestInstance::start(data.path(), &settings, &stopped_clock())
        .await
        .expect("start");
    let written = std::fs::read_to_string(state_file(&data, "setup-link.txt")).expect("link");
    let link = written.lines().last().expect("link line");
    assert!(
        link.starts_with("https://notes.example.com/setup#"),
        "{link}"
    );
    instance.stop().await;
}

#[tokio::test]
async fn the_setup_link_works_for_24_hours() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    let code = setup_code(data.path(), "setup-link.txt");
    clock.advance(DAY);
    assert_eq!(
        check_setup(&instance.app, &code).await,
        StatusCode::NO_CONTENT
    );
    clock.advance(Duration::from_secs(1));
    assert_eq!(check_setup(&instance.app, &code).await, StatusCode::GONE);
    let late = finish_setup(&instance, &code).await;
    assert_eq!(late.status(), StatusCode::GONE);
    assert_eq!(body(late).await["code"], "setup_link_dead");
    instance.stop().await;

    // A restart is how someone without the command gets another.
    let instance = start(&data, &clock).await;
    let second = setup_code(data.path(), "setup-link.txt");
    assert_ne!(second, code);
    assert_eq!(check_setup(&instance.app, &code).await, StatusCode::GONE);
    instance.stop().await;
    // One that still works stays.
    let instance = start(&data, &clock).await;
    assert_eq!(setup_code(data.path(), "setup-link.txt"), second);
    assert_eq!(
        check_setup(&instance.app, &second).await,
        StatusCode::NO_CONTENT
    );
    instance.stop().await;
}

/// A script does the same as the page: it presents the code the link carries
/// (ADR-14).
#[tokio::test]
async fn a_script_finishes_the_setup_once_and_is_signed_in() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let code = setup_code(data.path(), "setup-link.txt");

    for wrong in ["", "not-the-code"] {
        let refused = finish_setup(&instance, wrong).await;
        assert_eq!(refused.status(), StatusCode::GONE, "{wrong:?}");
    }
    // Both arrive before either is done.
    let (one, other) = tokio::join!(
        finish_setup(&instance, &code),
        finish_setup(&instance, &code)
    );
    let (won, lost) = if one.status() == StatusCode::OK {
        (one, other)
    } else {
        (other, one)
    };
    assert_eq!(won.status(), StatusCode::OK);
    assert_eq!(lost.status(), StatusCode::GONE);

    let cookie = sign_in_cookie_of(&won);
    // The id the browser keeps somebody's unsaved text under (#1062).
    let on_file: Value =
        serde_json::from_slice(&std::fs::read(state_file(&data, "people.json")).expect("people"))
            .expect("JSON");
    let id = on_file["people"][0]["id"].clone();
    assert!(id.is_string());
    let me = json!({
        "state": "signed_in",
        "person": {"id": id, "sign_in_name": FIRST_ADMIN, "admin": true},
    });
    assert_eq!(body(won).await, me);
    assert_eq!(session(&instance.app, Some(&cookie)).await, me);
    assert_eq!(
        status(&instance.app, GUARDED, Some(&cookie)).await,
        StatusCode::OK
    );
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "signed_out"})
    );
    assert!(!state_file(&data, "setup-link.txt").exists());
    assert_eq!(check_setup(&instance.app, &code).await, StatusCode::GONE);
    instance.stop().await;

    // Nor does a file put back later bring the link back to life.
    let instance = start(&data, &stopped_clock()).await;
    std::fs::write(
        state_file(&data, "setup-link.txt"),
        format!("# It works once, until 2999-01-01T00:00:00Z\nhttp://localhost/setup#{code}\n"),
    )
    .expect("put the link back");
    assert_eq!(check_setup(&instance.app, &code).await, StatusCode::GONE);
    assert_eq!(
        finish_setup(&instance, &code).await.status(),
        StatusCode::GONE
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_name_or_password_that_will_not_do_leaves_the_link_working() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let code = setup_code(data.path(), "setup-link.txt");
    for (name, password, field) in [
        ("", FIRST_PASSWORD, "sign_in_name"),
        ("two words", FIRST_PASSWORD, "sign_in_name"),
        ("a/b", FIRST_PASSWORD, "sign_in_name"),
        (FIRST_ADMIN, "seven 7", "password"),
        (FIRST_ADMIN, "Football", "password"),
    ] {
        let request = json!({
            "code": code,
            "sign_in_name": name,
            "password": password,
            "authenticator_key": FIRST_KEY,
            "authenticator_code": instance.code(),
        });
        let refused = send(&instance.app, post_json("/api/v1/setup", request)).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused = body(refused).await;
        assert_eq!(refused["field"], field, "{refused}");
    }
    assert_eq!(
        finish_setup(&instance, &code).await.status(),
        StatusCode::OK
    );
    instance.stop().await;
}

/// What the page or a script gets when the password is right and the second
/// step is missing.
async fn asked_for(app: &Router, uri: &str, request: Value) -> Value {
    let refused = send(app, post_json(uri, request)).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(refused.headers()["x-hatchdoor-auth"], "required");
    assert_eq!(refused.headers()["cache-control"], "no-store");
    assert!(!refused.headers().contains_key("set-cookie"));
    body(refused).await
}

/// Setting up without a browser: the first request brings a key, the second
/// one sends it back with the code an app shows for it.
#[tokio::test]
async fn setup_cannot_be_finished_without_a_working_code() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    let link = setup_code(data.path(), "setup-link.txt");
    let request = |more: Value| {
        let mut request = json!({
            "code": link,
            "sign_in_name": FIRST_ADMIN,
            "password": FIRST_PASSWORD,
        });
        let more = more.as_object().expect("fields").clone();
        request.as_object_mut().expect("request").extend(more);
        request
    };
    let app = &instance.app;
    let asked = asked_for(app, "/api/v1/setup", request(json!({}))).await;
    assert_eq!(asked["code"], "authenticator_setup_needed");
    let key = asked["authenticator"]["key"].as_str().expect("a key");
    assert_eq!(
        asked["authenticator"]["address"],
        format!("otpauth://totp/Hatchdoor:Robin?secret={key}&issuer=Hatchdoor")
    );
    let rows = asked["authenticator"]["scan"].as_array().expect("rows");
    assert!(rows.len() >= 21);

    let code = super::code_shown(key, clock.now());
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for (more, answer) in [
        (
            json!({"authenticator_code": code}),
            "authenticator_setup_needed",
        ),
        (
            json!({"authenticator_key": key}),
            "authenticator_setup_needed",
        ),
        (
            json!({"authenticator_key": key, "authenticator_code": wrong}),
            "wrong_authenticator_code",
        ),
        (
            json!({"authenticator_key": FIRST_KEY, "authenticator_code": code}),
            "wrong_authenticator_code",
        ),
    ] {
        let refused = asked_for(app, "/api/v1/setup", request(more)).await;
        assert_eq!(refused["code"], answer);
    }
    let short = request(json!({"authenticator_key": "ABC", "authenticator_code": code}));
    let short = send(app, post_json("/api/v1/setup", short)).await;
    assert_eq!(short.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body(short).await["field"], "authenticator_key");
    assert_eq!(session(app, None).await, json!({"state": "not_set_up"}));

    let right = request(json!({"authenticator_key": key, "authenticator_code": code}));
    let done = send(app, post_json("/api/v1/setup", right)).await;
    assert_eq!(done.status(), StatusCode::OK);
    instance.stop().await;
}

#[tokio::test]
async fn a_right_password_opens_nothing_without_a_code_that_was_not_used() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let app = &instance.app;
    let request = |more: Value| {
        let mut request = json!({"sign_in_name": FIRST_ADMIN, "password": FIRST_PASSWORD});
        let more = more.as_object().expect("fields").clone();
        request.as_object_mut().expect("request").extend(more);
        request
    };
    let asked = asked_for(app, "/api/v1/sign-in", request(json!({}))).await;
    assert_eq!(asked["code"], "authenticator_code_needed");
    assert!(asked.get("authenticator").is_none(), "no key goes out");

    // A key of their own does not stand in for the one on file.
    let other = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let theirs = super::code_shown(other, clock.now());
    let code = instance.next_code();
    for more in [
        json!({"authenticator_code": theirs}),
        json!({"authenticator_code": theirs, "authenticator_key": other}),
        json!({"authenticator_code": ""}),
        json!({"authenticator_code": &code[..5]}),
    ] {
        let refused = asked_for(app, "/api/v1/sign-in", request(more)).await;
        assert_eq!(refused["code"], "wrong_authenticator_code");
    }
    // Nor does a right code tell that the password was wrong.
    let wrong = json!({
        "sign_in_name": FIRST_ADMIN,
        "password": "three brown fox",
        "authenticator_code": code,
    });
    let refused = asked_for(app, "/api/v1/sign-in", wrong).await;
    assert_eq!(refused["code"], "wrong_name_or_password");

    // Two arrive at once with the same code, and one gets in.
    let send_it = || {
        let request = request(json!({"authenticator_code": code}));
        send(app, post_json("/api/v1/sign-in", request))
    };
    let (one, other) = tokio::join!(send_it(), send_it());
    let mut statuses = [one.status(), other.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::UNAUTHORIZED]);
    instance.stop().await;

    // A restart does not make it good again.
    let instance = start(&data, &clock).await;
    let again = request(json!({"authenticator_code": code}));
    let refused = asked_for(&instance.app, "/api/v1/sign-in", again).await;
    assert_eq!(refused["code"], "wrong_authenticator_code");
    assert!(
        refused["error"]
            .as_str()
            .expect("words")
            .contains("used already")
    );
    instance.stop().await;
}

/// As an instance looks that was set up before codes, or on which an admin
/// took a lost phone's code away.
#[tokio::test]
async fn someone_without_a_code_adds_one_at_sign_in_and_reaches_nothing_before() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    let cookie = instance.set_up(data.path()).await;
    instance.stop().await;
    let edit = |file: &str, change: fn(&mut Value)| {
        let file = state_file(&data, file);
        let mut contents = serde_json::from_slice(&std::fs::read(&file).expect("file")).unwrap();
        change(&mut contents);
        std::fs::write(&file, contents.to_string()).expect("write");
    };
    edit("people.json", |people| {
        let person = people["people"][0].as_object_mut().expect("person");
        person.remove("authenticator").expect("an authenticator");
    });
    edit("sign-ins.json", |sign_ins| {
        let sign_in = sign_ins["sign_ins"][0].as_object_mut().expect("sign-in");
        sign_in.remove("second_step").expect("a second step");
    });
    let instance = start(&data, &clock).await;
    let app = &instance.app;
    let signed_out = json!({"state": "signed_out"});
    assert_eq!(session(app, Some(&cookie)).await, signed_out);

    let name = json!({"sign_in_name": "robin", "password": FIRST_PASSWORD});
    let asked = asked_for(app, "/api/v1/sign-in", name).await;
    assert_eq!(asked["code"], "authenticator_setup_needed");
    let key = asked["authenticator"]["key"].as_str().expect("a key");
    let address = asked["authenticator"]["address"].as_str().expect("address");
    assert!(address.contains(":Robin?"), "{address}");
    let attempt = |code: &str| {
        json!({
            "sign_in_name": "robin",
            "password": FIRST_PASSWORD,
            "authenticator_key": key,
            "authenticator_code": code,
        })
    };
    let code = super::code_shown(key, clock.now());
    let wrong = if code == "000000" { "000001" } else { "000000" };
    let refused = asked_for(app, "/api/v1/sign-in", attempt(wrong)).await;
    assert_eq!(refused["code"], "wrong_authenticator_code");
    assert_eq!(activity(&data).len(), 1, "nothing happened yet");

    let done = send(app, post_json("/api/v1/sign-in", attempt(&code))).await;
    assert_eq!(done.status(), StatusCode::OK);
    let new = sign_in_cookie_of(&done);
    assert_eq!(status(app, GUARDED, Some(&new)).await, StatusCode::OK);
    // The older sign-in was made without a code, and stays worth nothing.
    assert_eq!(session(app, Some(&cookie)).await, signed_out);
    let actions: Vec<Value> = activity(&data)
        .into_iter()
        .map(|entry| entry["action"].clone())
        .collect();
    assert_eq!(
        actions,
        ["setup_finished", "authenticator_added", "signed_in"]
    );

    // From now on the new code is the one that is asked for.
    let name = json!({"sign_in_name": "robin", "password": FIRST_PASSWORD});
    let asked = asked_for(app, "/api/v1/sign-in", name).await;
    assert_eq!(asked["code"], "authenticator_code_needed");
    instance.stop().await;
}

/// The command reads the machine's own clock, so these run on it too.
#[tokio::test]
async fn the_command_prints_a_fresh_link_and_ends_the_one_before() {
    let data = data_folder();
    let clock = Clock::default();
    let environment = environment(data.path(), &[("PORT", "24824")]);
    let error = fresh_setup_link(&environment).expect_err("no instance here yet");
    assert!(error.contains("Start Hatchdoor first"), "{error}");
    assert!(!data.path().join("state").exists(), "nothing was written");

    let instance = start(&data, &clock).await;
    let first = setup_code(data.path(), "setup-link.txt");
    let before = std::fs::read(state_file(&data, "setup-link.txt")).expect("link");
    let code_of = |link: String| {
        let code = link
            .strip_prefix("http://localhost:24824/setup#")
            .unwrap_or_else(|| panic!("{link}"));
        code.to_string()
    };
    let second = code_of(fresh_setup_link(&environment).expect("a fresh link"));
    assert_eq!(check_setup(&instance.app, &first).await, StatusCode::GONE);
    let third = code_of(fresh_setup_link(&environment).expect("another"));
    assert_eq!(check_setup(&instance.app, &second).await, StatusCode::GONE);
    // A clock that went back makes the server's link end after the command's.
    // The command's still is the one that counts.
    let later = String::from_utf8(before.clone()).expect("text");
    let line = later.lines().nth(2).expect("the line with its end");
    let later = later.replace(line, "# It works once, until 2999-01-01T00:00:00Z");
    std::fs::write(state_file(&data, "setup-link.txt"), later).expect("write");
    assert_eq!(check_setup(&instance.app, &first).await, StatusCode::GONE);
    std::fs::write(state_file(&data, "setup-link.txt"), &before).expect("write");
    assert_eq!(
        std::fs::read(state_file(&data, "setup-link.txt")).expect("link"),
        before,
        "the command leaves the server's file alone"
    );
    assert_eq!(
        finish_setup(&instance, &third).await.status(),
        StatusCode::OK
    );

    let error = fresh_setup_link(&environment).expect_err("someone is on file");
    assert!(error.contains("already set up"), "{error}");
    assert!(!state_file(&data, "setup-link-fresh.txt").exists());
    instance.stop().await;
}

/// Every address of the web API the router names, asked without signing in,
/// from the server's own computer. A route added later is in this test
/// without anyone adding it.
#[tokio::test]
async fn every_web_route_needs_a_sign_in() {
    const OPEN: &[&str] = &[
        "/api/startup-status",
        "/api/v1/invite",
        "/api/v1/invite/check",
        "/api/v1/invite/leave",
        "/api/v1/reset",
        "/api/v1/reset/check",
        "/api/v1/reset/prove",
        "/api/v1/session",
        "/api/v1/setup",
        "/api/v1/setup/check",
        "/api/v1/setup/leave",
        "/api/v1/setup/old-token",
        "/api/v1/sign-in",
        "/api/v1/sign-in-service/code",
        "/api/v1/sign-in-service/leave",
        "/api/v1/sign-in-service/return",
        "/api/v1/sign-out",
        // Its own signature is the credential.
        "/api/v1/vaults/{vault_id}/transfers/{*path}",
        // On a demo only.
        "/api/v1/demo/analytics",
    ];
    let source = include_str!("../server.rs");
    let router = &source[source.find("pub fn build_router(").expect("the router")..];
    let router = &router[..router.find("\n}\n").expect("its end")];
    let routes: Vec<&str> = router
        .split('"')
        .filter(|text| text.starts_with("/api/") && !OPEN.contains(text))
        .collect();
    assert!(routes.len() > 30, "{routes:?}");

    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    instance.set_up(data.path()).await;
    for route in routes {
        let uri = route
            .replace("{vault_id}", "00000000-0000-4000-8000-000000000000")
            .replace("{slug}", "home")
            .replace("{person_id}", "nobody")
            .replace("{*path}", "scan.png");
        let mut refused = 0;
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let request = Request::builder()
                .method(method)
                .uri(&uri)
                .header("host", "localhost")
                .body(Body::empty())
                .expect("request");
            let response = send(&instance.app, request).await;
            match response.status() {
                StatusCode::UNAUTHORIZED => {
                    assert_eq!(response.headers()["x-hatchdoor-auth"], "required");
                    refused += 1;
                }
                StatusCode::METHOD_NOT_ALLOWED => {}
                other => panic!("{method} {uri} answered {other} without a sign-in"),
            }
        }
        assert!(refused > 0, "{uri}");
    }
    // The manual and the page itself stay open.
    for uri in ["/docs/home.md", "/docs/index.md", "/llms.txt", "/health"] {
        assert_eq!(status(&instance.app, uri, None).await, StatusCode::OK);
    }
    instance.stop().await;
}

#[tokio::test]
async fn a_wrong_name_a_wrong_password_and_a_removed_person_get_one_answer() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let cookie = instance.set_up(data.path()).await;
    let mut answers = Vec::new();
    for (name, password) in [
        ("somebody", FIRST_PASSWORD),
        (FIRST_ADMIN, "three brown fox"),
        ("", ""),
    ] {
        answers.push(sign_in(&instance, name, password, false).await);
    }
    // Capitals do not matter in a name, and they do in a password.
    let other_case = sign_in(&instance, "ROBIN", FIRST_PASSWORD, false).await;
    assert_eq!(other_case.status(), StatusCode::OK);
    answers.push(sign_in(&instance, FIRST_ADMIN, "Three brown foxes", false).await);
    instance.stop().await;

    let file = state_file(&data, "people.json");
    let mut people: Value =
        serde_json::from_slice(&std::fs::read(&file).expect("people")).expect("json");
    people["people"][0]["removed_at"] = json!("2027-01-15T08:00:00Z");
    std::fs::write(&file, people.to_string()).expect("remove the person");
    let instance = start(&data, &stopped_clock()).await;
    answers.push(sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await);
    assert_eq!(
        status(&instance.app, GUARDED, Some(&cookie)).await,
        StatusCode::UNAUTHORIZED,
        "their sign-in ends with them"
    );
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "signed_out"}),
        "an instance whose last person was removed is not open to a setup link"
    );
    instance.stop().await;

    let mut seen = Vec::new();
    for answer in answers {
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
        let mut headers: Vec<_> = answer
            .headers()
            .iter()
            .map(|(name, value)| format!("{name}: {value:?}"))
            .collect();
        headers.sort();
        assert!(headers.contains(&"x-hatchdoor-auth: \"required\"".to_string()));
        assert!(!headers.iter().any(|header| header.contains("set-cookie")));
        seen.push((headers, body(answer).await));
    }
    assert!(seen.windows(2).all(|pair| pair[0] == pair[1]), "{seen:#?}");
}

#[tokio::test]
async fn the_sign_in_is_a_cookie_no_script_reads_and_a_restart_keeps_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let set_cookie = |response: &Response| {
        response.headers()["set-cookie"]
            .to_str()
            .expect("cookie")
            .to_string()
    };
    let kept = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, true).await;
    let lasting = set_cookie(&kept);
    let passing = set_cookie(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await);
    for cookie in [&lasting, &passing] {
        assert!(cookie.contains("; HttpOnly"), "{cookie}");
        assert!(cookie.contains("; SameSite=Lax"), "{cookie}");
        assert!(cookie.contains("; Path=/"), "{cookie}");
    }
    assert!(lasting.contains("; Max-Age=2592000"), "{lasting}");
    assert!(!passing.contains("Max-Age"), "{passing}");
    instance.stop().await;

    let kept = sign_in_cookie_of(&kept);
    let instance = start(&data, &clock).await;
    assert_eq!(
        status(&instance.app, GUARDED, Some(&kept)).await,
        StatusCode::OK
    );

    let sign_out = Request::builder()
        .method("POST")
        .uri("/api/v1/sign-out")
        .header("cookie", &kept)
        .body(Body::empty())
        .expect("request");
    let signed_out = send(&instance.app, sign_out).await;
    assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
    assert!(set_cookie(&signed_out).contains("Max-Age=0"));
    assert_eq!(
        status(&instance.app, GUARDED, Some(&kept)).await,
        StatusCode::UNAUTHORIZED,
        "a copy of the cookie is worth nothing after signing out"
    );
    instance.stop().await;
    let instance = start(&data, &clock).await;
    assert_eq!(
        status(&instance.app, GUARDED, Some(&kept)).await,
        StatusCode::UNAUTHORIZED
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_sign_in_ends_by_itself() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let sign_in = async |keep| {
        sign_in_cookie_of(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, keep).await)
    };
    let kept = sign_in(true).await;
    let kept_at = clock.now();
    let forgotten = sign_in(false).await;
    let passing = sign_in(false).await;
    let second = Duration::from_secs(1);
    let ask = async |cookie: &str| status(&instance.app, GUARDED, Some(cookie)).await;

    // Used every 23 hours, one that is not kept goes on.
    for _ in 0..2 {
        clock.advance(23 * HOUR);
        assert_eq!(ask(&passing).await, StatusCode::OK);
    }
    assert_eq!(ask(&forgotten).await, StatusCode::UNAUTHORIZED);
    clock.advance(DAY - second);
    assert_eq!(ask(&passing).await, StatusCode::OK);
    clock.advance(DAY);
    assert_eq!(ask(&passing).await, StatusCode::UNAUTHORIZED);

    // One that is kept needs no use, and ends 30 days after it was made.
    let age = clock.now().duration_since(kept_at).expect("age");
    clock.advance(30 * DAY - age - second);
    assert_eq!(ask(&kept).await, StatusCode::OK);
    clock.advance(second);
    assert_eq!(ask(&kept).await, StatusCode::UNAUTHORIZED);
    instance.stop().await;
}

#[test]
fn a_refusal_shown_in_a_log_or_a_test_hides_the_new_key() {
    let offered = super::NewAuthenticator::for_person("robin").expect("offered");
    let key = offered.key.text();
    let shown = format!(
        "{:?}",
        super::Refused::AuthenticatorNeeded(Box::new(offered))
    );
    assert!(shown.contains("AuthenticatorNeeded"), "{shown}");
    assert!(!shown.contains(&key) && !shown.contains("otpauth"));
}

/// A tab nobody looks at goes on asking by itself, and that is no use.
#[tokio::test]
async fn a_page_left_open_does_not_keep_a_sign_in_going() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let cookie = sign_in_cookie_of(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await);
    let ask = async |uri: &str, name: &str, value: &str| {
        let request = Request::get(uri)
            .header("cookie", &cookie)
            .header(name, value)
            .body(Body::empty())
            .expect("request");
        let response = instance.app.clone().oneshot(request).await;
        response.expect("answer").status()
    };
    let unattended = ("x-hatchdoor-unattended", "1");
    let stream = ("accept", "text/event-stream");
    clock.advance(23 * HOUR);
    for (uri, (name, value)) in [(GUARDED, unattended), ("/api/v1/vaults/events", stream)] {
        assert_eq!(ask(uri, name, value).await, StatusCode::OK, "{uri}");
    }
    clock.advance(HOUR);
    for (uri, (name, value)) in [(GUARDED, unattended), ("/api/v1/vaults/events", stream)] {
        assert_eq!(
            ask(uri, name, value).await,
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );
    }
    instance.stop().await;
}

/// A page says whose it is, and somebody else may have signed in to the
/// browser since it loaded (#1062).
#[tokio::test]
async fn a_page_of_somebody_else_is_refused() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    instance.set_up(data.path()).await;
    let cookie = sign_in_cookie_of(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await);
    let me = session(&instance.app, Some(&cookie)).await;
    let id = me["person"]["id"].as_str().expect("id");
    let ask = async |uri: &str, person: &str| {
        let method = if uri.ends_with("/attachments") {
            "POST"
        } else {
            "GET"
        };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost")
            .header("cookie", &cookie)
            .header("x-hatchdoor-person", person)
            .body(Body::empty())
            .expect("request");
        let response = instance.app.clone().oneshot(request).await;
        response.expect("answer")
    };
    // Each has a guard of its own.
    for uri in [
        GUARDED,
        "/api/v1/vaults/none/attachments",
        "/api/v1/vaults/none/assets/a.png",
    ] {
        let status = ask(uri, id).await.status();
        assert_ne!(status, StatusCode::UNAUTHORIZED, "{uri}");
        let refused = ask(uri, "somebody-else").await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(refused.headers()["x-hatchdoor-auth"], "required", "{uri}");
    }
    // How the page finds out who it is.
    let session = body(ask("/api/v1/session", "somebody-else").await).await;
    assert_eq!(session["person"], me["person"]);
    instance.stop().await;
}

/// The moment of the last use outlives a restart, give or take the minutes
/// between two saves.
#[tokio::test]
async fn a_restart_does_not_end_a_sign_in_in_use() {
    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let cookie = sign_in_cookie_of(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await);
    clock.advance(20 * HOUR);
    assert_eq!(
        status(&instance.app, GUARDED, Some(&cookie)).await,
        StatusCode::OK
    );
    // Saved beside the request, which does not wait for it.
    let used = super::written_time(clock.now());
    let saved = || std::fs::read_to_string(state_file(&data, "sign-ins.json")).expect("sign-ins");
    for _ in 0..500 {
        if saved().contains(&used) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(saved().contains(&used));
    instance.stop().await;
    clock.advance(20 * HOUR);
    let instance = start(&data, &clock).await;
    assert_eq!(
        status(&instance.app, GUARDED, Some(&cookie)).await,
        StatusCode::OK
    );
    instance.stop().await;
}

#[tokio::test]
async fn a_change_sent_from_another_site_is_refused() {
    let data = data_folder();
    let settings = [("HATCHDOOR_PUBLIC_URL", "https://notes.example.com")];
    let instance = TestInstance::start(data.path(), &settings, &stopped_clock())
        .await
        .expect("start");
    let cookie = instance.set_up(data.path()).await;
    let cases: &[(&[(&str, &str)], bool)] = &[
        (&[("sec-fetch-site", "same-origin")], true),
        (&[("sec-fetch-site", "none")], true),
        (&[("sec-fetch-site", "cross-site")], false),
        (&[("sec-fetch-site", "same-site")], false),
        // It decides alone when it is there.
        (
            &[
                ("sec-fetch-site", "cross-site"),
                ("origin", "http://localhost"),
            ],
            false,
        ),
        (&[("origin", "http://localhost")], true),
        (&[("origin", "https://notes.example.com")], true),
        (&[("origin", "http://localhost:3000")], false),
        (
            &[("origin", "https://notes.example.com.evil.example")],
            false,
        ),
        (&[("origin", "null")], false),
        // Not a browser's page.
        (&[], true),
    ];
    for (headers, allowed) in cases {
        for (method, uri) in [
            ("POST", "/api/v1/folders"),
            ("PATCH", "/api/settings"),
            (
                "DELETE",
                "/api/v1/vaults/00000000-0000-4000-8000-000000000000",
            ),
            ("POST", "/api/v1/sign-in"),
            ("POST", "/api/v1/setup"),
        ] {
            let mut request = Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "localhost")
                .header("cookie", &cookie);
            for (name, value) in *headers {
                request = request.header(*name, *value);
            }
            let answer = send(&instance.app, request.body(Body::empty()).expect("request")).await;
            assert_eq!(
                answer.status() != StatusCode::FORBIDDEN,
                *allowed,
                "{method} {uri} {headers:?}: {}",
                answer.status()
            );
        }
    }
    // Reading changes nothing, and a link on another site may lead here.
    let read = Request::builder()
        .uri(GUARDED)
        .header("cookie", &cookie)
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .expect("request");
    assert_eq!(send(&instance.app, read).await.status(), StatusCode::OK);
    instance.stop().await;
}

#[tokio::test]
async fn the_record_and_the_log_have_the_setup_and_every_sign_in_and_no_secret() {
    let data = data_folder();
    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::DEBUG));
    let instance = start(&data, &stopped_clock()).await;
    let code = setup_code(data.path(), "setup-link.txt");
    let first = instance.set_up(data.path()).await;
    sign_in(&instance, FIRST_ADMIN, "a wrong password", false).await;
    let app = instance.app_from("[::ffff:192.168.1.20]:50001".parse().expect("address"));
    let used = instance.next_code();
    let mut request = post_json(
        "/api/v1/sign-in",
        json!({
            "sign_in_name": FIRST_ADMIN,
            "password": FIRST_PASSWORD,
            "authenticator_code": used,
        }),
    );
    let device = "Mozilla/5.0 (X11; Linux) \u{202e}Firefox";
    request.headers_mut().insert(
        "user-agent",
        axum::http::HeaderValue::from_bytes(device.as_bytes()).expect("header"),
    );
    let second = sign_in_cookie_of(&send(&app, request).await);
    instance.stop().await;
    drop(guard);

    let entries = activity(&data);
    assert_eq!(entries.len(), 2, "{entries:#?}");
    let people: Value =
        serde_json::from_slice(&std::fs::read(state_file(&data, "people.json")).expect("people"))
            .expect("json");
    let actor = json!({
        "person_id": people["people"][0]["id"],
        "sign_in_name": FIRST_ADMIN,
    });
    assert_eq!(
        entries[0],
        json!({
            "at": "2027-01-15T08:00:00Z",
            "action": "setup_finished",
            "actor": actor,
            "way_in": "password",
            "address": "127.0.0.1",
        })
    );
    assert_eq!(entries[1]["action"], "signed_in");
    assert_eq!(entries[1]["address"], "192.168.1.20");
    assert_eq!(
        entries[1]["device"], "Mozilla/5.0 (X11; Linux) Firefox",
        "no character that could disguise a line"
    );

    let lines: Vec<String> = logs
        .lines()
        .into_iter()
        .filter(|line| line.contains("Activity: "))
        .collect();
    assert_eq!(lines.len(), 2, "{lines:#?}");
    assert!(lines[0].contains("setup finished") && lines[0].contains(FIRST_ADMIN));
    assert!(lines[1].contains("signed in") && lines[1].contains("192.168.1.20"));

    // Neither the folder nor the log is worth stealing.
    let mut everything = contents_under(data.path());
    everything.push(("the log".into(), logs.lines().join("\n").into_bytes()));
    let value = |cookie: &str| cookie.split_once('=').expect("cookie").1.to_string();
    for secret in [
        FIRST_PASSWORD,
        &code,
        &value(&first),
        &value(&second),
        FIRST_KEY,
    ] {
        for (path, contents) in &everything {
            // The authenticator key is one Hatchdoor has to use as it is, so
            // the people file keeps it, for its own account only (ADR-61).
            let allowed = secret == FIRST_KEY && path.ends_with("state/people.json");
            assert_eq!(holds(contents, secret), allowed, "{}", path.display());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(state_file(&data, "people.json")).expect("people");
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
}

/// Files that were there and cannot be read let nobody in, and stay as they
/// are (ADR-61).
#[tokio::test]
async fn damaged_people_files_let_nobody_in_and_are_left_alone() {
    type Damage = fn(&Path);
    const FILES: [&str; 3] = ["people.json", "sign-ins.json", "vault-access.json"];
    let cases: [(&str, Damage); 7] = [
        ("half a file of owners", |state| {
            std::fs::write(state.join("vault-access.json"), b"{\"schema_version\": 1,").unwrap();
        }),
        ("no owners", |state| {
            std::fs::remove_file(state.join("vault-access.json")).unwrap();
        }),
        ("half a file", |state| {
            std::fs::write(state.join("people.json"), b"{\"schema_version\": 1, \"peo").unwrap();
        }),
        ("a later format", |state| {
            std::fs::write(state.join("people.json"), b"{\"schema_version\": 2}").unwrap();
        }),
        ("no sign-ins", |state| {
            std::fs::remove_file(state.join("sign-ins.json")).unwrap();
        }),
        ("no people", |state| {
            std::fs::remove_file(state.join("people.json")).unwrap();
        }),
        ("neither", |state| {
            std::fs::remove_file(state.join("people.json")).unwrap();
            std::fs::remove_file(state.join("sign-ins.json")).unwrap();
        }),
    ];
    for (what, damage) in cases {
        let data = data_folder();
        let instance = start(&data, &stopped_clock()).await;
        let cookie = instance.set_up(data.path()).await;
        instance.stop().await;
        let state = data.path().join("state");
        damage(&state);
        let people_files = || FILES.map(|name| std::fs::read(state.join(name)).ok());
        let before = people_files();

        let logs = CapturedLogs::default();
        let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::ERROR));
        let instance = start(&data, &stopped_clock()).await;
        drop(guard);
        let logged = logs.lines().join("\n");
        assert!(logged.contains("Nobody can sign in"), "{what}: {logged}");
        assert_eq!(
            session(&instance.app, Some(&cookie)).await,
            json!({"state": "damaged"}),
            "{what}"
        );
        assert_eq!(
            status(&instance.app, GUARDED, Some(&cookie)).await,
            StatusCode::UNAUTHORIZED,
            "{what}"
        );
        let refused = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await;
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE, "{what}");
        assert!(!state.join("setup-link.txt").exists(), "{what}");
        fresh_setup_link(&environment(data.path(), &[])).expect_err(what);
        reset_link(&environment(data.path(), &[]), FIRST_ADMIN).expect_err(what);
        instance.stop().await;
        assert_eq!(people_files(), before, "{what}");
    }
}

/// A state folder that stops taking files refuses the change whole.
#[tokio::test]
async fn a_setup_that_cannot_be_recorded_did_not_happen() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let code = setup_code(data.path(), "setup-link.txt");
    // A folder where the activity record belongs.
    std::fs::create_dir(state_file(&data, "activity.jsonl")).expect("in the way");
    let failed = finish_setup(&instance, &code).await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        session(&instance.app, None).await,
        json!({"state": "not_set_up"})
    );
    std::fs::remove_dir(state_file(&data, "activity.jsonl")).expect("out of the way");
    assert_eq!(
        finish_setup(&instance, &code).await.status(),
        StatusCode::OK
    );
    assert_eq!(activity(&data).len(), 1);
    instance.stop().await;
}

/// ADR-63: a demo is what it was on 2.x, also over the folder of an instance
/// that has people.
#[tokio::test]
async fn a_demo_has_no_sign_in_and_touches_no_people_file() {
    let fresh = data_folder();
    let used = data_folder();
    let instance = start(&used, &stopped_clock()).await;
    let cookie = instance.set_up(used.path()).await;
    instance.stop().await;
    let people_files = |data: &TempDir| {
        [
            "people.json",
            "sign-ins.json",
            "activity.jsonl",
            "setup-link.txt",
        ]
        .map(|name| std::fs::read(state_file(data, name)).ok())
    };
    for data in [&fresh, &used] {
        let before = people_files(data);
        let settings = [("HATCHDOOR_DEMO_MODE", "true"), ("HOST", "0.0.0.0")];
        let demo = TestInstance::start(data.path(), &settings, &stopped_clock())
            .await
            .expect("start");
        assert_eq!(status(&demo.app, GUARDED, None).await, StatusCode::OK);
        for uri in [
            "/api/v1/session",
            "/api/settings",
            "/api/v1/me",
            "/api/v1/people",
            "/api/v1/groups",
        ] {
            let unknown = status(&demo.app, uri, Some(&cookie)).await;
            assert_eq!(unknown, StatusCode::NOT_FOUND, "{uri}");
        }
        for page in ["/setup", "/invite", "/reset", "/sign-in"] {
            let answer = get(&demo.app, page, None).await;
            assert_eq!(answer.headers()["location"], "/", "{page}");
        }
        for uri in [
            "/api/v1/setup",
            "/api/v1/invite",
            "/api/v1/reset",
            "/api/v1/sign-in",
            "/api/v1/sign-out",
            "/api/v1/security/sign-in-service/disconnect",
            "/api/v1/people/somebody/sign-in-service/remove",
            "/auth/signed-out",
        ] {
            let answer = send(&demo.app, post_json(uri, json!({}))).await;
            // The web app's setup page knows a demo by this answer.
            assert_eq!(answer.status(), StatusCode::METHOD_NOT_ALLOWED, "{uri}");
            assert!(!answer.headers().contains_key("set-cookie"), "{uri}");
        }
        demo.stop().await;
        assert_eq!(people_files(data), before);
    }
    assert!(people_files(&fresh).iter().all(Option::is_none));
    let command = environment(fresh.path(), &[("HATCHDOOR_DEMO_MODE", "true")]);
    fresh_setup_link(&command).expect_err("a demo has no setup");
    // The folder with somebody in it, or its emptiness would be the reason.
    let command = environment(used.path(), &[("HATCHDOOR_DEMO_MODE", "true")]);
    let why = reset_link(&command, FIRST_ADMIN).expect_err("a demo has nobody");
    assert!(why.contains("public demo"), "{why}");
}

/// A dev folder from 2.x has a registry and settings and no people.
#[tokio::test]
async fn a_folder_of_2_x_starts_as_if_fresh_and_keeps_its_vaults() {
    let data = data_folder();
    let vault = data.path().join("vault/family");
    std::fs::create_dir_all(&vault).expect("Vault folder");
    crate::vault_registry::VaultRegistryStore::new(state_file(&data, "vaults.json"))
        .add(
            0,
            crate::vault_registry::NewVaultDefinition {
                name: "Family".to_string(),
                enabled: true,
                source: crate::vault_registry::VaultSource::Local { path: vault },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("register the Vault");
    let settings = [("HATCHDOOR_WEB_BEARER_TOKEN", "the-old-token")];
    let instance = TestInstance::start(data.path(), &settings, &stopped_clock())
        .await
        .expect("start");
    let request = Request::builder()
        .uri(GUARDED)
        .header("authorization", "Bearer the-old-token")
        .body(Body::empty())
        .expect("request");
    let old = send(&instance.app, request).await;
    assert_eq!(old.status(), StatusCode::UNAUTHORIZED);
    let cookie = instance.set_up(data.path()).await;
    let vaults = body(get(&instance.app, GUARDED, Some(&cookie)).await).await;
    assert_eq!(vaults["vaults"][0]["name"], "Family");
    instance.stop().await;
}

/// A first start cut between its two writes leaves the people file alone.
#[tokio::test]
async fn a_first_start_cut_short_is_finished_by_the_next() {
    let data = data_folder();
    start(&data, &stopped_clock()).await.stop().await;
    let state = data.path().join("state");
    for file in ["sign-ins.json", "setup-link.txt", "instance.json"] {
        std::fs::remove_file(state.join(file)).expect(file);
    }
    let instance = start(&data, &stopped_clock()).await;
    assert!(state.join("sign-ins.json").exists());
    instance.set_up(data.path()).await;
    instance.stop().await;
}

/// Bodies the routes cannot read get their answer in the same form as every
/// other refusal.
#[tokio::test]
async fn a_body_that_is_no_request_is_refused_in_json() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    for uri in [
        "/api/v1/setup/check",
        "/api/v1/setup",
        "/api/v1/invite/check",
        "/api/v1/invite",
        "/api/v1/sign-in",
    ] {
        let answer = send(&instance.app, post_json(uri, json!({"code": 1}))).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(answer.headers()["cache-control"], "no-store", "{uri}");
        assert_eq!(body(answer).await["code"], "invalid_request", "{uri}");
    }
    instance.stop().await;
}

/// Cookies ignore the port, so two instances on one computer share a jar.
#[tokio::test]
async fn two_instances_on_one_host_name_keep_their_own_sign_in() {
    let (one, two) = (data_folder(), data_folder());
    let clock = stopped_clock();
    let (first, second) = (start(&one, &clock).await, start(&two, &clock).await);
    let cookies = [
        first.set_up(one.path()).await,
        second.set_up(two.path()).await,
    ];
    let name = |cookie: &String| cookie.split_once('=').expect("cookie").0.to_string();
    assert_ne!(name(&cookies[0]), name(&cookies[1]));
    let jar = cookies.join("; ");
    for app in [&first.app, &second.app] {
        assert_eq!(status(app, GUARDED, Some(&jar)).await, StatusCode::OK);
    }
    // An older cookie of the same name does not hide the good one.
    let stale = format!("{}=old; {}", name(&cookies[0]), cookies[0]);
    assert_eq!(
        status(&first.app, GUARDED, Some(&stale)).await,
        StatusCode::OK
    );
    first.stop().await;
    second.stop().await;
}

/// Someone leaving a shared computer gets out, whatever the disk says.
#[tokio::test]
async fn signing_out_works_when_the_disk_takes_nothing() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let cookie = instance.set_up(data.path()).await;
    // A folder where the sign-ins belong: nothing can take its place.
    let file = state_file(&data, "sign-ins.json");
    std::fs::remove_file(&file).expect("remove");
    std::fs::create_dir_all(file.join("in the way")).expect("folder");
    let sign_out = Request::builder()
        .method("POST")
        .uri("/api/v1/sign-out")
        .header("cookie", &cookie)
        .body(Body::empty())
        .expect("request");
    let answer = send(&instance.app, sign_out).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    assert!(answer.headers().contains_key("set-cookie"));
    assert_eq!(
        status(&instance.app, GUARDED, Some(&cookie)).await,
        StatusCode::UNAUTHORIZED
    );
    instance.stop().await;
}

/// ADR-58 decision 3: the event stream asks again before each event.
#[tokio::test]
async fn the_event_stream_ends_with_the_sign_in_it_was_opened_with() {
    use tokio_stream::StreamExt;

    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let cookie = instance.set_up(data.path()).await;
    let other = sign_in_cookie_of(&sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, true).await);
    let open = async |cookie: &str| {
        let response = get(&instance.app, "/api/v1/vaults/events", Some(cookie)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut events = response.into_body().into_data_stream();
        let first = events.next().await.expect("an event").expect("bytes");
        assert!(holds(&first, "vault-collection-revision"));
        events
    };
    let mut ended = open(&cookie).await;
    let mut standing = open(&other).await;
    let sign_out = Request::builder()
        .method("POST")
        .uri("/api/v1/sign-out")
        .header("cookie", &cookie)
        .body(Body::empty())
        .expect("request");
    send(&instance.app, sign_out).await;

    let folder = data.path().join("another-vault");
    std::fs::create_dir(&folder).expect("folder");
    let listed = body(get(&instance.app, GUARDED, Some(&other)).await).await;
    let mut create = post_json(
        "/api/v1/vaults",
        json!({
            "expected_registry_revision": listed["registry_revision"],
            "name": "Another",
            "enabled": true,
            "source": {"type": "local", "path": folder},
        }),
    );
    let cookie = other.parse().expect("header");
    create.headers_mut().insert("cookie", cookie);
    let created = send(&instance.app, create).await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let soon = Duration::from_secs(10);
    let next = tokio::time::timeout(soon, ended.next()).await;
    assert!(next.expect("the stream ends").is_none());
    let next = tokio::time::timeout(soon, standing.next()).await;
    let next = next.expect("an event").expect("still open").expect("bytes");
    assert!(holds(&next, "vault-collection-revision"));
    instance.stop().await;
}

/// A page left open hears that its sign-in ended by itself, so it can hide
/// the note, although nothing in the collection changes.
#[tokio::test]
async fn the_event_stream_ends_when_the_sign_in_runs_out() {
    use tokio_stream::StreamExt;

    let data = data_folder();
    let clock = stopped_clock();
    let instance = start(&data, &clock).await;
    instance.set_up(data.path()).await;
    let cookie = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await;
    let cookie = sign_in_cookie_of(&cookie);
    let response = get(&instance.app, "/api/v1/vaults/events", Some(&cookie)).await;
    let mut events = response.into_body().into_data_stream();
    let first = events.next().await.expect("an event").expect("bytes");
    assert!(holds(&first, "vault-collection-revision"));
    let while_it_stands = tokio::time::timeout(Duration::from_millis(200), events.next());
    while_it_stands.await.expect_err("the stream stays open");
    clock.advance(DAY);
    let next = tokio::time::timeout(Duration::from_secs(10), events.next()).await;
    assert!(next.expect("the stream ends").is_none());
    instance.stop().await;
}

/// A caller who hangs up does not end the check that runs for them, so its
/// turn stays taken until it is done.
#[tokio::test]
async fn a_password_check_keeps_its_turn_when_its_caller_leaves() {
    let people = super::PeopleAccess::of_a_demo(Clock::default());
    let turns = || people.inner.password_checks.available_permits();
    let all = turns();
    let (started, wait_for_start) = tokio::sync::oneshot::channel();
    let (finish, wait_to_finish) = std::sync::mpsc::channel::<()>();
    let caller = tokio::spawn({
        let people = people.clone();
        async move {
            people
                .with_a_password_turn(move |_| {
                    let _ = started.send(());
                    let _ = wait_to_finish.recv();
                    Ok(())
                })
                .await
        }
    });
    wait_for_start.await.expect("started");
    caller.abort();
    assert!(caller.await.expect_err("aborted").is_cancelled());
    assert_eq!(turns(), all - 1);
    finish.send(()).expect("still running");
    for _ in 0..500 {
        if turns() == all {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(turns(), all);
}

mod agent_keys;
mod demo_person;
mod getting_back_in;
mod groups;
mod home_folders;
mod manage_and_admin_keys;
mod managing;
mod other_peoples_vaults;
mod own_page;
mod own_vaults;
mod saved_changes;
mod security;
mod service_change;
mod service_on_links;
mod service_sign_out;
mod service_without_a_password;
mod sign_in_service;
pub(super) mod stand_in_service;
mod stopped_adds;
mod stopped_moves;
mod token_from_2x;
mod update_from_2x;
mod vault_access;
mod was_public;
mod who_did_what;
mod wrong_guesses;
