//! A person's own page, through the assembled router with the moment set by
//! the test.

use super::*;
use crate::people::code_shown;

const MINUTE: Duration = Duration::from_secs(60);
pub(super) const NEW_PASSWORD: &str = "four green herons";
/// The key in the app on the new phone.
pub(super) const SECOND_KEY: &str = "MFRGGZDFMZTWQ2LKMFRGGZDFMZTWQ2LK";

pub(super) const FIREFOX: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0";
pub(super) const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like \
                      Gecko) Chrome/143.0.0.0 Safari/537.36";

/// One browser: what it calls itself, where it is, and the cookies it holds.
pub(super) struct Browser {
    app: Router,
    user_agent: &'static str,
    pub(super) headers: Vec<(&'static str, &'static str)>,
    pub(super) cookies: Vec<(String, String)>,
}

impl Browser {
    /// From outside it comes over HTTPS, through [`PROXY`].
    pub(super) fn at(
        instance: &TestInstance,
        address: &'static str,
        user_agent: &'static str,
    ) -> Self {
        let at = address.trim_matches(['[', ']']).parse().expect("address");
        let (connection, headers) = if crate::arrival::is_home(at) {
            (address, Vec::new())
        } else {
            let headers = [("x-forwarded-for", address), ("x-forwarded-proto", "https")];
            (PROXY, headers.to_vec())
        };
        Self {
            app: instance.app_from(format!("{connection}:50001").parse().expect("address")),
            user_agent,
            headers,
            cookies: Vec::new(),
        }
    }

    pub(super) async fn ask(&mut self, method: &str, uri: &str, sent: Option<Value>) -> Response {
        let sent = sent.map(|sent| ("application/json".to_string(), sent.to_string()));
        self.send(method, uri, sent).await
    }

    /// The codes in its cookies, as a door reads them.
    pub(super) fn codes(&self) -> Vec<&str> {
        let values = self.cookies.iter().map(|(_, value)| value.as_str());
        values.collect()
    }

    /// Upload a small file, as the form of the web app does.
    pub(super) async fn attach(&mut self, uri: &str, name: &str) -> Response {
        let form = format!(
            "--form\r\nContent-Disposition: form-data; name=\"target_relative_path\"\r\n\r\n\
             {name}\r\n--form\r\nContent-Disposition: form-data; name=\"file\"; \
             filename=\"{name}\"\r\n\r\nbytes\r\n--form--\r\n"
        );
        let kind = "multipart/form-data; boundary=form".to_string();
        self.send("POST", uri, Some((kind, form))).await
    }

    /// Go on with the same cookies on the instance started after this one.
    pub(super) fn moves_to(&mut self, instance: &TestInstance) {
        self.app = Self::at(instance, "192.168.1.20", FIREFOX).app;
    }

    async fn send(&mut self, method: &str, uri: &str, sent: Option<(String, String)>) -> Response {
        let cookies: Vec<String> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost")
            .header("user-agent", self.user_agent)
            .header("cookie", cookies.join("; "));
        for (name, value) in &self.headers {
            request = request.header(*name, *value);
        }
        let request = match sent {
            Some((kind, sent)) => request.header("content-type", kind).body(Body::from(sent)),
            None => request.body(Body::empty()),
        };
        let response = send(&self.app, request.expect("request")).await;
        for set in response.headers().get_all("set-cookie") {
            let set = set.to_str().expect("cookie");
            assert!(set.contains("; HttpOnly; SameSite=Lax"), "{set}");
            let (name, value) = set
                .split(';')
                .next()
                .and_then(|cookie| cookie.split_once('='))
                .expect("name and value");
            self.cookies.retain(|(kept, _)| kept != name);
            if !value.is_empty() {
                self.cookies.push((name.to_string(), value.to_string()));
            }
        }
        response
    }

    /// Sign in, 30 seconds from now, with the code of the app holding `key`.
    async fn sign_in_with(&mut self, instance: &TestInstance, password: &str, key: &str) {
        instance.next_code();
        let answer = self
            .ask(
                "POST",
                "/api/v1/sign-in",
                Some(json!({
                    "sign_in_name": FIRST_ADMIN,
                    "password": password,
                    "authenticator_code": code_shown(key, instance.now()),
                    "keep_signed_in": true,
                })),
            )
            .await;
        assert_eq!(answer.status(), StatusCode::OK);
    }

