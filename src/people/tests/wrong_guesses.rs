//! Wrong guesses slow down and nobody is locked out (ADR-58 decision 7),
//! through the assembled router with the moment and the address set by the
//! test.

use super::agent_keys::{KEYS, NONE, asked, make_at, shared};
use super::getting_back_in::reset_link;
use super::managing::{self, joined, own_id};
use super::own_page::{Browser, FIREFOX, SECOND_KEY, begun};
use super::*;
use crate::people::code_shown;

const WRONG: &str = "a wrong password";
const HALF_AN_HOUR: Duration = Duration::from_secs(30 * 60);
const SECOND: Duration = Duration::from_secs(1);

/// A browser nobody here signed in with before.
fn stranger(instance: &TestInstance, address: &'static str) -> Browser {
    Browser::at(instance, address, FIREFOX)
}

/// What a door answered: the status, the code of a refusal and the seconds
/// it asks to wait.
#[derive(Debug, PartialEq)]
struct Answered(u16, String, Option<u64>);

impl Answered {
    fn is_slowed(&self) -> bool {
        self.0 == 429 && self.1 == "too_many_tries" && self.2.is_some()
    }
}

async fn answered(response: Response) -> Answered {
    let status = response.status().as_u16();
    let wait = response.headers().get("retry-after").map(|wait| {
        let wait = wait.to_str().expect("text");
        wait.parse().expect("whole seconds")
    });
    let bytes = to_bytes(response.into_body(), usize::MAX);
    let sent: Value = serde_json::from_slice(&bytes.await.expect("body")).unwrap_or_default();
    let code = sent["code"].as_str().unwrap_or_default().to_string();
    Answered(status, code, wait)
}

async fn tries(browser: &mut Browser, name: &str, password: &str, code: Option<&str>) -> Answered {
    let sent = json!({
        "sign_in_name": name,
        "password": password,
        "authenticator_code": code,
    });
    answered(browser.ask("POST", "/api/v1/sign-in", Some(sent)).await).await
}

