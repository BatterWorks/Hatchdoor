//! Environment-driven application configuration and logging setup. Parsed once
//! at startup; the resulting values are threaded into `AppState`.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::{FilterExt, LevelFilter, filter_fn};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Layer, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use crate::vault_runtime::VaultSource;

/// Whether this build is a published release. A build is one only when it
/// was told so: the image build passed its `VERSION` build argument, compiled
/// in as `HATCHDOOR_RELEASE_VERSION`, and it names this crate's own version.
/// A nightly image and a build from source are not, whatever else they pass.
fn is_release_build() -> bool {
    is_release(
        env!("CARGO_PKG_VERSION"),
        option_env!("HATCHDOOR_RELEASE_VERSION"),
    )
}

fn is_release(crate_version: &str, build_argument: Option<&str>) -> bool {
    build_argument.map(str::trim) == Some(crate_version)
}

/// The version reported to clients and logs. A release reports the plain
/// crate version, even when its image build passed the commit for the
/// image's `revision` label. Any other build that was passed a commit,
/// through the `HATCHDOOR_GIT_SHA` compile-time env var (fed by the `GIT_SHA`
/// build argument), reports it as `2.8.0 (dev abc123)`.
pub fn version_string() -> String {
    describe_version(
        env!("CARGO_PKG_VERSION"),
        is_release_build(),
        option_env!("HATCHDOOR_GIT_SHA"),
    )
}

fn describe_version(crate_version: &str, release: bool, commit: Option<&str>) -> String {
    match commit.map(str::trim) {
        Some(commit) if !release && !commit.is_empty() => {
            format!("{crate_version} (dev {commit})")
        }
        _ => crate_version.to_string(),
    }
}

/// The build's channel, for the usage report (ADR-45): `stable` for a
/// release and `dev` for every other build.
pub fn build_channel() -> &'static str {
    channel_word(is_release_build())
}

fn channel_word(release: bool) -> &'static str {
    if release { "stable" } else { "dev" }
}

/// Podman creates this file in every container it runs; Docker never does.
/// Another engine that creates it reports `podman` too, a blind spot ADR-45
/// accepts.
const PODMAN_MARKER: &str = "/run/.containerenv";

/// How this install runs, for the usage report (ADR-45). One published image
/// serves both engines (#705), so the engine is read at run time: `podman`
/// when Podman's marker file exists, `docker` otherwise. Only a build given
/// `HATCHDOOR_IMAGE=published` is the published image; every other build
/// reports `source`.
pub fn install_image() -> &'static str {
    image_word(option_env!("HATCHDOOR_IMAGE"), || {
        std::path::Path::new(PODMAN_MARKER).exists()
    })
}