    pub(super) async fn sign_in(&mut self, instance: &TestInstance) {
        self.sign_in_with(instance, FIRST_PASSWORD, FIRST_KEY).await;
    }

    pub(super) async fn page(&mut self) -> Value {
        let page = self.ask("GET", "/api/v1/me", None).await;
        assert_eq!(page.status(), StatusCode::OK);
        assert_eq!(page.headers()["cache-control"], "no-store");
        body(page).await
    }

    pub(super) async fn is_in(&mut self) -> bool {
        self.ask("GET", GUARDED, None).await.status() == StatusCode::OK
    }

    /// Ask for a change. Its status, and the code of a refusal.
    pub(super) async fn change(
        &mut self,
        method: &str,
        uri: &str,
        sent: Value,
    ) -> (StatusCode, String) {
        let answer = self.ask(method, uri, Some(sent)).await;
        let status = answer.status();
        if status == StatusCode::NO_CONTENT {
            return (status, String::new());
        }
        assert!(
            status == StatusCode::UNAUTHORIZED
                || !answer.headers().contains_key("x-hatchdoor-auth"),
            "a refusal must not bring up the sign-in page"
        );
        let code = body(answer).await["code"]
            .as_str()
            .expect("code")
            .to_string();
        (status, code)
    }

    pub(super) async fn prove(&mut self, instance: &TestInstance) {
        let proof = json!({ "proof": instance.next_code() });
        let given = self.change("POST", "/api/v1/me/proof", proof).await;
        assert_eq!(given.0, StatusCode::NO_CONTENT, "{given:?}");
    }

    /// What the dialog would tell this browser.
    pub(super) async fn news(&mut self) -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        self.page().await["notices"]
            .as_array()
            .expect("notices")
            .iter()
            .map(|notice| (text(&notice["what"]), text(&notice["device"])))
            .collect()
    }
}

/// An instance with its first admin signed in on a computer at home.
pub(super) async fn begun(data: &TempDir, clock: &Clock) -> (TestInstance, Browser) {
    let instance = start(data, clock).await;
    let mut laptop = Browser::at(&instance, "192.168.1.20", FIREFOX);
    let answer = laptop
        .ask(
            "POST",
            "/api/v1/setup",
            Some(json!({
                "code": setup_code(data.path(), "setup-link.txt"),
                "sign_in_name": FIRST_ADMIN,
                "password": FIRST_PASSWORD,
                "authenticator_key": FIRST_KEY,
                "authenticator_code": instance.code(),
            })),
        )
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    (instance, laptop)
}

pub(super) fn said(what: &str, device: &str) -> (String, String) {
    (what.to_string(), device.to_string())
}

pub(super) fn refused(status: StatusCode, code: &str) -> (StatusCode, String) {
    (status, code.to_string())
}

pub(super) fn made() -> (StatusCode, String) {
    refused(StatusCode::NO_CONTENT, "")
}