#[tokio::test]
async fn the_eleventh_wrong_password_from_one_address_waits() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    let mut guesser = stranger(&instance, "192.168.1.66");
    for _ in 0..10 {
        let wrong = tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
        assert_eq!(wrong, Answered(401, "wrong_name_or_password".into(), None));
    }
    let code = instance.next_code();
    let wrong = tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    assert_eq!(wrong.0, 401, "30 seconds later");
    let slowed = tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    assert_eq!(slowed, Answered(429, "too_many_tries".into(), Some(30)));

    // A right one waits there too, and does not anywhere else.
    let right = tries(&mut guesser, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert!(right.is_slowed(), "{right:?}");
    let mut elsewhere = stranger(&instance, "192.168.1.67");
    let right = tries(&mut elsewhere, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert_eq!(right.0, 200, "{right:?}");

    // Asking again does not make the wait longer.
    instance.advance(29 * SECOND + SECOND / 2);
    let slowed = tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    assert_eq!(slowed.2, Some(1));
    let code = instance.next_code();
    let right = tries(&mut guesser, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert_eq!(right.0, 200, "{right:?}");

    // And once the half hour is over, nothing waits.
    instance.advance(HALF_AN_HOUR);
    for _ in 0..10 {
        assert_eq!(tries(&mut guesser, FIRST_ADMIN, WRONG, None).await.0, 401);
    }
    instance.stop().await;
}

/// From outside, through the proxy, with nothing of an earlier visit.
const OUTSIDE: [&str; 6] = [
    "203.0.113.1",
    "203.0.113.2",
    "203.0.113.3",
    "203.0.113.4",
    "203.0.113.5",
    "[2001:db8:0:1::5]",
];

/// Two wrong passwords at `name` from each of five addresses.
async fn many_guess_at(instance: &TestInstance, name: &str) {
    for address in &OUTSIDE[..5] {
        for _ in 0..2 {
            let mut guesser = stranger(instance, address);
            assert_eq!(tries(&mut guesser, name, WRONG, None).await.0, 401);
        }
    }
}

#[tokio::test]
async fn many_addresses_at_one_name_space_its_tries_and_lock_nobody_out() {
    let data = data_folder();
    let (instance, mut laptop) = begun(&data, &stopped_clock()).await;
    let code = instance.next_code();
    many_guess_at(&instance, FIRST_ADMIN).await;

    // However the name is written, and whether or not the password is right.
    for (name, password) in [
        (FIRST_ADMIN, WRONG),
        (" ROBIN", WRONG),
        (FIRST_ADMIN, FIRST_PASSWORD),
    ] {
        let mut fresh = stranger(&instance, OUTSIDE[5]);
        let slowed = tries(&mut fresh, name, password, Some(&code)).await;
        assert_eq!(slowed, Answered(429, "too_many_tries".into(), Some(30)));
    }
    // Another name is not slowed, and neither is a browser they used before.
    let mut fresh = stranger(&instance, OUTSIDE[5]);
    assert_eq!(tries(&mut fresh, "Somebody", WRONG, None).await.0, 401);
    let known = tries(&mut laptop, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert_eq!(known.0, 200, "{known:?}");

    let code = instance.next_code();
    let mut fresh = stranger(&instance, OUTSIDE[5]);
    let right = tries(&mut fresh, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert_eq!(right.0, 200, "{right:?}");
    instance.stop().await;
}

/// Ten from each address before the next one starts, so that the newest ten
/// are never of more than two.
#[tokio::test]
async fn addresses_that_take_turns_at_one_name_are_many_too() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    for address in &OUTSIDE[..3] {
        for _ in 0..10 {
            let mut guesser = stranger(&instance, address);
            let answered = tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
            // The first of the third address makes it many.
            if answered.0 != 401 {
                assert_eq!((*address, answered.0), (OUTSIDE[2], 429));
            }
        }
    }
    let mut fourth = stranger(&instance, OUTSIDE[3]);
    let slowed = tries(&mut fourth, FIRST_ADMIN, WRONG, None).await;
    assert_eq!(slowed, Answered(429, "too_many_tries".into(), Some(30)));
    instance.stop().await;
}

/// One address guessing at a name slows itself, not the name.
#[tokio::test]
async fn the_guesses_of_one_address_do_not_slow_the_name() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    for _ in 0..10 {
        let mut guesser = stranger(&instance, OUTSIDE[0]);
        tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    }
    let mut other = stranger(&instance, OUTSIDE[1]);
    assert_eq!(tries(&mut other, FIRST_ADMIN, WRONG, None).await.0, 401);
    instance.stop().await;
}

/// One IPv6 connection has a whole range to come from.
#[tokio::test]
async fn neighbouring_ipv6_addresses_count_as_one() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    for _ in 0..5 {
        for address in ["[2001:db8:0:1::5]", "[2001:db8:0:1:ff::6]"] {
            let mut guesser = stranger(&instance, address);
            assert_eq!(tries(&mut guesser, "Somebody", WRONG, None).await.0, 401);
        }
    }
    let mut guesser = stranger(&instance, "[2001:db8:0:1:2:3:4:5]");
    assert!(tries(&mut guesser, "Else", WRONG, None).await.is_slowed());
    let mut other = stranger(&instance, "[2001:db8:0:2::5]");
    assert_eq!(tries(&mut other, "Else", WRONG, None).await.0, 401);
    instance.stop().await;
}

#[tokio::test]
async fn the_slowed_answer_does_not_tell_who_is_here() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    let mut seen = Vec::new();
    for name in [FIRST_ADMIN, "nobody-here"] {
        many_guess_at(&instance, name).await;
        let mut fresh = stranger(&instance, OUTSIDE[5]);
        let sent = json!({ "sign_in_name": name, "password": WRONG });
        let answer = fresh.ask("POST", "/api/v1/sign-in", Some(sent)).await;
        seen.push((
            answer.status(),
            answer.headers().clone(),
            body(answer).await,
        ));
        // The addresses start afresh and the names stay apart.
        instance.advance(HALF_AN_HOUR);
    }
    assert_eq!(seen[0].0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        seen[0].2["error"],
        "Too many wrong tries. Wait a moment, then try again. Nobody gets locked out."
    );
    assert_eq!(seen[0], seen[1]);
    instance.stop().await;
}