/// `published` marks the published image. `docker` and `podman`, the values
/// from when each engine had its own build, still do, so a release script
/// that has not caught up does not report `source`.
fn image_word(build_argument: Option<&str>, podman_marker: impl FnOnce() -> bool) -> &'static str {
    match build_argument.map(str::trim) {
        Some("published" | "docker" | "podman") => {
            if podman_marker() {
                "podman"
            } else {
                "docker"
            }
        }
        _ => "source",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LegacyVaultEnvironmentKeyKind {
    DeploymentPath,
    Migrated,
    Retired,
    RemovedStartupSource,
}

pub(crate) fn legacy_vault_environment_key_kind(
    key: &str,
) -> Option<LegacyVaultEnvironmentKeyKind> {
    match key {
        "VAULT_PATH" => Some(LegacyVaultEnvironmentKeyKind::DeploymentPath),
        "HATCHDOOR_EXCLUDE" => Some(LegacyVaultEnvironmentKeyKind::Migrated),
        "HATCHDOOR_GIT_DEBOUNCE_SECONDS" => Some(LegacyVaultEnvironmentKeyKind::Retired),
        "HATCHDOOR_VAULT_SOURCE" => Some(LegacyVaultEnvironmentKeyKind::RemovedStartupSource),
        // Still live: they sign the commits of every Vault without its own
        // `commit_identity` (#687).
        "HATCHDOOR_GIT_AUTHOR_NAME" | "HATCHDOOR_GIT_AUTHOR_EMAIL" => None,
        _ if key.starts_with("HATCHDOOR_VAULT_GIT_") => {
            Some(LegacyVaultEnvironmentKeyKind::RemovedStartupSource)
        }
        _ if key.starts_with("HATCHDOOR_GIT_") => Some(LegacyVaultEnvironmentKeyKind::Migrated),
        _ => None,
    }
}

fn removed_startup_source_environment_keys(
    environment: impl IntoIterator<Item = (String, String)>,
) -> Vec<String> {
    environment
        .into_iter()
        .filter(|(key, value)| {
            !value.trim().is_empty()
                && legacy_vault_environment_key_kind(key)
                    == Some(LegacyVaultEnvironmentKeyKind::RemovedStartupSource)
        })
        .map(|(key, _)| key)
        .collect()
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub vault_source: VaultSource,
    pub cache_db_path: PathBuf,
    pub host: String,
    pub port: u16,
    /// When set, every `/api/*`, asset, and download request must present this
    /// token (Bearer header or `access_token` query parameter).
    pub web_bearer_token: Option<String>,
    /// Public demo mode: allows unauthenticated public browsing while disabling
    /// every app-level write surface.
    pub demo_mode: bool,
    /// What a demo counts its visits with (ADR-55): nothing, an Umami script,
    /// or two settings Hatchdoor could not use, logged once at startup. Read
    /// only in demo mode.
    pub demo_analytics: Result<Option<DemoAnalytics>, String>,
    /// Folder prefix (with trailing slash) treated as archived in resolve results.
    pub archive_prefix: String,
    /// Whether demoted-layer vectors are embedded (`HATCHDOOR_EMBED_LAYERS`,
    /// default true). Surfaced here only for the effective-config startup log;
    /// the cache reads the same env var when it persists the value.
    pub embed_layers: bool,
    /// The external search model the operator named (ADR-56), or `None` for
    /// a built-in one. Settings that cannot be used refuse the start.
    pub external_search_model: Option<crate::embed::ExternalSearchModel>,
    /// Settings that were set but ignored, logged once at startup.
    pub external_search_model_warnings: Vec<String>,
}

impl AppConfig {
    /// Interpret the deployment settings in `environment`, the variables
    /// an instance starts from.
    pub fn from_environment(environment: &BTreeMap<String, String>) -> Result<Self, String> {
        let setting = |key: &str| environment.get(key).cloned();
        let removed_source_keys = removed_startup_source_environment_keys(environment.clone());
        if !removed_source_keys.is_empty() {
            return Err(format!(
                "These development-only managed-startup variables were removed: {}. Remove them and configure the Git-backed Vault in Settings or with the edit_vault MCP tool.",
                removed_source_keys.join(", ")
            ));
        }
        let vault_path = setting("VAULT_PATH").unwrap_or_else(|| "./vault".to_string());
        let vault_source = VaultSource::Local {
            vault_path: PathBuf::from(vault_path),
        };
        let cache_db_path = setting("HATCHDOOR_CACHE_DB")
            .unwrap_or_else(|| "./data/cache/hatchdoor-cache.sqlite3".to_string());
        let host = setting("HOST").unwrap_or_else(|| "127.0.0.1".to_string());
        let port_raw = setting("PORT").unwrap_or_else(|| "42824".to_string());
        let web_bearer_token = setting("HATCHDOOR_WEB_BEARER_TOKEN")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let demo_mode = setting("HATCHDOOR_DEMO_MODE")
            .is_some_and(|value| crate::runtime_config::is_truthy(&value));
        // ADR-55: outside demo mode the two settings are never read.
        let demo_analytics = if demo_mode {
            DemoAnalytics::from_settings(
                true,
                setting(DEMO_UMAMI_SCRIPT).as_deref(),
                setting(DEMO_UMAMI_WEBSITE_ID).as_deref(),
            )
        } else {
            Ok(None)
        };
        let port = parse_port(&port_raw)?;
        let ExternalSearchModelSettings {
            model: external_search_model,
            warnings: external_search_model_warnings,
        } = external_search_model_from_settings(setting)?;

        Ok(Self {
            vault_source,
            cache_db_path: PathBuf::from(cache_db_path),
            host,
            port,
            web_bearer_token,
            demo_mode,
            demo_analytics,
            archive_prefix: "90-archive/".to_string(),
            embed_layers: true,
            external_search_model,
            external_search_model_warnings,
        })
    }

    /// Apply the already-resolved live settings. Environment capture and store
    /// precedence live in `RuntimeConfig`; this layer retains only typed
    /// interpretation of the values it consumes.
    pub fn apply_runtime_snapshot(
        &mut self,
        snapshot: &crate::runtime_config::ConfigSnapshot,
    ) -> Result<(), String> {
        self.archive_prefix = snapshot
            .required("HATCHDOOR_ARCHIVE_PREFIX")?
            .trim()
            .to_string();
        self.embed_layers =
            crate::runtime_config::is_truthy(snapshot.required("HATCHDOOR_EMBED_LAYERS")?);
        Ok(())
    }

    pub fn socket_addr(&self) -> Result<SocketAddr, String> {
        socket_addr_for_host(&self.host, self.port)
    }
}

pub const SEARCH_MODEL_URL: &str = "HATCHDOOR_SEARCH_MODEL_URL";
pub const SEARCH_MODEL_NAME: &str = "HATCHDOOR_SEARCH_MODEL_NAME";
pub const SEARCH_MODEL_API_KEY: &str = "HATCHDOOR_SEARCH_MODEL_API_KEY";
pub const SEARCH_MODEL_QUERY_PREFIX: &str = "HATCHDOOR_SEARCH_MODEL_QUERY_PREFIX";
pub const SEARCH_MODEL_DOCUMENT_PREFIX: &str = "HATCHDOOR_SEARCH_MODEL_DOCUMENT_PREFIX";

/// What the five external search model settings resolve to (ADR-56).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExternalSearchModelSettings {
    pub model: Option<crate::embed::ExternalSearchModel>,
    /// One sentence per setting that was set but is ignored.
    pub warnings: Vec<String>,
}