#[tokio::test]
async fn the_page_lists_each_device_and_ending_one_signs_it_out() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    clock.advance(HOUR);
    let mut desktop = Browser::at(&instance, "203.0.113.40", CHROME);
    desktop.sign_in(&instance).await;
    let mut script = Browser::at(&instance, "172.18.0.2", "curl/8.5.0");
    script.headers.push(("x-forwarded-for", "203.0.113.9"));
    script.sign_in(&instance).await;
    clock.advance(10 * MINUTE);

    let page = laptop.page().await;
    assert_eq!(page["sign_in_name"], FIRST_ADMIN);
    assert_eq!(page["admin"], true);
    assert_eq!(page["other_admins"], json!([]));
    assert_eq!(page["password"], json!({"changed_at": null}));
    assert_eq!(
        page["authenticator"],
        json!({"added_at": "2027-01-15T08:00:00Z"})
    );
    assert_eq!(page["proved_until"], Value::Null);
    let mut devices = page["sign_ins"].as_array().expect("devices").clone();
    let ids: Vec<Value> = devices
        .iter_mut()
        .map(|device| {
            device
                .as_object_mut()
                .expect("device")
                .remove("id")
                .expect("id")
        })
        .collect();
    assert_eq!(
        devices,
        [
            json!({
                "this_device": true,
                "device": "Firefox on Linux",
                "address": "192.168.1.20",
                "place": "home",
                "way_in": "password",
                "signed_in_at": "2027-01-15T08:00:00Z",
                "last_used_at": "2027-01-15T09:11:00Z",
                "kept": false,
                "ends_at": "2027-02-14T08:00:00Z",
            }),
            json!({
                "this_device": false,
                "device": "curl",
                "address": "172.18.0.2",
                "place": "proxy",
                "way_in": "password",
                "signed_in_at": "2027-01-15T09:01:00Z",
                "last_used_at": "2027-01-15T09:01:00Z",
                "kept": true,
                "ends_at": "2027-02-14T09:01:00Z",
            }),
            json!({
                "this_device": false,
                "device": "Chrome on Windows",
                "address": "203.0.113.40",
                "place": "outside",
                "way_in": "password",
                "signed_in_at": "2027-01-15T09:00:30Z",
                "last_used_at": "2027-01-15T09:00:30Z",
                "kept": true,
                "ends_at": "2027-02-14T09:00:30Z",
            }),
        ]
    );

    laptop.prove(&instance).await;
    // The one in use has "Sign out", which is no entry in the record.
    assert_eq!(
        laptop
            .change("POST", "/api/v1/me/sign-ins/end", json!({ "id": ids[0] }))
            .await,
        refused(StatusCode::NOT_FOUND, "sign_in_not_found")
    );
    let end = json!({ "id": ids[2] });
    let ended = laptop
        .change("POST", "/api/v1/me/sign-ins/end", end.clone())
        .await;
    assert_eq!(ended, made());
    assert!(!desktop.is_in().await);
    assert!(script.is_in().await && laptop.is_in().await);
    assert_eq!(
        laptop.change("POST", "/api/v1/me/sign-ins/end", end).await,
        refused(StatusCode::NOT_FOUND, "sign_in_not_found")
    );
    instance.stop().await;

    let record = activity(&data);
    let last = record.last().expect("entry");
    assert_eq!(last["action"], "sign_ins_ended");
    assert_eq!(last["address"], "192.168.1.20");
    assert_eq!(
        last["signed_out"],
        json!([{"address": "203.0.113.40", "device": CHROME}])
    );
    let entries = |action: &str| {
        record
            .iter()
            .filter(|entry| entry["action"] == action)
            .count()
    };
    assert_eq!(entries("sign_ins_ended"), 1, "none for the one already out");
}