/// Send ten different wrong ones and then one more, from an address with
/// nothing against it, and see that a password waits there too afterwards.
async fn ten_are_wrong_and_then_waits(
    browser: &mut Browser,
    uri: &str,
    refused: (u16, &str),
    wrong: impl Fn(usize) -> Value,
) {
    for nth in 0..10 {
        let answer = browser.ask("POST", uri, Some(wrong(nth))).await;
        let answer = answered(answer).await;
        assert_eq!((answer.0, &*answer.1), refused, "{uri} {nth}");
    }
    let answer = answered(browser.ask("POST", uri, Some(wrong(10))).await).await;
    assert_eq!(
        answer,
        Answered(429, "too_many_tries".into(), Some(30)),
        "{uri}"
    );
}

#[tokio::test]
async fn wrong_codes_are_counted_like_wrong_passwords() {
    let data = data_folder();
    let (instance, mut laptop) = begun(&data, &stopped_clock()).await;
    let sign_in = |_| {
        json!({
            "sign_in_name": FIRST_ADMIN,
            "password": FIRST_PASSWORD,
            "authenticator_code": "000000",
        })
    };
    let mut guesser = stranger(&instance, "192.168.1.66");
    let refused = (401, "wrong_authenticator_code");
    ten_are_wrong_and_then_waits(&mut guesser, "/api/v1/sign-in", refused, sign_in).await;

    // Not six digits, or none at all, is no guess.
    let mut typist = stranger(&instance, "192.168.1.67");
    for nth in 0..12 {
        let code = (nth % 2 == 0).then_some("12");
        let answer = tries(&mut typist, FIRST_ADMIN, FIRST_PASSWORD, code).await;
        assert_eq!(answer.0, 401, "{answer:?}");
    }

    // On the page of someone who is signed in.
    let proof = |_| json!({ "proof": "000000" });
    let refused = (403, "wrong_proof");
    ten_are_wrong_and_then_waits(&mut laptop, "/api/v1/me/proof", refused, proof).await;
    // Whoever else sits at that address now waits as well.
    let mut other = stranger(&instance, "192.168.1.20");
    assert!(tries(&mut other, "Somebody", WRONG, None).await.is_slowed());
    instance.advance(30 * SECOND);
    laptop.prove(&instance).await;

    // The current password is a password.
    instance.advance(HALF_AN_HOUR);
    laptop.prove(&instance).await;
    for nth in 0..11 {
        let sent = json!({ "current_password": WRONG, "new_password": "seven slow barges" });
        let answer = laptop.ask("PUT", "/api/v1/me/password", Some(sent)).await;
        let answer = answered(answer).await;
        assert_eq!(answer.is_slowed(), nth == 10, "{nth} {answer:?}");
    }
    instance.stop().await;
}

#[tokio::test]
async fn wrong_link_codes_are_counted_like_wrong_passwords() {
    let data = data_folder();
    let instance = start(&data, &stopped_clock()).await;
    let link = |nth| json!({ "code": format!("made-up-{nth}") });
    let mut guesser = stranger(&instance, "192.168.1.66");
    let refused = (410, "setup_link_dead");
    ten_are_wrong_and_then_waits(&mut guesser, "/api/v1/setup/check", refused, link).await;
    // The right one works at once, there too: nobody can guess it.
    let code = json!({ "code": setup_code(data.path(), "setup-link.txt") });
    let answer = guesser.ask("POST", "/api/v1/setup/check", Some(code)).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);

    instance.set_up(data.path()).await;
    for (address, uri, code) in [
        ("192.168.1.67", "/api/v1/invite/check", "invite_link_dead"),
        ("192.168.1.68", "/api/v1/reset/check", "reset_link_dead"),
    ] {
        let mut guesser = stranger(&instance, address);
        ten_are_wrong_and_then_waits(&mut guesser, uri, (410, code), link).await;
        assert!(
            tries(&mut guesser, "Somebody", WRONG, None)
                .await
                .is_slowed()
        );
    }
    let with_password = |nth| json!({ "code": format!("made-up-{nth}"), "password": "seven slow barges", "authenticator_code": "000000" });
    for (address, uri, code) in [
        ("192.168.1.69", "/api/v1/invite", "invite_link_dead"),
        ("192.168.1.70", "/api/v1/reset", "reset_link_dead"),
        ("192.168.1.71", "/api/v1/reset/prove", "reset_link_dead"),
    ] {
        let mut guesser = stranger(&instance, address);
        ten_are_wrong_and_then_waits(&mut guesser, uri, (410, code), with_password).await;
    }
    instance.stop().await;
}