/// Read the external search model from its five settings, through `lookup`
/// (the environment in production). With no URL and no name nothing
/// changes: a built-in model runs. An error refuses the start and names the
/// settings involved, never a value.
pub fn external_search_model_from_settings(
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<ExternalSearchModelSettings, String> {
    let trimmed = |key: &str| {
        lookup(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    // A prefix is the operator's exact text: its trailing space matters.
    let prefix = |key: &str| lookup(key).filter(|value| !value.is_empty());
    let url = trimmed(SEARCH_MODEL_URL);
    let name = trimmed(SEARCH_MODEL_NAME);
    let api_key = trimmed(SEARCH_MODEL_API_KEY);
    let query_prefix = prefix(SEARCH_MODEL_QUERY_PREFIX);
    let document_prefix = prefix(SEARCH_MODEL_DOCUMENT_PREFIX);

    let (url, name) = match (url, name) {
        (None, None) => {
            let warnings = [
                (SEARCH_MODEL_API_KEY, api_key.is_some()),
                (SEARCH_MODEL_QUERY_PREFIX, query_prefix.is_some()),
                (SEARCH_MODEL_DOCUMENT_PREFIX, document_prefix.is_some()),
            ]
            .into_iter()
            .filter(|(_, set)| *set)
            .map(|(key, _)| {
                format!(
                    "{key} is set but {SEARCH_MODEL_URL} is not, so it is ignored and the built-in search model runs."
                )
            })
            .collect();
            return Ok(ExternalSearchModelSettings {
                model: None,
                warnings,
            });
        }
        (Some(_), None) => {
            return Err(format!(
                "{SEARCH_MODEL_URL} is set but {SEARCH_MODEL_NAME} is not. Set both to use an external search model, or neither for the built-in one."
            ));
        }
        (None, Some(_)) => {
            return Err(format!(
                "{SEARCH_MODEL_NAME} is set but {SEARCH_MODEL_URL} is not. Set both to use an external search model, or neither for the built-in one."
            ));
        }
        (Some(url), Some(name)) => (url, name),
    };
    let not_an_address = || {
        format!(
            "{SEARCH_MODEL_URL} must be an http:// or https:// address without a query or fragment, such as http://localhost:11434/v1."
        )
    };
    let uri: axum::http::Uri = url.parse().map_err(|_| not_an_address())?;
    let scheme_ok = uri.scheme_str().is_some_and(|scheme| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    });
    // Hatchdoor appends `/embeddings` to the address, which a query or a
    // fragment would swallow.
    let plain = uri.query().is_none() && !url.contains('#');
    let Some(authority) = uri.authority().filter(|_| scheme_ok && plain) else {
        return Err(not_an_address());
    };
    if authority.as_str().contains('@') {
        return Err(format!(
            "{SEARCH_MODEL_URL} must not carry a user name or password. Put a key in {SEARCH_MODEL_API_KEY} instead."
        ));
    }
    Ok(ExternalSearchModelSettings {
        model: Some(crate::embed::ExternalSearchModel::new(
            &url,
            &name,
            api_key.as_deref(),
            query_prefix.as_deref().unwrap_or(""),
            document_prefix.as_deref().unwrap_or(""),
        )),
        warnings: Vec::new(),
    })
}

pub const DEMO_UMAMI_SCRIPT: &str = "HATCHDOOR_DEMO_UMAMI_SCRIPT";
pub const DEMO_UMAMI_WEBSITE_ID: &str = "HATCHDOOR_DEMO_UMAMI_WEBSITE_ID";

/// The Umami script a demo counts its visits with (ADR-55). Only a demo reads
/// the two settings, so an instance that is none loads nothing, whatever is
/// set.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DemoAnalytics {
    pub script: String,
    pub website_id: String,
}

impl DemoAnalytics {
    /// The demo's counter from its two settings. `Ok(None)` outside demo mode
    /// or with neither set; an error, naming the setting but never its value,
    /// when only one is set or one does not validate. The caller logs it once
    /// and counts nothing.
    pub fn from_settings(
        demo_mode: bool,
        script: Option<&str>,
        website_id: Option<&str>,
    ) -> Result<Option<Self>, String> {
        if !demo_mode {
            return Ok(None);
        }
        let script = script.map(str::trim).filter(|value| !value.is_empty());
        let website_id = website_id.map(str::trim).filter(|value| !value.is_empty());
        let (script, website_id) = match (script, website_id) {
            (None, None) => return Ok(None),
            (Some(_), None) => {
                return Err(format!(
                    "{DEMO_UMAMI_SCRIPT} is set but {DEMO_UMAMI_WEBSITE_ID} is not: the demo counts no visits until both are set."
                ));
            }
            (None, Some(_)) => {
                return Err(format!(
                    "{DEMO_UMAMI_WEBSITE_ID} is set but {DEMO_UMAMI_SCRIPT} is not: the demo counts no visits until both are set."
                ));
            }
            (Some(script), Some(website_id)) => (script, website_id),
        };
        if !is_plain_script_address(script) {
            return Err(format!(
                "{DEMO_UMAMI_SCRIPT} must be an http:// or https:// address with a host name or IPv4 address and a plain path, without a query or fragment: the demo counts no visits."
            ));
        }
        if !is_uuid(website_id) {
            return Err(format!(
                "{DEMO_UMAMI_WEBSITE_ID} must be the website ID Umami shows, a UUID such as 00000000-0000-0000-0000-000000000000: the demo counts no visits."
            ));
        }
        Ok(Some(Self {
            script: script.to_string(),
            website_id: website_id.to_string(),
        }))
    }
}

/// An `http(s)` address made only of characters that cannot widen a policy or
/// leave an attribute: a host name or IPv4 address, an optional port, and a
/// path of letters, digits and `/._~-`. No user info, query or fragment.
fn is_plain_script_address(raw: &str) -> bool {
    // A scheme is case-insensitive, so `HTTPS://` is the same address.
    let lower = raw
        .get(..8)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let rest = if lower == "https://" {
        &raw[8..]
    } else if lower.starts_with("http://") {
        &raw[7..]
    } else {
        return false;
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    let port_ok = port.is_none_or(|port| {
        !port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit())
    });
    let path_ok = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '~' | '-'));
    host_ok && port_ok && path_ok
}