#[tokio::test]
async fn signing_out_everywhere_else_keeps_this_device_only() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    desktop.sign_in(&instance).await;
    let mut phone = Browser::at(&instance, "192.168.1.22", CHROME);
    phone.sign_in(&instance).await;

    let everywhere = json!({ "proof": instance.next_code() });
    let uri = "/api/v1/me/sign-ins/end-others";
    assert_eq!(laptop.change("POST", uri, everywhere).await, made());
    assert!(!desktop.is_in().await && !phone.is_in().await);
    assert!(laptop.is_in().await);
    assert_eq!(
        laptop.page().await["sign_ins"].as_array().map(Vec::len),
        Some(1)
    );
    // Nobody is left, so nothing happens and nothing is recorded.
    assert_eq!(laptop.change("POST", uri, json!({})).await, made());
    instance.stop().await;
    let record = activity(&data);
    assert_eq!(record.len(), 4, "{record:#?}");
    assert_eq!(record[3]["action"], "sign_ins_ended");
    assert_eq!(record[3]["signed_out"].as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn a_new_password_replaces_the_old_and_signs_the_others_out() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    desktop.sign_in(&instance).await;
    let uri = "/api/v1/me/password";
    let change =
        |current: &str, new: &str| json!({"current_password": current, "new_password": new});

    // A wrong guess at the current one is told only to someone who proved.
    assert_eq!(
        laptop
            .change("PUT", uri, change("a guess", NEW_PASSWORD))
            .await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    let mut proved = change("a guess", NEW_PASSWORD);
    proved["proof"] = json!(instance.next_code());
    assert_eq!(
        laptop.change("PUT", uri, proved).await,
        refused(StatusCode::FORBIDDEN, "wrong_current_password")
    );
    // The proof stands although that change was refused.
    for unusable in ["short", "password123", FIRST_PASSWORD] {
        assert_eq!(
            laptop
                .change("PUT", uri, change(FIRST_PASSWORD, unusable))
                .await,
            refused(StatusCode::UNPROCESSABLE_ENTITY, "unusable"),
            "{unusable}"
        );
    }
    assert!(desktop.is_in().await);
    let kept = change(FIRST_PASSWORD, NEW_PASSWORD);
    assert_eq!(laptop.change("PUT", uri, kept).await, made());
    assert!(!desktop.is_in().await);
    assert!(laptop.is_in().await);
    let changed_at = laptop.page().await["password"]["changed_at"].clone();
    assert_eq!(changed_at, "2027-01-15T08:01:00Z");
    let old = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await;
    assert_eq!(old.status(), StatusCode::UNAUTHORIZED);
    desktop
        .sign_in_with(&instance, NEW_PASSWORD, FIRST_KEY)
        .await;

    // Unticked, the others stay.
    let mut back = change(NEW_PASSWORD, FIRST_PASSWORD);
    back["sign_out_others"] = json!(false);
    assert_eq!(laptop.change("PUT", uri, back).await, made());
    assert!(desktop.is_in().await);
    instance.stop().await;

    let record = activity(&data);
    let changes: Vec<&Value> = record
        .iter()
        .filter(|entry| entry["action"] == "password_changed")
        .collect();
    assert_eq!(changes.len(), 2);
    assert_eq!(
        changes[0]["signed_out"],
        json!([{"address": "192.168.1.21", "device": CHROME}])
    );
    assert!(changes[1].get("signed_out").is_none());
    for (path, contents) in contents_under(data.path()) {
        assert!(!holds(&contents, NEW_PASSWORD), "{}", path.display());
    }
}

#[tokio::test]
async fn the_codes_move_to_a_new_phone() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    desktop.sign_in(&instance).await;
    clock.advance(DAY / 2);

    let offer = "/api/v1/me/authenticator/new-key";
    let offered = body(laptop.ask("POST", offer, None).await).await;
    let again = body(laptop.ask("POST", offer, None).await).await;
    assert_ne!(offered["key"], again["key"]);
    assert!(
        offered["address"]
            .as_str()
            .expect("address")
            .starts_with("otpauth://")
    );
    assert!(offered["scan"].as_array().expect("scan").len() > 20);

    let uri = "/api/v1/me/authenticator";
    let new_phone = |clock: &Clock| {
        json!({
            "authenticator_key": SECOND_KEY,
            "authenticator_code": code_shown(SECOND_KEY, clock.now()),
        })
    };
    assert_eq!(
        laptop.change("PUT", uri, new_phone(&clock)).await,
        refused(StatusCode::FORBIDDEN, "proof_needed")
    );
    laptop.prove(&instance).await;
    let mut wrong = new_phone(&clock);
    wrong["authenticator_code"] = json!(instance.code());
    assert_eq!(
        laptop.change("PUT", uri, wrong).await,
        refused(StatusCode::UNPROCESSABLE_ENTITY, "wrong_authenticator_code")
    );
    assert!(desktop.is_in().await, "nothing happened yet");
    assert_eq!(laptop.change("PUT", uri, new_phone(&clock)).await, made());
    assert!(!desktop.is_in().await);
    assert!(laptop.is_in().await);
    assert_eq!(
        laptop.page().await["authenticator"]["added_at"],
        "2027-01-15T20:01:00Z"
    );

    let old_phone = sign_in(&instance, FIRST_ADMIN, FIRST_PASSWORD, false).await;
    assert_eq!(body(old_phone).await["code"], "wrong_authenticator_code");
    desktop
        .sign_in_with(&instance, FIRST_PASSWORD, SECOND_KEY)
        .await;
    instance.stop().await;
    let record = activity(&data);
    assert_eq!(
        record[2]["signed_out"],
        json!([{"address": "192.168.1.21", "device": CHROME}])
    );
    let actions: Vec<Value> = record.iter().map(|each| each["action"].clone()).collect();
    assert_eq!(
        actions,
        [
            "setup_finished",
            "signed_in",
            "authenticator_replaced",
            "signed_in"
        ]
    );
}