/// The same dead link, opened over and over, is one guess.
#[tokio::test]
async fn an_old_link_opened_again_is_one_guess() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    let mut visitor = stranger(&instance, "192.168.1.66");
    for _ in 0..20 {
        let old = json!({ "code": "an-old-link" });
        let answer = visitor.ask("POST", "/api/v1/invite/check", Some(old)).await;
        assert_eq!(answer.status(), StatusCode::GONE);
    }
    assert_eq!(tries(&mut visitor, "Somebody", WRONG, None).await.0, 401);
    instance.stop().await;
}

#[tokio::test]
async fn a_reset_link_takes_ten_wrong_codes_and_then_one_every_30_seconds() {
    let data = data_folder();
    let (instance, mut admin) = begun(&data, &stopped_clock()).await;
    let (id, _) = joined(&instance, &mut admin, "tomas").await;
    let proof = json!({ "proof": instance.next_code() });
    let (_, link) = managing::answered(&mut admin, &reset_link(&id), proof).await;
    let given = |digits: &str| json!({ "code": link["code"], "authenticator_code": digits });
    let mut thief = stranger(&instance, OUTSIDE[0]);
    let refused = (401, "wrong_authenticator_code");
    let uri = "/api/v1/reset/prove";
    ten_are_wrong_and_then_waits(&mut thief, uri, refused, |_| given("000000")).await;
    // From wherever: it is the link that waits.
    let mut thief = stranger(&instance, OUTSIDE[1]);
    let answer = thief.ask("POST", uri, Some(given("000000"))).await;
    assert!(answered(answer).await.is_slowed());
    instance.advance(30 * SECOND);
    let shown = code_shown(SECOND_KEY, instance.now());
    let answer = thief.ask("POST", uri, Some(given(&shown))).await;
    assert_eq!(answer.status(), StatusCode::OK);
    instance.stop().await;
}

/// Ask `/mcp` something with `key`.
async fn agent_asks(app: &Router, key: &str) -> Response {
    let mut request = post_json(
        "/mcp",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    );
    let bearer = format!("Bearer {key}").parse().expect("header");
    request.headers_mut().insert("authorization", bearer);
    send(app, request).await
}

#[tokio::test]
async fn wrong_agent_keys_are_counted_and_a_right_one_never_waits() {
    let here = shared().await;
    let (admin_key, instance) = {
        let mut admin = here.admin;
        let asked = asked("Laptop", "read");
        let (_, key) = make_at(&mut admin, &here.instance, FIRST_KEY, KEYS, asked).await;
        (key, here.instance)
    };
    let app = instance.app_from("192.168.1.66:50001".parse().expect("address"));
    // An agent whose key was cancelled goes on asking. That is one guess.
    for _ in 0..30 {
        assert_eq!(agent_asks(&app, "cancelled").await.status(), 401);
    }
    for nth in 0..9 {
        let answer = agent_asks(&app, &format!("made-up-{nth}")).await;
        assert_eq!(answer.status(), 401, "{nth}");
    }
    let slowed = agent_asks(&app, "one more").await;
    assert_eq!(slowed.status(), 429);
    assert_eq!(slowed.headers()["retry-after"], "30");
    assert!(body(slowed).await["error"]["message"].is_string());
    assert_ne!(agent_asks(&app, &admin_key).await.status(), 429);
    assert_ne!(agent_asks(&app, &admin_key).await.status(), 401);
    assert_eq!(agent_asks(&app, "cancelled").await.status(), 401);

    // A key at the web routes that take one is the same guess.
    let picture = format!("/api/v1/vaults/{NONE}/assets/scan.png");
    let mut asked = Request::get(&picture).header("host", "localhost");
    asked = asked.header("authorization", "Bearer another");
    let answer = send(&app, asked.body(Body::empty()).expect("request")).await;
    assert!(answered(answer).await.is_slowed());
    let mut person = stranger(&instance, "192.168.1.66");
    assert!(
        tries(&mut person, "Somebody", WRONG, None)
            .await
            .is_slowed()
    );
    instance.stop().await;
}