fn is_uuid(raw: &str) -> bool {
    let groups: Vec<&str> = raw.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Convert the supported `HOST` forms to a socket address without DNS lookup.
/// `localhost` is deliberately the IPv4 loopback alias; other hostnames are
/// rejected so startup and the container health probe have one address family.
pub fn socket_addr_for_host(host: &str, port: u16) -> Result<SocketAddr, String> {
    let host = host.trim();
    let normalized = match host {
        "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        _ => host
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .unwrap_or(host)
            .parse::<IpAddr>()
            .map_err(|_| {
                format!(
                    "invalid HOST '{host}': use an IP literal or localhost; hostname resolution is not supported"
                )
            })?,
    };
    Ok(SocketAddr::new(normalized, port))
}

/// Choose the local probe address that matches the selected listener family.
pub fn healthcheck_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let listener = socket_addr_for_host(host, port)?;
    let loopback = match listener.ip() {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
    };
    Ok(SocketAddr::new(loopback, port))
}

pub fn parse_port(input: &str) -> Result<u16, String> {
    input
        .parse::<u16>()
        .map_err(|e| format!("invalid PORT '{input}': {e}"))
}

pub fn init_logging() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("hatchdoor=info,tower_http=info,axum::rejection=warn"));
    log_subscriber(filter, std::io::stdout).init();
}

/// The process's log output under `filter`, written to `writer`, with the
/// MCP library capped by `within_mcp_library_cap`. `init_logging` and the
/// cap's test both build it here, so the test checks what ships.
fn log_subscriber<W>(filter: EnvFilter, writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    // The cap only ever drops events, so the `EnvFilter`'s level hint still
    // holds for both. Without it the pair reports none, and every disabled
    // `debug!` and `trace!` call site is checked instead of skipped.
    let max_level = filter.max_level_hint().unwrap_or(LevelFilter::TRACE);
    let cap = filter_fn(within_mcp_library_cap).with_max_level_hint(max_level);
    tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .with_target(false)
            .compact()
            .with_writer(writer)
            .with_filter(filter.and(cap)),
    )
}