/// ADR-58 decision 6, for every change on the list that is built.
#[tokio::test]
async fn each_sensitive_change_needs_proof_once_in_fifteen_minutes() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    desktop.sign_in(&instance).await;
    let desktop_id = desktop.page().await["sign_ins"][0]["id"].clone();
    // Each is one that the proof alone holds up, so that its own refusal
    // tells that the proof was taken.
    let changes = || {
        [
            (
                "PUT",
                "/api/v1/me/password",
                json!({"current_password": "wrong", "new_password": NEW_PASSWORD}),
                refused(StatusCode::FORBIDDEN, "wrong_current_password"),
            ),
            (
                "PUT",
                "/api/v1/me/authenticator",
                json!({"authenticator_key": SECOND_KEY, "authenticator_code": "1"}),
                refused(StatusCode::UNPROCESSABLE_ENTITY, "wrong_authenticator_code"),
            ),
            (
                "POST",
                "/api/v1/me/sign-ins/end",
                json!({"id": "nobody's"}),
                refused(StatusCode::NOT_FOUND, "sign_in_not_found"),
            ),
        ]
    };
    for (method, uri, sent, without) in changes() {
        let needed = refused(StatusCode::FORBIDDEN, "proof_needed");
        assert_eq!(
            laptop.change(method, uri, sent.clone()).await,
            needed,
            "{uri}"
        );
        for (proof, wrong) in [("12345", "not six"), ("000000", "a guess")] {
            let mut sent = sent.clone();
            sent["proof"] = json!(proof);
            assert_eq!(
                laptop.change(method, uri, sent).await,
                refused(StatusCode::FORBIDDEN, "wrong_proof"),
                "{uri}, {wrong}"
            );
        }
        let mut sent = sent.clone();
        sent["proof"] = json!(instance.next_code());
        assert_eq!(
            laptop.change(method, uri, sent.clone()).await,
            without,
            "{uri}"
        );
        // The next one asks nothing, until the 15 minutes are over.
        for (method, uri, sent, without) in changes() {
            assert_eq!(laptop.change(method, uri, sent).await, without, "{uri}");
        }
        clock.advance(15 * MINUTE - Duration::from_secs(1));
        assert_eq!(
            laptop.change(method, uri, sent.clone()).await,
            without,
            "{uri}"
        );
        // It counts on the device it was given on.
        let other = desktop
            .change("POST", "/api/v1/me/sign-ins/end-others", json!({}))
            .await;
        assert_eq!(other, needed);
        clock.advance(Duration::from_secs(1));
        sent["proof"] = Value::Null;
        assert_eq!(laptop.change(method, uri, sent).await, needed, "{uri}");
    }

    // A code that signed somebody in, or proved something, counts once.
    laptop.prove(&instance).await;
    let used = json!({ "proof": instance.code() });
    assert_eq!(
        desktop.change("POST", "/api/v1/me/proof", used).await,
        refused(StatusCode::FORBIDDEN, "wrong_proof")
    );
    // One sent while the last proof still counts stays good for another use.
    let spare = instance.next_code();
    let end = json!({"id": desktop_id, "proof": spare});
    assert_eq!(
        laptop.change("POST", "/api/v1/me/sign-ins/end", end).await,
        made()
    );
    let sign_in = json!({
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_code": spare,
    });
    let again = desktop.ask("POST", "/api/v1/sign-in", Some(sign_in)).await;
    assert_eq!(again.status(), StatusCode::OK);
    // Nothing here changed how the person gets in.
    let page = laptop.page().await;
    assert_eq!(page["password"]["changed_at"], Value::Null);
    instance.stop().await;
}

/// Set back, a clock must not stretch a proof.
#[tokio::test]
async fn a_proof_ends_and_says_until_when_it_counts() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    laptop.prove(&instance).await;
    assert_eq!(laptop.page().await["proved_until"], "2027-01-15T08:15:30Z");
    instance.stop().await;
    // It is on file, so a restart asks for no second one.
    let instance = start(&data, &clock).await;
    laptop.app = instance.app_from("192.168.1.20:50001".parse().expect("address"));
    assert_eq!(laptop.page().await["proved_until"], "2027-01-15T08:15:30Z");
    instance.stop().await;
    let earlier = stopped_clock();
    let instance = start(&data, &earlier).await;
    laptop.app = instance.app_from("192.168.1.20:50001".parse().expect("address"));
    assert_eq!(laptop.page().await["proved_until"], Value::Null);
    instance.stop().await;
}