/// Hatchdoor cannot tell visitors apart when the proxy does not say who they
/// are, and then one of them could keep everybody waiting.
#[tokio::test]
async fn a_browser_used_before_waits_for_its_own_guesses_only() {
    let data = data_folder();
    let (instance, mut laptop) = begun(&data, &stopped_clock()).await;
    let mut guesser = stranger(&instance, "192.168.1.20");
    for _ in 0..10 {
        tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    }
    assert!(
        tries(&mut guesser, FIRST_ADMIN, WRONG, None)
            .await
            .is_slowed()
    );
    for nth in 0..11 {
        let answer = tries(&mut laptop, FIRST_ADMIN, WRONG, None).await;
        assert_eq!(answer.is_slowed(), nth == 10, "{nth} {answer:?}");
    }
    // It is only known to the person who used it.
    assert!(tries(&mut laptop, "Else", WRONG, None).await.is_slowed());
    instance.stop().await;
}

/// Sent together, they get no further than one after the other.
#[tokio::test]
async fn a_burst_of_guesses_is_no_way_around_the_wait() {
    let data = data_folder();
    let (instance, _) = begun(&data, &stopped_clock()).await;
    let app = instance.app_from("192.168.1.66:50001".parse().expect("address"));
    let all = (0..40).map(|_| {
        let sent = json!({ "sign_in_name": FIRST_ADMIN, "password": WRONG });
        let app = app.clone();
        tokio::spawn(async move { send(&app, post_json("/api/v1/sign-in", sent)).await })
    });
    let mut looked_at = 0;
    for answer in all.collect::<Vec<_>>() {
        let status = answer.await.expect("answer").status();
        looked_at += usize::from(status == StatusCode::UNAUTHORIZED);
    }
    assert_eq!(looked_at, 10);
    instance.stop().await;
}

/// The lines of the log that a tool such as fail2ban reads, from the word the
/// format starts with.
fn security_lines(logs: &CapturedLogs) -> Vec<String> {
    let lines = logs.lines();
    let told = lines.iter().filter_map(|line| {
        let (before, line) = line.split_once("Security: ")?;
        let in_front = before.split_once("  WARN ").expect("a warning").1;
        assert!(["", "request: "].contains(&in_front), "{before:?}");
        Some(line.to_string())
    });
    told.collect()
}

#[tokio::test]
async fn each_refusal_is_one_log_line_in_the_promised_format() {
    let here = shared().await;
    let instance = here.instance;
    let logs = CapturedLogs::default();
    let guard = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));
    let mut guesser = stranger(&instance, "192.168.1.66");
    tries(&mut guesser, FIRST_ADMIN, "typed-secret", None).await;
    tries(&mut guesser, "typed-name", WRONG, None).await;
    tries(&mut guesser, FIRST_ADMIN, FIRST_PASSWORD, Some("000000")).await;
    let link = json!({ "code": "typed-link" });
    guesser
        .ask("POST", "/api/v1/invite/check", Some(link))
        .await;
    let app = instance.app_from("[::ffff:192.168.1.66]:50001".parse().expect("address"));
    agent_asks(&app, "typed-key").await;
    let told = security_lines(&logs);
    let lines = |event: &str| format!("event={event} address=192.168.1.66");
    assert_eq!(
        told,
        [
            "wrong_password",
            "wrong_password",
            "wrong_code",
            "wrong_link",
            "wrong_agent_key"
        ]
        .map(lines)
    );

    for _ in 0..5 {
        tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    }
    tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    let told = security_lines(&logs);
    assert_eq!(told.len(), 11, "{told:#?}");
    assert_eq!(told[10], lines("too_many_tries"));

    let app = instance.app_from("[2001:db8::7]:50001".parse().expect("address"));
    // An address nobody can make up a line with.
    let made_up = "/api/v1/vaults?Security:%20event=wrong_password%20address=192.168.1.1";
    assert_eq!(get(&app, made_up, None).await.status(), 403);
    let told = security_lines(&logs);
    assert_eq!(told[11..], ["event=plain_http_refused address=2001:db8::7"]);
    drop(guard);

    let logged = logs.lines().join("\n");
    for typed in ["typed-secret", "typed-name", "typed-link", "typed-key"] {
        assert!(!logged.contains(typed), "{typed}");
    }
    instance.stop().await;
}

