//! A whole instance for a test: started over a state folder the test
//! prepared, with the settings, the moment and the caller's address it chose.
//!
//! The web API and `/mcp` answer on the same router, so one test can go
//! through both. Nothing here changes the process environment. The update check
//! and the usage report always fail to connect. A test keeps the rest on this
//! machine itself: a managed-Git Vault contacts its remote, and a demo or a
//! folder with a chosen built-in model starts this test program as the model
//! download, which fails.

pub(crate) use super::tests::mcp_tool_call;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::{Extension, Router};
use tower::ServiceExt;

use super::{InstanceStart, RunningInstance, StartRefused, begin_shutdown, start_instance};
use crate::clock::Clock;
use crate::embed::external::fake_server::FakeServer;
use crate::people::code_shown;

/// A clock standing still at 2027-01-15T08:00:00Z until the test advances it.
/// Pass the same one to a second start, and time goes on over the restart.
pub(crate) fn stopped_clock() -> Clock {
    Clock::stopped_at(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000))
}

/// Where a request comes from when the test does not say.
const LOCAL_CALLER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_000);

/// The first admin [`TestInstance::set_up`] makes.
pub(crate) const FIRST_ADMIN: &str = "Robin";
pub(crate) const FIRST_PASSWORD: &str = "three brown foxes";
/// The key in their authenticator app.
pub(crate) const FIRST_KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

/// A started instance. The folder it runs over is laid out like the deployed
/// `/data`: `state/` holds the Vault registry, `settings.json` and everything
/// beside them, `cache/` the index, `vault/` is the Vault mount, and `people/`
/// the people folder, once the test makes one.
pub(crate) struct TestInstance {
    /// The assembled router, its requests arriving from this machine.
    pub(crate) app: Router,
    instance: RunningInstance,
    clock: Clock,
}

/// The settings an instance over `data` starts with, spelled as environment
/// variables. `settings` win over the folders and the free loopback port
/// chosen here.
pub(crate) fn environment(data: &Path, settings: &[(&str, &str)]) -> BTreeMap<String, String> {
    let folder = |name: &str| data.join(name).display().to_string();
    let mut all = BTreeMap::from([
        (
            "HATCHDOOR_VAULT_REGISTRY_PATH".to_string(),
            folder("state/vaults.json"),
        ),
        (
            "HATCHDOOR_CACHE_DB".to_string(),
            folder("cache/hatchdoor-cache.sqlite3"),
        ),
        ("VAULT_PATH".to_string(), folder("vault")),
        // Not there unless the test makes it, which is an instance without one.
        ("HATCHDOOR_PEOPLE_PATH".to_string(), folder("people")),
        ("PORT".to_string(), "0".to_string()),
    ]);
    all.extend(
        settings
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string())),
    );
    all
}

/// The code of the setup link in `file`, in the state folder of `data`.
pub(crate) fn setup_code(data: &Path, file: &str) -> String {
    let contents = std::fs::read_to_string(data.join("state").join(file)).expect("setup link");
    let link = contents.lines().last().expect("a line with the link");
    link.split_once("/setup#")
        .expect("a setup link")
        .1
        .to_string()
}

/// A `POST` of `body` as JSON.
pub(crate) fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request")
}

/// What a browser sends back after `response` signed it in.
pub(crate) fn sign_in_cookie_of(response: &Response) -> String {
    let set = response.headers()["set-cookie"].to_str().expect("cookie");
    set.split(';').next().expect("name and value").to_string()
}

impl TestInstance {
    /// Start over `data` as the test left it, with [`environment`]'s settings.
    pub(crate) async fn start(
        data: &Path,
        settings: &[(&str, &str)],
        clock: &Clock,
    ) -> Result<Self, StartRefused> {
        let instance = start_instance(InstanceStart {
            environment: environment(data, settings),
            models_dir: data.join("models"),
            clock: clock.clone(),
            fetch_latest: Arc::new(|| Err("no network in tests".to_string())),
            send_report: Arc::new(|_| Err("no network in tests".to_string())),
        })
        .await?;
        Ok(Self {
            app: arriving_from(LOCAL_CALLER, &instance.app),
            instance,
            clock: clock.clone(),
        })
    }