#[tokio::test]
async fn each_kind_of_change_is_told_once_and_not_to_who_made_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    assert_eq!(
        laptop.news().await,
        [],
        "nobody is told of their first device"
    );

    // A device signs in for the first time.
    let mut desktop = Browser::at(&instance, "203.0.113.40", CHROME);
    desktop.sign_in(&instance).await;
    assert_eq!(desktop.news().await, [], "it may be the one to worry about");
    let page = laptop.page().await;
    let mut notice = page["notices"][0].clone();
    let fields = notice.as_object_mut().expect("notice");
    let id = fields.remove("id").expect("id");
    assert!(fields.remove("device_id").is_some());
    assert_eq!(
        notice,
        json!({
            "what": "new_device",
            "at": "2027-01-15T08:00:30Z",
            "by": null,
            "device": "Chrome on Windows",
            "address": "203.0.113.40",
            "place": "outside",
        })
    );
    // It cannot take back what the others are told about it.
    let settle = "/api/v1/me/notices/settle";
    let read = json!({ "ids": [id] });
    assert_eq!(desktop.change("POST", settle, read.clone()).await, made());
    let first = said("new_device", "Chrome on Windows");
    assert_eq!(laptop.news().await, [first]);
    assert_eq!(laptop.change("POST", settle, read).await, made());
    assert_eq!(laptop.news().await, []);

    // Signing out and in again on a device that was here before is no news.
    let out = desktop.ask("POST", "/api/v1/sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    desktop.sign_in(&instance).await;
    assert_eq!(laptop.news().await, []);

    // The password, then the code.
    let password = json!({
        "current_password": FIRST_PASSWORD,
        "new_password": NEW_PASSWORD,
        "sign_out_others": false,
        "proof": instance.next_code(),
    });
    assert_eq!(
        desktop.change("PUT", "/api/v1/me/password", password).await,
        made()
    );
    let code = json!({
        "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, clock.now()),
        "sign_out_others": false,
    });
    assert_eq!(
        desktop
            .change("PUT", "/api/v1/me/authenticator", code)
            .await,
        made()
    );
    assert_eq!(desktop.news().await, []);
    let both = [
        said("password_changed", "Chrome on Windows"),
        said("authenticator_replaced", "Chrome on Windows"),
    ];
    assert_eq!(laptop.news().await, both);
    // Only what was read is settled: the second one waits.
    let ids = json!({ "ids": [laptop.page().await["notices"][0]["id"]] });
    assert_eq!(laptop.change("POST", settle, ids).await, made());
    assert_eq!(laptop.news().await, both[1..]);
    // It outlives the sign-in it was made for, and a restart.
    let out = laptop.ask("POST", "/api/v1/sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    instance.stop().await;
    let instance = start(&data, &clock).await;
    laptop.app = instance.app_from("192.168.1.20:50001".parse().expect("address"));
    laptop
        .sign_in_with(&instance, NEW_PASSWORD, SECOND_KEY)
        .await;
    assert_eq!(laptop.news().await, both[1..]);
    instance.stop().await;
}

/// Press "That was me" for everything this browser is told.
async fn answer_all(browser: &mut Browser) {
    settle_all(browser, true).await;
}

/// Settle everything this browser is told, as the person's own doing or not.
async fn settle_all(browser: &mut Browser, mine: bool) {
    let notices = browser.page().await["notices"].clone();
    let ids: Vec<Value> = notices
        .as_array()
        .expect("notices")
        .iter()
        .map(|notice| notice["id"].clone())
        .collect();
    let settled = browser
        .change(
            "POST",
            "/api/v1/me/notices/settle",
            json!({ "ids": ids, "mine": mine }),
        )
        .await;
    assert_eq!(settled, made());
}

/// Whoever just got in answers for their own browser only: with a second one
/// they could otherwise clear every notice about the first.
#[tokio::test]
async fn a_device_nobody_vouched_for_does_not_answer_for_the_others() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut first = Browser::at(&instance, "203.0.113.40", CHROME);
    first.sign_in(&instance).await;
    let mut second = Browser::at(&instance, "203.0.113.41", "curl/8.5.0");
    second.sign_in(&instance).await;

    let about = [
        said("new_device", "Chrome on Windows"),
        said("new_device", "curl"),
    ];
    assert_eq!(second.news().await, about[..1]);
    assert_eq!(first.news().await, about[1..]);
    answer_all(&mut second).await;
    answer_all(&mut first).await;
    assert_eq!(second.news().await, [], "it is not asked again itself");
    assert_eq!(first.news().await, []);
    assert_eq!(laptop.news().await, about);

    // The laptop answers for all, and says that both are the person's own.
    answer_all(&mut laptop).await;
    let mut third = Browser::at(&instance, "203.0.113.42", "curl/8.5.0");
    third.sign_in(&instance).await;
    assert_eq!(first.news().await, about[1..]);
    assert_eq!(laptop.news().await, about[1..]);
    answer_all(&mut first).await;
    assert_eq!(laptop.news().await, []);
    instance.stop().await;
}