#[tokio::test]
async fn the_counts_are_kept_by_day_for_30_days_without_a_typed_name() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let id = own_id(&mut laptop).await;
    let mut guesser = stranger(&instance, "192.168.1.66");
    tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    tries(&mut guesser, "typed-name", WRONG, None).await;
    tries(&mut guesser, FIRST_ADMIN, FIRST_PASSWORD, Some("000000")).await;
    let outside = instance.app_from("203.0.113.9:50001".parse().expect("address"));
    assert_eq!(get(&outside, GUARDED, None).await.status(), 403);
    instance.stop().await;

    let kept = || {
        let file = std::fs::read(state_file(&data, "instance.json")).expect("state file");
        let file: Value = serde_json::from_slice(&file).expect("json");
        file["wrong_guesses"].clone()
    };
    let first = json!({
        "passwords": 2, "codes": 1, "agent_keys": 0, "links": 0, "slowed": 0,
        "plain_http": 1, "people": { id: 2 }, "nobody": 1,
    });
    assert_eq!(kept(), json!({ "2027-01-15": first }));
    for (file, contents) in contents_under(data.path()) {
        assert!(!holds(&contents, "typed-name"), "{}", file.display());
    }

    // One that starts before its computer knows the time forgets nothing.
    start(&data, &Clock::stopped_at(std::time::SystemTime::UNIX_EPOCH))
        .await
        .stop()
        .await;
    assert!(kept().get("2027-01-15").is_some(), "{}", kept());

    // A quiet instance forgets them too.
    for (days, left) in [(29, true), (1, false)] {
        clock.advance(days * DAY);
        start(&data, &clock).await.stop().await;
        assert_eq!(kept().get("2027-01-15").is_some(), left, "{}", kept());
    }
    instance_forgets_the_future(&data).await;
}

/// Without a restart and without another wrong guess.
#[tokio::test]
async fn a_right_sign_in_after_30_days_makes_the_old_counts_go() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, _) = begun(&data, &clock).await;
    let mut guesser = stranger(&instance, "192.168.1.66");
    tries(&mut guesser, FIRST_ADMIN, WRONG, None).await;
    let is_kept = || {
        let file = std::fs::read_to_string(state_file(&data, "instance.json"));
        file.expect("state file").contains("\"2027-01-15\"")
    };
    let becomes = async |kept: bool| {
        for _ in 0..500 {
            if is_kept() == kept {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        false
    };
    assert!(becomes(true).await);
    clock.advance(30 * DAY);
    let code = instance.next_code();
    let mut phone = stranger(&instance, "192.168.1.67");
    let right = tries(&mut phone, FIRST_ADMIN, FIRST_PASSWORD, Some(&code)).await;
    assert_eq!(right.0, 200, "{right:?}");
    assert!(becomes(false).await);
    instance.stop().await;
}

/// The clock was a year ahead for a while. Neither the wait nor the days from
/// then stay.
async fn instance_forgets_the_future(data: &TempDir) {
    let ahead = stopped_clock();
    ahead.advance(400 * DAY);
    let instance = start(data, &ahead).await;
    let mut guesser = stranger(&instance, "192.168.1.66");
    tries(&mut guesser, "Somebody", WRONG, None).await;
    instance.stop().await;
    let instance = start(data, &stopped_clock()).await;
    let mut guesser = stranger(&instance, "192.168.1.66");
    tries(&mut guesser, "Somebody", WRONG, None).await;
    instance.stop().await;
    let file = std::fs::read_to_string(state_file(data, "instance.json")).expect("state file");
    assert!(!file.contains("\"2028-"), "{file}");
}