/// The MCP library logs every message it sends, tool results included, at
/// debug and trace. A tool result can carry a transfer link (ADR-27), whose
/// credential must never reach a log, so nothing the library logs below info
/// is let through, whatever `RUST_LOG` asks for. The cap sits beside the
/// `EnvFilter` rather than inside it: a directive for a more specific target
/// wins in an `EnvFilter`, so a cap written as directives can be outranked by
/// one naming a deeper module (#587). The library's info-level lines carry no
/// messages.
fn within_mcp_library_cap(metadata: &tracing::Metadata<'_>) -> bool {
    let target = metadata.target();
    let from_mcp_library = target == "rmcp" || target.starts_with("rmcp::");
    !from_mcp_library || *metadata.level() <= tracing::Level::INFO
}

/// Captures log lines the way `init_logging` formats them (compact, without
/// targets), so a test can assert on the fields an operator would actually
/// see.
#[cfg(test)]
pub(crate) mod log_capture {
    use std::io;
    use std::sync::{Arc, Mutex, OnceLock};

    #[derive(Clone, Default)]
    pub(crate) struct CapturedLogs(Arc<Mutex<Vec<u8>>>);

    impl CapturedLogs {
        /// A dispatcher writing here at `level` and above. Set it per thread
        /// with `tracing::dispatcher::with_default` or `set_default`; code
        /// that starts a thread of its own must carry it across. The first
        /// call also starts the idle dispatcher described below, which lives
        /// as long as the test process.
        pub(crate) fn dispatch(&self, level: tracing::Level) -> tracing::Dispatch {
            keep_a_second_dispatcher_alive();
            let sink = self.clone();
            tracing::Dispatch::new(
                tracing_subscriber::fmt()
                    .with_max_level(level)
                    .with_target(false)
                    .with_ansi(false)
                    .compact()
                    .with_writer(move || sink.clone())
                    .finish(),
            )
        }

        pub(crate) fn lines(&self) -> Vec<String> {
            String::from_utf8(self.0.lock().expect("captured logs lock").clone())
                .expect("UTF-8 log output")
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    impl io::Write for CapturedLogs {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .expect("captured logs lock")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// `tracing` caches, for the whole process, whether anyone wants each log
    /// statement. While at most one dispatcher is alive it asks only the
    /// thread that reaches a statement first, so a test thread with no
    /// subscriber switches the statement off for the capturing thread as well
    /// (#535). With a second dispatcher alive it asks every live dispatcher
    /// instead, so this one is never dropped. One gap is left: a statement
    /// another thread is registering at the instant the process creates its
    /// first capturing dispatcher can still end up switched off.
    fn keep_a_second_dispatcher_alive() {
        static IDLE: OnceLock<tracing::Dispatch> = OnceLock::new();
        IDLE.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new()));
    }

    mod tests {
        use super::CapturedLogs;

        fn log_once() {
            tracing::info!("reached by a thread with no subscriber first");
        }

        #[test]
        fn a_statement_first_reached_without_a_subscriber_is_still_captured() {
            let logs = CapturedLogs::default();
            let _dispatch = tracing::dispatcher::set_default(&logs.dispatch(tracing::Level::INFO));

            std::thread::spawn(log_once).join().expect("other thread");
            assert_eq!(logs.lines(), Vec::<String>::new());

            log_once();
            let lines = logs.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(lines[0].contains("reached by a thread"), "{lines:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_published_image_names_the_engine_it_runs_under() {
        assert_eq!(image_word(Some("published"), || true), "podman");
        assert_eq!(image_word(Some("published"), || false), "docker");
        assert_eq!(image_word(Some(" published "), || true), "podman");
    }

    #[test]
    fn an_old_engine_build_argument_still_marks_a_published_image() {
        // A release script that still passes `docker` or `podman` (#705).
        assert_eq!(image_word(Some("docker"), || true), "podman");
        assert_eq!(image_word(Some("docker"), || false), "docker");
        assert_eq!(image_word(Some("podman"), || false), "docker");
        assert_eq!(image_word(Some("podman"), || true), "podman");
    }

    #[test]
    fn a_build_without_the_published_image_argument_reports_source_whatever_the_markers_say() {
        for marker in [true, false] {
            assert_eq!(image_word(None, || marker), "source");
            assert_eq!(image_word(Some(""), || marker), "source");
            assert_eq!(
                image_word(Some("my-own-registry.example/hatchdoor"), || marker),
                "source"
            );
        }
    }

    #[test]
    fn a_build_is_a_release_only_when_told_its_own_version() {
        assert!(is_release("2.8.0", Some("2.8.0")));
        assert!(is_release("2.8.0", Some(" 2.8.0 ")));
        assert!(!is_release("2.8.0", Some("v2.8.0")));
        assert!(!is_release("2.8.0", None));
        assert!(!is_release("2.8.0", Some("")));
        assert!(!is_release("2.8.0", Some("2.8.1")));
        assert!(!is_release("2.8.0", Some("2.8")));
        assert!(!is_release("2.8.0", Some("latest")));
    }

    #[test]
    fn a_release_shows_a_plain_version_and_only_another_build_shows_its_commit() {
        // A release, built with or without the commit the image label needs.
        assert_eq!(describe_version("2.8.0", true, Some("abc123")), "2.8.0");
        assert_eq!(describe_version("2.8.0", true, None), "2.8.0");
        // A nightly image.
        assert_eq!(
            describe_version("2.8.0", false, Some("abc123")),
            "2.8.0 (dev abc123)"
        );
        // Built from source with nothing passed.
        assert_eq!(describe_version("2.8.0", false, None), "2.8.0");
        assert_eq!(describe_version("2.8.0", false, Some("")), "2.8.0");
    }

    #[test]
    fn the_channel_is_stable_for_a_release_and_dev_for_every_other_build() {
        assert_eq!(channel_word(true), "stable");
        assert_eq!(channel_word(false), "dev");
        // This test binary was built with no build arguments.
        assert_eq!(build_channel(), "dev");
    }

    /// A tool result can carry a transfer link, so no MCP library line below
    /// info reaches the output, whichever library module `RUST_LOG` names
    /// (#587). Everything else still follows `RUST_LOG`.
    #[test]
    fn the_mcp_library_logs_nothing_below_info_whatever_rust_log_names() {
        let logs = log_capture::CapturedLogs::default();
        let filter = EnvFilter::new(
            "trace,rmcp=trace,rmcp::service=trace,rmcp::transport::streamable_http_server::tower=trace",
        );
        let sink = logs.clone();
        let dispatch = tracing::Dispatch::new(log_subscriber(filter, move || sink.clone()));
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::trace!(
                target: "rmcp::transport::streamable_http_server::tower",
                "tower trace credential"
            );
            tracing::debug!(
                target: "rmcp::transport::streamable_http_server::tower",
                "tower debug credential"
            );
            tracing::trace!(target: "rmcp::service", "service trace credential");
            tracing::debug!(target: "rmcp::service", "service debug credential");
            tracing::trace!(target: "rmcp::some::later::module", "later trace credential");
            tracing::info!(
                target: "rmcp::transport::streamable_http_server::tower",
                "library info line"
            );
            tracing::trace!(target: "hatchdoor::anything", "own trace line");
        });