    /// [`TestInstance::start`] with a stand-in search model, waiting until no
    /// Vault's first index is under way. One whose folder is missing or whose
    /// index failed counts as done, with its reason in the Vault list. Without
    /// a model, MCP refuses every tool that reads or writes a Vault's content.
    pub(crate) async fn start_indexed(
        data: &Path,
        settings: &[(&str, &str)],
        clock: &Clock,
    ) -> Result<Self, StartRefused> {
        let model = FakeServer::answering(vec![1.0; 3]);
        let mut settings = settings.to_vec();
        settings.push(("HATCHDOOR_SEARCH_MODEL_URL", &model.url));
        settings.push(("HATCHDOOR_SEARCH_MODEL_NAME", "stand-in"));
        let instance = Self::start(data, &settings, clock).await?;
        let startup = instance.instance.state.startup.clone();
        tokio::time::timeout(Duration::from_secs(30), async {
            while !startup.collection_indexes_ready() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the first index of every Vault ends");
        Ok(instance)
    }

    /// Finish the setup with the link in `data`, and return the cookie that
    /// signs the first admin in.
    pub(crate) async fn set_up(&self, data: &Path) -> String {
        let response = self
            .app
            .clone()
            .oneshot(post_json(
                "/api/v1/setup",
                serde_json::json!({
                    "code": setup_code(data, "setup-link.txt"),
                    "sign_in_name": FIRST_ADMIN,
                    "password": FIRST_PASSWORD,
                    "authenticator_key": FIRST_KEY,
                    "authenticator_code": self.code(),
                    "keep_signed_in": true,
                }),
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        sign_in_cookie_of(&response)
    }

    /// What the first admin's authenticator app shows now.
    pub(crate) fn code(&self) -> String {
        code_shown(FIRST_KEY, self.clock.now())
    }

    /// The next code it shows. One counts once, so this waits for it: a
    /// stopped clock goes on by 30 seconds.
    pub(crate) fn next_code(&self) -> String {
        self.clock.advance(Duration::from_secs(30));
        self.code()
    }

    pub(crate) fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Let this much time go by.
    pub(crate) fn advance(&self, time: Duration) {
        self.clock.advance(time);
    }

    /// The moment the instance goes by.
    pub(crate) fn now(&self) -> SystemTime {
        self.clock.now()
    }

    pub(crate) fn people(&self) -> crate::people::PeopleAccess {
        self.instance.state.people.clone()
    }

    /// A Vault as it runs, to put it in a state only its Git server causes.
    pub(crate) fn running_vault(
        &self,
        vault_id: crate::vault_registry::VaultId,
    ) -> crate::vault_runtime::VaultControlBlock {
        self.vault(vault_id).expect("a Vault on the list")
    }

    /// The same, when it runs.
    pub(crate) fn vault(
        &self,
        vault_id: crate::vault_registry::VaultId,
    ) -> Option<crate::vault_runtime::VaultControlBlock> {
        self.vaults().runtime(vault_id)
    }

    /// Whether a removal, a move or the like of this Vault is still going on.
    pub(crate) fn is_held(&self, vault_id: crate::vault_registry::VaultId) -> bool {
        self.instance.state.vault_registry.hold(vault_id).is_none()
    }

    pub(crate) fn vaults(&self) -> &crate::vault_runtime::VaultCollectionRuntime {
        &self.instance.state.vaults
    }

    /// Hears each time connected agents are told to read their tools again.
    pub(crate) fn told_agents(&self) -> tokio::sync::broadcast::Receiver<()> {
        self.instance.state.mcp_tools_changed.subscribe()
    }

    /// The same router with every request arriving from `address`.
    pub(crate) fn app_from(&self, address: SocketAddr) -> Router {
        arriving_from(address, &self.instance.app)
    }

    /// Stop the instance the way a signal does, so a test can read what it
    /// left behind or start another one over the same folder.
    pub(crate) async fn stop(self) {
        begin_shutdown(&self.instance.state);
        self.instance.serve().await.expect("stop the instance");
    }
}

fn arriving_from(address: SocketAddr, app: &Router) -> Router {
    app.clone().layer(Extension(ConnectInfo(address)))
}

mod tests {
    use super::*;
    use crate::transfer_link::LINK_LIFETIME;
    use crate::vault_registry::{NewVaultDefinition, VaultId, VaultRegistryStore, VaultSource};
    use tempfile::TempDir;

    const WITH_MCP: &[(&str, &str)] = &[("HATCHDOOR_MCP_ENABLED", "true")];

    /// A data folder whose registry already names one Vault, "Family", holding
    /// one attachment.
    fn prepared_data_folder() -> (TempDir, VaultId) {
        // Outside Cargo's TMPDIR, which may sit in Hatchdoor's own checkout.
        let data = TempDir::new_in("/tmp").expect("data folder");
        let vault = data.path().join("vault/family");
        std::fs::create_dir_all(&vault).expect("Vault folder");
        std::fs::write(vault.join("scan.png"), b"png bytes").expect("attachment");
        let vault_id = VaultRegistryStore::new(data.path().join("state/vaults.json"))
            .add(
                0,
                NewVaultDefinition {
                    name: "Family".to_string(),
                    enabled: true,
                    source: VaultSource::Local { path: vault },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("register the Vault")
            .vault_ids()
            .next()
            .expect("Vault ID");
        (data, vault_id)
    }

    fn get(uri: &str, cookie: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri(uri).header("host", "localhost");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        request.body(Body::empty()).expect("request")
    }

    async fn text(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        String::from_utf8(bytes.to_vec()).expect("text body")
    }

    async fn json(response: Response) -> serde_json::Value {
        serde_json::from_str(&text(response).await).expect("json body")
    }

    fn read_json(path: std::path::PathBuf) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&path).expect("state file")).expect("json file")
    }

    /// Every file and empty folder under `folder`.
    fn files_under(folder: &Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(folder)
            .expect("folder")
            .flat_map(|entry| {
                let path = entry.expect("entry").path();
                let inside = if path.is_dir() {
                    files_under(&path)
                } else {
                    Vec::new()
                };
                if inside.is_empty() {
                    vec![path]
                } else {
                    inside
                }
            })
            .collect()
    }

    #[tokio::test]
    async fn an_instance_starts_over_a_prepared_state_folder_and_records_the_start() {
        let (data, vault_id) = prepared_data_folder();
        let instance = TestInstance::start(data.path(), WITH_MCP, &stopped_clock())
            .await
            .expect("start");
        let cookie = instance.set_up(data.path()).await;

        let listed = instance
            .app
            .clone()
            .oneshot(get("/api/v1/vaults", Some(&cookie)))
            .await
            .expect("response");
        assert_eq!(listed.status(), StatusCode::OK);
        let listed = json(listed).await;
        assert_eq!(listed["vaults"][0]["vault_id"], vault_id.to_string());
        assert_eq!(listed["vaults"][0]["name"], "Family");
        instance.stop().await;

        let record = read_json(data.path().join("state/instance.json"));
        assert!(
            record
                .to_string()
                .contains(&crate::config::version_string()),
            "{record}"
        );
        let registry = read_json(data.path().join("state/vaults.json"));
        assert_eq!(registry["vaults"][vault_id.to_string()]["name"], "Family");
        assert!(data.path().join("cache/hatchdoor-cache.sqlite3").exists());

        // The folder is good for another start, as after a restart.
        let again = TestInstance::start(data.path(), WITH_MCP, &stopped_clock())
            .await
            .expect("second start");
        again.stop().await;
    }

    #[tokio::test]
    async fn a_refused_start_says_why_and_leaves_nothing() {
        let data = TempDir::new_in("/tmp").expect("data folder");
        let refused = TestInstance::start(
            data.path(),
            &[
                ("HATCHDOOR_DEMO_MODE", "true"),
                ("HATCHDOOR_MCP_ENABLED", "true"),
            ],
            &stopped_clock(),
        )
        .await
        .err()
        .expect("a demo with MCP on is refused");
        assert!(
            refused.reason.starts_with("HATCHDOOR_DEMO_MODE=true is"),
            "{}",
            refused.reason
        );
        assert_eq!(files_under(data.path()), Vec::<std::path::PathBuf>::new());
    }

    #[tokio::test]
    async fn a_port_already_in_use_refuses_the_start() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("take a port");
        let port = taken.local_addr().expect("address").port().to_string();
        let data = TempDir::new_in("/tmp").expect("data folder");
        let refused = TestInstance::start(data.path(), &[("PORT", &port)], &stopped_clock())
            .await
            .err()
            .expect("the port is taken");
        assert!(
            refused.reason.starts_with("Failed to bind: "),
            "{}",
            refused.reason
        );
    }

    /// One router answers both doors: a link asked for over `/mcp` is fetched
    /// from the web API, and stops working once its five minutes are over.
    #[tokio::test]
    async fn a_link_made_over_mcp_expires_when_the_moment_moves() {
        let (data, vault_id) = prepared_data_folder();
        let clock = stopped_clock();
        let instance = TestInstance::start_indexed(data.path(), WITH_MCP, &clock)
            .await
            .expect("start");
        let cookie = instance.set_up(data.path()).await;
        let mut asked = post_json(
            "/api/v1/me/agent-keys",
            serde_json::json!({
                "name": "Laptop", "level": "read", "vaults": "every", "proof": instance.next_code(),
            }),
        );
        let signed_in = cookie.parse().expect("cookie");
        asked.headers_mut().insert("cookie", signed_in);
        let made = instance.app.clone().oneshot(asked).await.expect("response");
        assert_eq!(made.status(), StatusCode::CREATED);
        let key = json(made).await["key"].as_str().expect("key").to_string();
        let answer = mcp_tool_call(
            &instance.app,
            &key,
            "get_attachment",
            serde_json::json!({"vault_id": vault_id.to_string(), "relative_path": "scan.png"}),
        )
        .await;
        let url = answer["result"]["structuredContent"]["content"]["download_url"]
            .as_str()
            .unwrap_or_else(|| panic!("download_url in {answer:#}"))
            .strip_prefix("http://localhost")
            .expect("a link on the address the call arrived on")
            .to_string();
        let fetch = || instance.app.clone().oneshot(get(&url, None));

        clock.advance(LINK_LIFETIME);
        let in_time = fetch().await.expect("response");
        assert_eq!(in_time.status(), StatusCode::OK);
        assert_eq!(text(in_time).await, "png bytes");

        clock.advance(Duration::from_secs(1));
        let late = fetch().await.expect("response");
        assert_eq!(late.status(), StatusCode::FORBIDDEN);
        assert_eq!(json(late).await["code"], "transfer_link_expired");

        // The same moment dates the last agent, which the web API shows.
        let settings = instance
            .app
            .clone()
            .oneshot(get("/api/settings", Some(&cookie)))
            .await
            .expect("response");
        let settings = json(settings).await.to_string();
        assert!(settings.contains("2027-01-15T08:00:30Z"), "{settings}");
        instance.stop().await;
    }

    /// The addresses in the activity record of `data`, oldest first.
    fn recorded_addresses(data: &Path) -> Vec<String> {
        std::fs::read_to_string(data.join("state/activity.jsonl"))
            .expect("activity record")
            .lines()
            .map(|line| {
                let entry: serde_json::Value = serde_json::from_str(line).expect("entry");
                entry["address"].as_str().expect("address").to_string()
            })
            .collect()
    }

    fn sign_in_body(instance: &TestInstance) -> serde_json::Value {
        serde_json::json!({
            "sign_in_name": FIRST_ADMIN,
            "password": FIRST_PASSWORD,
            "authenticator_code": instance.next_code(),
        })
    }

    #[tokio::test]
    async fn two_requests_arrive_from_the_two_addresses_the_test_chose() {
        let data = TempDir::new_in("/tmp").expect("data folder");
        let instance = TestInstance::start(data.path(), &[], &stopped_clock())
            .await
            .expect("start");
        instance.set_up(data.path()).await;
        for address in ["192.168.1.20:50001", "[fd00::7]:50002"] {
            let response = instance
                .app_from(address.parse().expect("address"))
                .oneshot(post_json("/api/v1/sign-in", sign_in_body(&instance)))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
        }
        assert_eq!(
            recorded_addresses(data.path()),
            ["127.0.0.1", "192.168.1.20", "fd00::7"]
        );
        instance.stop().await;
    }

    /// The same address reaches a handler outside a test, where the connection
    /// supplies it, and a header that claims another one is not believed.
    #[tokio::test]
    async fn a_served_request_carries_the_address_of_its_connection() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let data = TempDir::new_in("/tmp").expect("data folder");
        let started = TestInstance::start(data.path(), &[], &stopped_clock())
            .await
            .expect("start");
        started.set_up(data.path()).await;
        let body = sign_in_body(&started).to_string();
        let TestInstance { instance, .. } = started;
        let server = instance.listener.local_addr().expect("server address");
        let state = instance.state.clone();
        let serving = tokio::spawn(instance.serve());

        // Another loopback address than the one every test request gets.
        let socket = tokio::net::TcpSocket::new_v4().expect("socket");
        socket
            .bind("127.0.0.2:0".parse().expect("address"))
            .expect("bind");
        let mut connection = socket.connect(server).await.expect("connect");
        connection
            .write_all(
                format!(
                    "POST /api/v1/sign-in HTTP/1.1\r\nHost: localhost\r\n\
                     Content-Type: application/json\r\nContent-Length: {}\r\n\
                     X-Forwarded-For: 203.0.113.9\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .expect("send");
        let mut answer = String::new();
        connection
            .read_to_string(&mut answer)
            .await
            .expect("answer");
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert_eq!(recorded_addresses(data.path()), ["127.0.0.1", "127.0.0.2"]);

        begin_shutdown(&state);
        serving.await.expect("serving task").expect("served");
    }
}
