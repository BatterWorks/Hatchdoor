//! A whole instance for a test: started over a state folder the test
//! prepared, with the settings, the moment and the caller's address it chose.
//!
//! The web API and `/mcp` answer on the same router, so one test can go
//! through both. Nothing here changes the process environment. The update check
//! and the usage report always fail to connect. A test keeps the rest on this
//! machine itself: a managed-Git Vault contacts its remote, and a demo or a
//! folder with a chosen built-in model starts this test program as the model
//! download, which fails.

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

/// A clock standing still at 2027-01-15T08:00:00Z until the test advances it.
/// Pass the same one to a second start, and time goes on over the restart.
pub(crate) fn stopped_clock() -> Clock {
    Clock::stopped_at(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000))
}

/// Where a request comes from when the test does not say.
const LOCAL_CALLER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_000);

/// Answers with the address the request carries. The router serves it in tests
/// only, beside `/health`: behind the layers every web route shares, and
/// outside each group's own token check.
pub(super) const CALLER_ADDRESS_PATH: &str = "/test/caller-address";

pub(super) async fn caller_address(ConnectInfo(address): ConnectInfo<SocketAddr>) -> String {
    address.to_string()
}

/// A started instance. The folder it runs over is laid out like the deployed
/// `/data`: `state/` holds the Vault registry and everything beside it,
/// `cache/` the index and `settings.json`, and `vault/` is the Vault mount.
pub(crate) struct TestInstance {
    /// The assembled router, its requests arriving from this machine.
    pub(crate) app: Router,
    instance: RunningInstance,
}

impl TestInstance {
    /// Start over `data` as the test left it. `settings` are spelled as
    /// environment variables and win over the folders and the free loopback
    /// port chosen here.
    pub(crate) async fn start(
        data: &Path,
        settings: &[(&str, &str)],
        clock: &Clock,
    ) -> Result<Self, StartRefused> {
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
            ("PORT".to_string(), "0".to_string()),
        ]);
        all.extend(
            settings
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string())),
        );
        let instance = start_instance(InstanceStart {
            environment: all,
            models_dir: data.join("models"),
            clock: clock.clone(),
            fetch_latest: Arc::new(|| Err("no network in tests".to_string())),
            send_report: Arc::new(|_| Err("no network in tests".to_string())),
        })
        .await?;
        Ok(Self {
            app: arriving_from(LOCAL_CALLER, &instance.app),
            instance,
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
    use super::super::tests::mcp_tool_call;
    use super::*;
    use crate::transfer_link::LINK_LIFETIME;
    use crate::vault_registry::{NewVaultDefinition, VaultId, VaultRegistryStore, VaultSource};
    use tempfile::TempDir;

    const WEB_AND_MCP: &[(&str, &str)] = &[
        ("HATCHDOOR_WEB_BEARER_TOKEN", "web-secret"),
        ("HATCHDOOR_MCP_ENABLED", "true"),
        ("HATCHDOOR_MCP_BEARER_TOKEN", "mcp-secret"),
    ];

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

    fn get(uri: &str, token: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri(uri).header("host", "localhost");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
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
        let instance = TestInstance::start(data.path(), WEB_AND_MCP, &stopped_clock())
            .await
            .expect("start");

        let listed = instance
            .app
            .clone()
            .oneshot(get("/api/v1/vaults", Some("web-secret")))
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
        let again = TestInstance::start(data.path(), WEB_AND_MCP, &stopped_clock())
            .await
            .expect("second start");
        again.stop().await;
    }

    #[tokio::test]
    async fn a_refused_start_says_why_and_leaves_only_its_own_file() {
        let data = TempDir::new_in("/tmp").expect("data folder");
        let refused = TestInstance::start(data.path(), &[("HOST", "0.0.0.0")], &stopped_clock())
            .await
            .err()
            .expect("a public address without a web token is refused");
        assert!(
            refused.reason.starts_with("HOST=0.0.0.0 is non-loopback"),
            "{}",
            refused.reason
        );
        assert_eq!(
            files_under(data.path()),
            [data
                .path()
                .join("state")
                .join(crate::server::NEW_WEB_TOKEN_FILE)]
        );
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
        let instance = TestInstance::start_indexed(data.path(), WEB_AND_MCP, &clock)
            .await
            .expect("start");
        let answer = mcp_tool_call(
            &instance.app,
            "mcp-secret",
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
            .oneshot(get("/api/settings", Some("web-secret")))
            .await
            .expect("response");
        let settings = json(settings).await.to_string();
        assert!(settings.contains("2027-01-15T08:00:00Z"), "{settings}");
        instance.stop().await;
    }

    #[tokio::test]
    async fn two_requests_arrive_from_the_two_addresses_the_test_chose() {
        let data = TempDir::new_in("/tmp").expect("data folder");
        let instance = TestInstance::start(data.path(), &[], &stopped_clock())
            .await
            .expect("start");
        for address in ["192.168.1.20:50001", "[2001:db8::7]:50002"] {
            let response = instance
                .app_from(address.parse().expect("address"))
                .oneshot(get(CALLER_ADDRESS_PATH, None))
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(text(response).await, address);
        }
        instance.stop().await;
    }

    /// The same address reaches a handler outside a test, where the connection
    /// supplies it.
    #[tokio::test]
    async fn a_served_request_carries_the_address_of_its_connection() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let data = TempDir::new_in("/tmp").expect("data folder");
        let TestInstance { instance, .. } = TestInstance::start(data.path(), &[], &stopped_clock())
            .await
            .expect("start");
        let server = instance.listener.local_addr().expect("server address");
        let state = instance.state.clone();
        let serving = tokio::spawn(instance.serve());

        let mut connection = tokio::net::TcpStream::connect(server)
            .await
            .expect("connect");
        let own_address = connection.local_addr().expect("own address").to_string();
        connection
            .write_all(
                format!(
                    "GET {CALLER_ADDRESS_PATH} HTTP/1.1\r\nHost: localhost\r\n\
                     X-Forwarded-For: 203.0.113.9\r\nConnection: close\r\n\r\n"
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
        assert!(answer.ends_with(&own_address), "{own_address}: {answer}");

        begin_shutdown(&state);
        serving.await.expect("serving task").expect("served");
    }
}