        let lines = logs.lines();
        assert!(
            !lines.iter().any(|line| line.contains("credential")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("library info line")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("own trace line")),
            "{lines:?}"
        );
    }

    #[test]
    fn parse_port_accepts_valid_u16() {
        assert_eq!(parse_port("42824").expect("valid port"), 42824);
    }

    #[test]
    fn parse_port_rejects_invalid_values() {
        assert!(parse_port("70000").is_err());
        assert!(parse_port("abc").is_err());
    }

    #[test]
    fn socket_addr_normalizes_every_accepted_loopback_spelling() {
        for (host, expected) in [
            ("127.0.0.1", "127.0.0.1:42824"),
            ("localhost", "127.0.0.1:42824"),
            ("::1", "[::1]:42824"),
            ("[::1]", "[::1]:42824"),
        ] {
            let cfg = AppConfig {
                vault_source: VaultSource::Local {
                    vault_path: PathBuf::from("./vault"),
                },
                cache_db_path: PathBuf::from("./data/cache/hatchdoor-cache.sqlite3"),
                host: host.to_string(),
                port: 42824,
                web_bearer_token: None,
                demo_mode: true,
                demo_analytics: Ok(None),
                archive_prefix: "90-archive/".to_string(),
                embed_layers: true,
                external_search_model: None,
                external_search_model_warnings: Vec::new(),
            };

            assert_eq!(cfg.socket_addr().expect(host).to_string(), expected);
        }
    }

    #[test]
    fn socket_addr_rejects_unsupported_hostnames_with_guidance() {
        let error = socket_addr_for_host("hatchdoor.example", 42824)
            .expect_err("hostname resolution is deliberately unsupported");
        assert!(error.contains("HOST 'hatchdoor.example'"));
        assert!(error.contains("IP literal or localhost"));
    }

    #[test]
    fn healthcheck_target_matches_listener_address_family() {
        assert_eq!(
            healthcheck_socket_addr("localhost", 42824)
                .expect("IPv4 loopback target")
                .to_string(),
            "127.0.0.1:42824"
        );
        assert_eq!(
            healthcheck_socket_addr("[::1]", 42824)
                .expect("IPv6 loopback target")
                .to_string(),
            "[::1]:42824"
        );
    }