/// "That wasn't me" settles the notice too, and makes no friend of the device.
#[tokio::test]
async fn a_device_the_person_disowned_does_not_answer_for_the_others() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut stranger = Browser::at(&instance, "203.0.113.40", CHROME);
    stranger.sign_in(&instance).await;
    settle_all(&mut laptop, false).await;
    assert_eq!(laptop.news().await, []);
    let mut second = Browser::at(&instance, "203.0.113.41", "curl/8.5.0");
    second.sign_in(&instance).await;
    answer_all(&mut stranger).await;
    assert_eq!(laptop.news().await, [said("new_device", "curl")]);
    instance.stop().await;
}

/// A browser that forgets its cookies is a new device each time. Once no other
/// device is in use, its answers hold for the next time.
#[tokio::test]
async fn an_answer_holds_when_no_other_device_can_give_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, _) = begun(&data, &clock).await;
    let new_device = said("new_device", "Chrome on Windows");
    let again = async || {
        let mut browser = Browser::at(&instance, "192.168.1.21", CHROME);
        browser.sign_in(&instance).await;
        browser
    };
    again().await;
    clock.advance(30 * DAY - HOUR);
    let mut second = again().await;
    assert_eq!(second.news().await, std::slice::from_ref(&new_device));
    answer_all(&mut second).await;
    let two = [new_device.clone(), new_device.clone()];
    assert_eq!(
        again().await.news().await,
        two,
        "the laptop can still answer"
    );

    clock.advance(HOUR);
    let mut fourth = again().await;
    assert_eq!(fourth.news().await.len(), 3);
    answer_all(&mut fourth).await;
    assert_eq!(again().await.news().await, [new_device]);
    instance.stop().await;
}

/// However many devices sign in, the newest is known, and so is one of the
/// person's own that signed in not long ago.
#[tokio::test]
async fn many_devices_leave_the_newest_ones_known() {
    for vouched_for in [false, true] {
        let data = data_folder();
        let clock = stopped_clock();
        let (instance, mut laptop) = begun(&data, &clock).await;
        let now = instance.now();
        let fill = |many: usize| {
            instance
                .people()
                .change(crate::people::Unsaved::Undone, |records| {
                    for number in 0..many {
                        let mark = format!("mark {number}");
                        records.people[0].signed_in_from(&mark, vouched_for, now);
                    }
                    assert!(records.people[0].devices.len() <= 50);
                    Ok(Vec::new())
                })
        };
        assert_eq!(fill(if vouched_for { 49 } else { 60 }), Ok(()));
        laptop.sign_in(&instance).await;
        let mut phone = Browser::at(&instance, "192.168.1.22", CHROME);
        phone.sign_in(&instance).await;
        assert_eq!(phone.news().await, [], "the laptop is no new device");
        phone.sign_in(&instance).await;
        assert_eq!(laptop.news().await.len(), 1, "nor is the phone by now");
        instance.stop().await;
    }
}

/// Someone from before codes adds an app at a sign-in, which their other
/// devices hear of too.
#[tokio::test]
async fn an_app_added_at_a_sign_in_is_told_on_the_other_devices() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mut desktop = Browser::at(&instance, "192.168.1.21", CHROME);
    desktop.sign_in(&instance).await;
    instance.stop().await;
    let path = state_file(&data, "people.json");
    let mut people: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("file")).expect("json");
    let person = people["people"][0].as_object_mut().expect("person");
    assert!(person.remove("authenticator").is_some());
    assert!(person.remove("notices").is_some());
    std::fs::write(&path, people.to_string()).expect("write");

    let instance = start(&data, &clock).await;
    let app = instance.app_from("192.168.1.21:50001".parse().expect("address"));
    desktop.app = app;
    laptop.app = instance.app_from("192.168.1.20:50001".parse().expect("address"));
    let added = json!({
        "sign_in_name": FIRST_ADMIN,
        "password": FIRST_PASSWORD,
        "authenticator_key": SECOND_KEY,
        "authenticator_code": code_shown(SECOND_KEY, instance.now()),
    });
    let answer = desktop.ask("POST", "/api/v1/sign-in", Some(added)).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(desktop.news().await, []);
    let added = said("authenticator_added", "Chrome on Windows");
    assert_eq!(laptop.news().await, [added]);
    instance.stop().await;
}

/// No route takes a way in away yet. The guard is in the one step every
/// change goes through, for the tickets that will.
#[tokio::test]
async fn nobody_loses_their_last_way_in() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let removed = instance
        .people()
        .change(crate::people::Unsaved::Undone, |records| {
            records.people[0].ways_in.clear();
            Ok(Vec::new())
        });
    assert_eq!(removed, Err(crate::people::Refused::LastWayIn));
    assert!(laptop.page().await["password"].is_object());
    laptop.sign_in(&instance).await;
    instance.stop().await;
}