    #[test]
    fn removed_managed_startup_variables_are_named_together() {
        let keys = removed_startup_source_environment_keys([
            ("HATCHDOOR_VAULT_SOURCE".to_string(), "git".to_string()),
            (
                "HATCHDOOR_VAULT_GIT_URL".to_string(),
                "https://example.test/vault.git".to_string(),
            ),
            ("HATCHDOOR_VAULT_GIT_MODE".to_string(), " ".to_string()),
            ("HATCHDOOR_GIT_BRANCH".to_string(), "main".to_string()),
        ]);

        assert_eq!(
            keys,
            vec!["HATCHDOOR_VAULT_SOURCE", "HATCHDOOR_VAULT_GIT_URL"]
        );
    }

    const SCRIPT: &str = "https://counter.example.com/script.js";
    const WEBSITE_ID: &str = "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";

    #[test]
    fn a_demo_given_both_settings_counts_with_them() {
        let analytics = DemoAnalytics::from_settings(true, Some(SCRIPT), Some(WEBSITE_ID));
        assert_eq!(
            analytics,
            Ok(Some(DemoAnalytics {
                script: SCRIPT.to_string(),
                website_id: WEBSITE_ID.to_string(),
            }))
        );
    }

    #[test]
    fn outside_demo_mode_the_settings_are_ignored_whatever_they_hold() {
        for (script, id) in [
            (Some(SCRIPT), Some(WEBSITE_ID)),
            (Some("not an address"), None),
            (None, Some("nope")),
        ] {
            assert_eq!(DemoAnalytics::from_settings(false, script, id), Ok(None));
        }
    }

    #[test]
    fn a_demo_with_neither_setting_counts_nothing_and_says_nothing() {
        assert_eq!(DemoAnalytics::from_settings(true, None, None), Ok(None));
        assert_eq!(
            DemoAnalytics::from_settings(true, Some("  "), Some("")),
            Ok(None)
        );
    }

    #[test]
    fn a_demo_with_one_setting_counts_nothing_and_names_the_missing_one() {
        let missing_id = DemoAnalytics::from_settings(true, Some(SCRIPT), None).unwrap_err();
        assert!(
            missing_id.contains("HATCHDOOR_DEMO_UMAMI_WEBSITE_ID"),
            "{missing_id}"
        );
        let missing_script =
            DemoAnalytics::from_settings(true, None, Some(WEBSITE_ID)).unwrap_err();
        assert!(
            missing_script.contains("HATCHDOOR_DEMO_UMAMI_SCRIPT"),
            "{missing_script}"
        );
    }

    #[test]
    fn a_script_address_that_could_widen_a_policy_is_refused_without_echoing_it() {
        for script in [
            "https://*.example.com/script.js",
            "javascript:alert(1)",
            "https://counter.example.com/script.js; script-src *",
            "https://counter.example.com/s'cript.js",
            "https://counter.example.com/script.js?x=1",
            "https://counter.example.com/script.js#top",
            "ftp://counter.example.com/script.js",
            "//counter.example.com/script.js",
            "https://user@counter.example.com/script.js",
            "https://[::1]/script.js",
            "https:///script.js",
        ] {
            let error = DemoAnalytics::from_settings(true, Some(script), Some(WEBSITE_ID))
                .expect_err(script);
            assert!(error.contains("HATCHDOOR_DEMO_UMAMI_SCRIPT"), "{error}");
            assert!(
                !error.contains(script),
                "the warning echoed {script}: {error}"
            );
        }
    }

    #[test]
    fn plain_addresses_with_a_port_or_an_ipv4_host_are_accepted() {
        for script in [
            "http://127.0.0.1:3000/script.js",
            "https://counter.example.com:8443/umami/script.js",
            "https://counter-1.example.com/s.js",
            "HTTPS://counter.example.com/script.js",
            "Http://127.0.0.1/s.js",
        ] {
            assert!(
                DemoAnalytics::from_settings(true, Some(script), Some(WEBSITE_ID))
                    .is_ok_and(|analytics| analytics.is_some()),
                "{script}"
            );
        }
    }

    #[test]
    fn a_website_id_that_is_not_a_uuid_is_refused_without_echoing_it() {
        for id in [
            "abc",
            "0b6f6f4e1c2d4e5f8a9b0c1d2e3f4a5b",
            "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5g",
            "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b\"",
        ] {
            let error = DemoAnalytics::from_settings(true, Some(SCRIPT), Some(id)).expect_err(id);
            assert!(error.contains("HATCHDOOR_DEMO_UMAMI_WEBSITE_ID"), "{error}");
            assert!(!error.contains(id), "the warning echoed {id}: {error}");
        }
    }

    #[test]
    fn surrounding_spaces_are_trimmed() {
        let analytics = DemoAnalytics::from_settings(
            true,
            Some(&format!("  {SCRIPT} ")),
            Some(&format!(" {WEBSITE_ID}\n")),
        );
        assert_eq!(
            analytics,
            Ok(Some(DemoAnalytics {
                script: SCRIPT.to_string(),
                website_id: WEBSITE_ID.to_string(),
            }))
        );
    }

    fn search_model_settings(
        pairs: &[(&str, &str)],
    ) -> Result<ExternalSearchModelSettings, String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        external_search_model_from_settings(move |key| {
            pairs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        })
    }

    const KEY: &str = "sk-do-not-print";

    #[test]
    fn no_search_model_settings_keep_the_built_in_model() {
        assert_eq!(
            search_model_settings(&[]),
            Ok(ExternalSearchModelSettings::default())
        );
        assert_eq!(
            search_model_settings(&[(SEARCH_MODEL_URL, "  "), (SEARCH_MODEL_NAME, "")]),
            Ok(ExternalSearchModelSettings::default())
        );
    }

    #[test]
    fn url_and_name_name_an_external_search_model() {
        let settings = search_model_settings(&[
            (SEARCH_MODEL_URL, " http://localhost:11434/v1/ "),
            (SEARCH_MODEL_NAME, "nomic-embed-text"),
            (SEARCH_MODEL_API_KEY, KEY),
            (SEARCH_MODEL_QUERY_PREFIX, "search_query: "),
            (SEARCH_MODEL_DOCUMENT_PREFIX, "search_document: "),
        ])
        .expect("valid");
        assert_eq!(settings.warnings, Vec::<String>::new());
        assert_eq!(
            settings.model,
            Some(crate::embed::ExternalSearchModel::new(
                "http://localhost:11434/v1",
                "nomic-embed-text",
                Some(KEY),
                "search_query: ",
                "search_document: ",
            ))
        );
        let https = search_model_settings(&[
            (SEARCH_MODEL_URL, "HTTPS://api.example.com/v1"),
            (SEARCH_MODEL_NAME, "m"),
        ])
        .expect("valid");
        assert!(https.model.is_some());
    }

    #[test]
    fn unusable_search_model_settings_refuse_the_start_naming_the_settings() {
        type Case<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str]);
        let cases: [Case; 8] = [
            (
                &[
                    (SEARCH_MODEL_URL, "http://localhost:1/v1"),
                    (SEARCH_MODEL_API_KEY, KEY),
                ],
                &[SEARCH_MODEL_URL, SEARCH_MODEL_NAME],
            ),
            (
                &[(SEARCH_MODEL_NAME, "m"), (SEARCH_MODEL_API_KEY, KEY)],
                &[SEARCH_MODEL_URL, SEARCH_MODEL_NAME],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "ftp://host/v1"),
                    (SEARCH_MODEL_NAME, "m"),
                    (SEARCH_MODEL_API_KEY, KEY),
                ],
                &[SEARCH_MODEL_URL],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "localhost:8000/v1"),
                    (SEARCH_MODEL_NAME, "m"),
                ],
                &[SEARCH_MODEL_URL],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "not an address"),
                    (SEARCH_MODEL_NAME, "m"),
                ],
                &[SEARCH_MODEL_URL],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "http://host/v1?api-version=1"),
                    (SEARCH_MODEL_NAME, "m"),
                ],
                &[SEARCH_MODEL_URL],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "http://host/v1#part"),
                    (SEARCH_MODEL_NAME, "m"),
                ],
                &[SEARCH_MODEL_URL],
            ),
            (
                &[
                    (SEARCH_MODEL_URL, "https://user:pass@api.example.com/v1"),
                    (SEARCH_MODEL_NAME, "m"),
                    (SEARCH_MODEL_API_KEY, KEY),
                ],
                &[SEARCH_MODEL_URL, SEARCH_MODEL_API_KEY],
            ),
        ];
        for (settings, named) in cases {
            let error = search_model_settings(settings).expect_err("refused");
            for key in named {
                assert!(error.contains(key), "{error} should name {key}");
            }
            assert!(!error.contains(KEY), "{error}");
            assert!(!error.contains("user:pass"), "{error}");
        }
    }

    #[test]
    fn a_key_or_prefix_without_a_url_is_ignored_with_a_warning() {
        let settings = search_model_settings(&[
            (SEARCH_MODEL_API_KEY, KEY),
            (SEARCH_MODEL_QUERY_PREFIX, "q: "),
            (SEARCH_MODEL_DOCUMENT_PREFIX, "d: "),
        ])
        .expect("starts");
        assert_eq!(settings.model, None);
        assert_eq!(settings.warnings.len(), 3);
        for (warning, key) in settings.warnings.iter().zip([
            SEARCH_MODEL_API_KEY,
            SEARCH_MODEL_QUERY_PREFIX,
            SEARCH_MODEL_DOCUMENT_PREFIX,
        ]) {
            assert!(warning.contains(key), "{warning}");
            assert!(warning.contains(SEARCH_MODEL_URL), "{warning}");
            assert!(!warning.contains(KEY), "{warning}");
        }
    }
}