/// The mark is what a device is known by, so nobody may bring their own, and
/// the state folder holds only its fingerprint.
#[tokio::test]
async fn a_device_is_known_by_a_mark_hatchdoor_gave_it() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    let mark = |browser: &Browser| {
        browser
            .cookies
            .iter()
            .find(|(name, _)| name.starts_with("hatchdoor_device_"))
            .cloned()
            .expect("a mark")
    };
    let (name, given) = mark(&laptop);
    let mut stranger = Browser::at(&instance, "192.168.1.40", CHROME);
    stranger.cookies.push((name, "made up".to_string()));
    stranger.sign_in(&instance).await;
    assert_ne!(mark(&stranger).1, "made up");
    let new_device = said("new_device", "Chrome on Windows");
    assert_eq!(laptop.news().await, [new_device]);
    let out = laptop.ask("POST", "/api/v1/sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert_eq!(mark(&laptop).1, given, "it stays when the sign-in ends");
    assert!(!laptop.is_in().await, "and opens nothing");
    laptop.sign_in(&instance).await;
    assert_eq!(mark(&laptop).1, given);
    instance.stop().await;
    for (path, contents) in contents_under(data.path()) {
        assert!(!holds(&contents, &given), "{}", path.display());
    }
}

/// Files from before devices were told apart are read as they are, and what
/// they do not say is not made up.
#[tokio::test]
async fn people_files_from_before_this_page_still_work() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    instance.stop().await;
    let strip = |file: &str, list: &str, fields: &[&str]| {
        let path = state_file(&data, file);
        let mut contents: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("file")).expect("json");
        let entry = contents[list][0].as_object_mut().expect("entry");
        for field in fields {
            assert!(entry.remove(*field).is_some(), "{field}");
        }
        if let Some(app) = entry.get_mut("authenticator") {
            app.as_object_mut().expect("app").remove("added_at");
        }
        std::fs::write(&path, contents.to_string()).expect("write");
    };
    strip("people.json", "people", &["devices"]);
    strip("sign-ins.json", "sign_ins", &["device_fingerprint"]);

    let instance = start(&data, &clock).await;
    laptop.app = instance.app_from("192.168.1.20:50001".parse().expect("address"));
    let page = laptop.page().await;
    assert_eq!(page["authenticator"], json!({"added_at": null}));
    assert_eq!(page["sign_ins"][0]["this_device"], true);
    let mut phone = Browser::at(&instance, "192.168.1.22", CHROME);
    phone.sign_in(&instance).await;
    // The first device with a mark is not the first there ever was.
    let new_device = said("new_device", "Chrome on Windows");
    assert_eq!(laptop.news().await, [new_device]);
    phone.prove(&instance).await;
    let everywhere = phone
        .change("POST", "/api/v1/me/sign-ins/end-others", json!({}))
        .await;
    assert_eq!(everywhere, made());
    assert!(!laptop.is_in().await);
    instance.stop().await;
}

/// A change waits for the sign-in it came with to be there still.
#[tokio::test]
async fn a_sign_in_that_ended_changes_nothing() {
    let data = data_folder();
    let clock = stopped_clock();
    let (instance, mut laptop) = begun(&data, &clock).await;
    laptop.prove(&instance).await;
    let people = instance.people();
    let actor = people.actor(&laptop.codes(), true).expect("signed in");
    let out = laptop.ask("POST", "/api/v1/sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    let ended = crate::people::Refused::SignInEnded;
    let given = crate::people::NewPassword {
        current: FIRST_PASSWORD.to_string(),
        new: NEW_PASSWORD.to_string(),
        sign_out_others: true,
    };
    let caller = crate::people::Caller::default;
    assert_eq!(people.own_page(&actor).expect_err("ended"), ended);
    assert_eq!(
        people.prove(&actor, Some(instance.next_code()), None).await,
        Err(ended.clone())
    );
    assert_eq!(
        people.change_password(&actor, given, caller()).await,
        Err(ended.clone())
    );
    assert_eq!(
        people.end_other_sign_ins(&actor, caller()).await,
        Err(ended.clone())
    );
    assert_eq!(
        people.settle_notices(&actor, Vec::new(), true).await,
        Err(ended)
    );
    instance.stop().await;
}
