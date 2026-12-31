//! The settings of the instance: what they are, what a save may set them to and
//! who may save them. The web app and the MCP tools both go through here.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tracing::error;

use crate::app_state::{AppState, request_collection_reindex};
use crate::arrival::{Arrival, ArrivalRules, HTTPS_ONLY, TRUSTED_PROXY};
use crate::people::{
    LONGEST_SIGN_IN_DAYS, Refused, SECOND_STEP, SECOND_STEP_CHOICES, SIGN_IN_DAYS, VaultAccess,
};
use crate::runtime_config::{ConfigSnapshot, RETIRED_SETTINGS, SettingSource};

/// A deliberately generous ceiling: multipart files are buffered while they
/// are written, so accepting arbitrarily large limits would let one upload
/// exhaust the process.
pub const MAX_IN_MEMORY_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct SettingsResponse {
    pub settings: Vec<SettingResponse>,
    /// The last MCP client that called a tool, or `None` when no agent has
    /// connected yet (#426). Read-only: no setting changes it.
    pub last_agent: Option<crate::instance_state::AgentConnection>,
    /// The opt-in check for a newer release (ADR-39): whether it is on, when
    /// it last ran, and the release the update banner offers, if any.
    /// Read-only; `HATCHDOOR_UPDATE_CHECK_ENABLED` above turns it on.
    pub update_check: crate::update_check::UpdateCheckStatus,
    /// The opt-in usage report (ADR-45): whether it is on, the install ID
    /// while it is, and the exact report the next send would carry.
    /// Read-only; `HATCHDOOR_USAGE_REPORT_ENABLED` above turns it on.
    pub usage_report: crate::usage_report::UsageReportStatus,
    /// The external search model the operator named in the environment
    /// (ADR-56): its name, address and the note that its quality is not
    /// vouched for, never its key. Absent while a built-in model runs, so
    /// Settings shows no line for those. Read-only: no setting here sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_search_model: Option<crate::model_setup::ExternalSearchModelReport>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingResponse {
    pub key: &'static str,
    pub value: Option<String>,
    pub configured: Option<bool>,
    pub source: &'static str,
    pub locked: Option<&'static str>,
    #[serde(rename = "class")]
    pub class: &'static str,
    pub kind: &'static str,
}

/// The consequences a save may need explicit consent for. `reindex` is the
/// only one left: #183 retired `git_init` and `git_downgrade` with the
/// instance-wide Versioning console that explained them. `confirm` stays a
/// list because the wire shape is unchanged, but one save can no longer need
/// two consents, so nothing accumulates across `409`s any more (issue #57).
const KNOWN_CONSEQUENCES: &[&str] = &["reindex"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchSettingsRequest {
    pub updates: BTreeMap<String, String>,
    #[serde(default)]
    pub confirm: Vec<String>,
    /// The code of the admin's authenticator app, for a save that
    /// [`asks_for_proof`]. Needed once in 15 minutes.
    pub proof: Option<String>,
}

impl PatchSettingsRequest {
    fn confirmed(&self, consequence: &str) -> bool {
        self.confirm.iter().any(|value| value == consequence)
    }
}

#[derive(Debug, Serialize)]
pub struct FieldError {
    /// `None` for a refusal that belongs to no single setting (issue #55):
    /// rendered by the page as a form-level message near the section actions
    /// instead of being silently dropped.
    pub key: Option<String>,
    pub message: String,
}

impl FieldError {
    fn on(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            key: Some(key.into()),
            message: message.into(),
        }
    }

    fn general(message: impl Into<String>) -> Self {
        Self {
            key: None,
            message: message.into(),
        }
    }
}

/// A refusal from the atomic validate-then-persist decision (see
/// `RuntimeConfig::validate_and_save`). Nothing is written to disk when this
/// is returned.
pub enum SettingsRefusal {
    /// One or more fields are individually invalid.
    Validation(Vec<FieldError>),
    /// The save is otherwise valid but has a consequence the caller has not
    /// yet accepted. The server sends only the machine-readable consequence;
    /// the page owns the words describing it (issue #55, #61).
    Confirmation { kind: &'static str },
    /// These are settings no agent changes (ADR-59 decision 3).
    NotForAKey(Vec<String>),
    /// Whoever asks may not, or did not prove that it is them.
    Person(Refused),
    /// An unexpected internal failure (e.g. the settings file could not be
    /// written).
    Internal(String),
}

impl From<String> for SettingsRefusal {
    fn from(value: String) -> Self {
        SettingsRefusal::Internal(value)
    }
}

/// What to do once a validated save has been persisted: request a reindex,
/// announce a changed MCP tool catalogue, and/or install a newly spawned
/// versioning task.
struct PatchPlan {
    reindex_changed: bool,
    /// The save flips one of [`AGENT_SWITCHES`], which decide what an agent key
    /// does and which tools its agent is shown.
    agent_switch_changed: bool,
    /// The settings that get another value, for the activity record.
    changed: Vec<String>,
}

/// The settings an agent with an admin key may change. The others protect the
/// instance or say what it sends to the maintainer (ADR-45 decision 7, ADR-59
/// decision 3), and so does a new one until it is added here.
const A_KEY_CHANGES: &[&str] = &[
    "HATCHDOOR_ARCHIVE_PREFIX",
    "HATCHDOOR_EMBED_LAYERS",
    "HATCHDOOR_SIDEBAR_CHANGED_ON_DISK",
    "HATCHDOOR_SIDEBAR_RECENTLY_VIEWED",
    "HATCHDOOR_NOTE_WIDTH",
    "HATCHDOOR_MCP_RATE_LIMITS_ENABLED",
    "HATCHDOOR_MAX_ATTACHMENT_BYTES",
    "HATCHDOOR_MCP_MAX_BASE64_BYTES",
    "HATCHDOOR_UPDATE_CHECK_ENABLED",
    "HATCHDOOR_GIT_AUTHOR_NAME",
    "HATCHDOOR_GIT_AUTHOR_EMAIL",
];

/// The values a `choice`-kind setting takes, the first being its default.
/// `HATCHDOOR_NOTE_WIDTH` (#698) caps a note's text in the Reading view and
/// the editor: `default` is the reading measure, `wide` a longer line, `full`
/// no cap.
const CHOICES: &[(&str, &[&str])] = &[
    ("HATCHDOOR_NOTE_WIDTH", &["default", "wide", "full"]),
    (SECOND_STEP, &SECOND_STEP_CHOICES),
];

fn choices_of(key: &str) -> &'static [&'static str] {
    CHOICES
        .iter()
        .find(|(known, _)| *known == key)
        .map_or(&[], |(_, values)| values)
}

/// A choice as the server acts on it: `Wide` pinned by `.env` reads as `wide`,
/// and a value that is none of the choices reads as the first, the default.
fn resolved_choice(key: &str, value: &str) -> String {
    let choices = choices_of(key);
    let value = value.trim().to_ascii_lowercase();
    if choices.contains(&value.as_str()) {
        value
    } else {
        choices.first().copied().unwrap_or_default().to_string()
    }
}

const SETTINGS: &[(&str, &str, &str)] = &[
    ("HATCHDOOR_ARCHIVE_PREFIX", "instant", "text"),
    ("HATCHDOOR_EXCLUDE", "reindex", "text"),
    ("HATCHDOOR_EMBED_LAYERS", "reindex", "switch"),
    ("HATCHDOOR_SIDEBAR_CHANGED_ON_DISK", "instant", "switch"),
    ("HATCHDOOR_SIDEBAR_RECENTLY_VIEWED", "instant", "switch"),
    ("HATCHDOOR_NOTE_WIDTH", "instant", "choice"),
    ("HATCHDOOR_MCP_ENABLED", "instant", "switch"),
    ("HATCHDOOR_MCP_WRITE_ENABLED", "instant", "switch"),
    ("HATCHDOOR_MCP_RATE_LIMITS_ENABLED", "instant", "switch"),
    ("HATCHDOOR_MCP_ALLOWED_ORIGINS", "instant", "text"),
    ("HATCHDOOR_PUBLIC_URL", "instant", "text"),
    ("HATCHDOOR_MAX_ATTACHMENT_BYTES", "instant", "number"),
    ("HATCHDOOR_MCP_MAX_BASE64_BYTES", "instant", "number"),
    ("HATCHDOOR_UPDATE_CHECK_ENABLED", "instant", "switch"),
    ("HATCHDOOR_USAGE_REPORT_ENABLED", "instant", "switch"),
    (SECOND_STEP, "instant", "choice"),
    (SIGN_IN_DAYS, "instant", "number"),
    (TRUSTED_PROXY, "instant", "text"),
    (HTTPS_ONLY, "instant", "switch"),
    // `HATCHDOOR_EXCLUDE` above and the `HATCHDOOR_GIT_*` keys below stay in
    // the document although nothing reads them: #185 deleted the
    // instance-wide lane they drove, #427 the import that consumed them, and
    // each Vault keeps its own exclusions. They are listed so the response
    // shape does not change, but a save refuses them and every start purges
    // them from stored settings (`runtime_config::RETIRED_SETTINGS`, #644).
    // The two author keys are the exception: the collection lane's Git turns
    // read them per turn as the commit-identity fallback for a Vault without
    // its own (#181).
    ("HATCHDOOR_GIT_SYNC_ENABLED", "instant", "mode"),
    ("HATCHDOOR_GIT_HTTPS_USERNAME", "instant", "text"),
    ("HATCHDOOR_GIT_HTTPS_TOKEN", "instant", "secret"),
    ("HATCHDOOR_GIT_DEBOUNCE_SECONDS", "instant", "number"),
    ("HATCHDOOR_GIT_AUTHOR_NAME", "instant", "text"),
    ("HATCHDOOR_GIT_AUTHOR_EMAIL", "instant", "text"),
    ("HATCHDOOR_GIT_BRANCH", "instant", "text"),
];

/// The settings an agent may change, as they are now, for an admin or an
/// agent whose key is that high.
pub fn for_a_key(state: &AppState, access: &VaultAccess) -> Result<Vec<SettingResponse>, Refused> {
    access.runs_the_instance()?;
    Ok(that_a_key_changes(setting_rows(&state.runtime_snapshot())))
}

/// Which of these an agent may change.
pub fn that_a_key_changes(mut settings: Vec<SettingResponse>) -> Vec<SettingResponse> {
    settings.retain(|setting| A_KEY_CHANGES.contains(&setting.key));
    settings
}

/// The settings the Security page is about, as they are now.
pub fn for_the_security_page(snapshot: &ConfigSnapshot) -> Vec<SettingResponse> {
    let mut settings = setting_rows(snapshot);
    settings.retain(|setting| {
        AGENT_SWITCHES.contains(&setting.key)
            || [SECOND_STEP, SIGN_IN_DAYS, TRUSTED_PROXY, HTTPS_ONLY].contains(&setting.key)
    });
    settings
}

/// Every setting as it is now.
pub async fn listed(state: &AppState) -> SettingsResponse {
    report(state, &state.runtime_snapshot()).await
}

async fn report(state: &AppState, snapshot: &ConfigSnapshot) -> SettingsResponse {
    let mut response = settings_response(
        snapshot,
        state.demo_mode,
        state.agent_connections.latest(),
        update_check_status(state, snapshot),
        crate::usage_report::status(state, snapshot).await,
    );
    response.external_search_model = state.model_setup.external_report();
    response
}

/// Read from the instance state file beside the registry, where the update
/// check writes it.
fn update_check_status(
    state: &AppState,
    snapshot: &ConfigSnapshot,
) -> crate::update_check::UpdateCheckStatus {
    crate::update_check::status(
        snapshot,
        &crate::instance_state::InstanceStateStore::beside_registry(state.vault_registry.path()),
        &crate::config::version_string(),
    )
}

/// Save settings for an admin, or for an agent whose key is that high.
/// `arrives` is how the request that asks would arrive under other rules, so
/// that no save shuts out whoever makes it.
pub async fn save(
    state: &AppState,
    access: &VaultAccess,
    request: PatchSettingsRequest,
    arrives: impl Fn(&ArrivalRules) -> Arrival,
) -> Result<SettingsResponse, SettingsRefusal> {
    access
        .runs_the_instance()
        .map_err(SettingsRefusal::Person)?;
    if access.agent().is_some() {
        let shut = |key: &&String| {
            SETTINGS.iter().any(|(known, ..)| known == key)
                && !RETIRED_SETTINGS.contains(&key.as_str())
                && !A_KEY_CHANGES.contains(&key.as_str())
        };
        let shut: Vec<String> = request.updates.keys().filter(shut).cloned().collect();
        if !shut.is_empty() {
            return Err(SettingsRefusal::NotForAKey(shut));
        }
    }
    if let Some(unknown) = request
        .confirm
        .iter()
        .find(|value| !KNOWN_CONSEQUENCES.contains(&value.as_str()))
    {
        return Err(SettingsRefusal::Validation(vec![FieldError::general(
            format!("'{unknown}' is not a consequence this save can confirm."),
        )]));
    }

    // A save that is refused for another reason asks for no proof.
    let mut proved = false;
    let snapshot = state.runtime_snapshot();
    if asks_for_proof(&snapshot, &request.updates)
        && refusals(&snapshot, &request.updates, &arrives).is_empty()
    {
        let proof = request.proof.clone();
        let proof = state.people.prove_admin(access, proof).await;
        proof.map_err(SettingsRefusal::Person)?;
        proved = true;
    }

    // Every save takes one path. The instance-wide versioning-task lifecycle
    // this used to run for a `HATCHDOOR_GIT_*` change is gone with the legacy
    // single-Vault lane (issue #185); nothing reads those keys per operation
    // now, except `HATCHDOOR_GIT_AUTHOR_NAME`/`_EMAIL`, which the collection
    // lane's Git turns read per turn and therefore need no restart and no
    // lifecycle work here.
    let (plan, saved) = state
        .runtime_config
        .validate_and_save(request.updates.clone(), |snapshot| {
            decide_patch(snapshot, &request, proved, &arrives)
        })?;
    Ok(finish_patch(state, access, plan, &saved).await)
}

/// The single authoritative decision for a save: field validation and the
/// reindex confirmation. Runs inside `RuntimeConfig::validate_and_save`'s
/// critical section, against the snapshot current at the moment of
/// persistence, so two concurrent PATCHes cannot both validate against a
/// snapshot the other has already invalidated (issue #54).
fn decide_patch(
    snapshot: &ConfigSnapshot,
    request: &PatchSettingsRequest,
    proved: bool,
    arrives: &impl Fn(&ArrivalRules) -> Arrival,
) -> Result<PatchPlan, SettingsRefusal> {
    let errors = refusals(snapshot, &request.updates, arrives);
    if !errors.is_empty() {
        return Err(SettingsRefusal::Validation(errors));
    }

    let reindex_changed = reindex_setting_changed(snapshot, &request.updates);
    if reindex_changed && !request.confirmed("reindex") {
        return Err(SettingsRefusal::Confirmation { kind: "reindex" });
    }
    let agent_switch_changed = agent_switch_changes(snapshot, &request.updates);
    // Another save got in between and turned it the other way.
    if asks_for_proof(snapshot, &request.updates) && !proved {
        return Err(SettingsRefusal::Person(Refused::ProofNeeded));
    }

    let differs = |(key, value): &(&String, &String)| {
        let setting = snapshot.setting(key);
        setting.is_some_and(|setting| setting.value != **value)
    };
    let changed = request.updates.iter().filter(differs);
    Ok(PatchPlan {
        reindex_changed,
        agent_switch_changed,
        changed: changed.map(|(key, _)| key.clone()).collect(),
    })
}

/// The tail every successful save shares: request the work the save implies
/// and record it.
async fn finish_patch(
    state: &AppState,
    access: &VaultAccess,
    plan: PatchPlan,
    saved: &ConfigSnapshot,
) -> SettingsResponse {
    if plan.reindex_changed {
        // One Index turn per active Vault through the shared work coordinator,
        // rather than the legacy instance-wide rebuild. Each Vault reports
        // `indexing` for its own turn and keeps answering reads from its
        // previous snapshot until the new one is published.
        request_collection_reindex(state);
    }
    if plan.agent_switch_changed {
        // The write tools just entered or left `tools/list`, or every key
        // stopped working; subscribed MCP clients look again when they hear
        // this. Failure only means nobody is subscribed.
        state.tell_agents();
    }
    // The usage report's install ID follows its setting (ADR-45): created
    // when the save turns the report on, cleared when it turns it off.
    state.usage_report.reconcile();
    if !plan.changed.is_empty()
        && let Err(refused) = (state.people)
            .settings_changed(access, plan.changed, state.runtime_config.clone())
            .await
    {
        error!(?refused, "Could not record a change of settings");
    }
    report(state, saved).await
}

fn reindex_setting_changed(snapshot: &ConfigSnapshot, updates: &BTreeMap<String, String>) -> bool {
    updates
        .iter()
        .any(|(key, value)| is_reindex_setting_changed(snapshot, key, value))
}

/// The two switches over every agent key: whether agents connect at all, and
/// whether they may change notes.
const AGENT_SWITCHES: [&str; 2] = ["HATCHDOOR_MCP_ENABLED", "HATCHDOOR_MCP_WRITE_ENABLED"];

/// Whether this save actually flips one of [`AGENT_SWITCHES`]. Comparing
/// parsed truthiness rather than the raw string keeps a cosmetic rewrite (for
/// example `true` saved over `TRUE`) from asking for proof.
fn agent_switch_changes(snapshot: &ConfigSnapshot, updates: &BTreeMap<String, String>) -> bool {
    AGENT_SWITCHES.iter().any(|key| {
        let Some(value) = updates.get(*key) else {
            return false;
        };
        let current = snapshot
            .setting(key)
            .is_some_and(|setting| crate::runtime_config::is_truthy(&setting.value));
        current != crate::runtime_config::is_truthy(value)
    })
}

/// Whether a save makes a change an admin proves first that it is them for
/// (ADR-58 decision 6): what every key on this server can do, who needs a code,
/// and how people reach it. A shorter or longer sign-in asks for none.
fn asks_for_proof(snapshot: &ConfigSnapshot, updates: &BTreeMap<String, String>) -> bool {
    let as_read = |key: &str, value: &str| match key {
        SECOND_STEP => resolved_choice(key, value),
        HTTPS_ONLY => crate::runtime_config::is_truthy(value).to_string(),
        _ => value.trim().to_string(),
    };
    let changes = |key: &&str| {
        let (Some(value), Some(setting)) = (updates.get(*key), snapshot.setting(key)) else {
            return false;
        };
        as_read(key, value) != as_read(key, &setting.value)
    };
    agent_switch_changes(snapshot, updates)
        || [SECOND_STEP, TRUSTED_PROXY, HTTPS_ONLY].iter().any(changes)
}

/// Everything that keeps `updates` from being saved.
fn refusals(
    snapshot: &ConfigSnapshot,
    updates: &BTreeMap<String, String>,
    arrives: &impl Fn(&ArrivalRules) -> Arrival,
) -> Vec<FieldError> {
    let mut errors = validate_updates(snapshot, updates);
    if errors.is_empty() {
        errors.extend(shuts_the_admin_out(snapshot, updates, arrives));
    }
    errors
}

/// Why the rules for how requests arrive stay as they are. "HTTPS only" is
/// turned on from HTTPS alone (ADR-58 decision 8), and no change of the two may
/// refuse the very request that makes it.
fn shuts_the_admin_out(
    snapshot: &ConfigSnapshot,
    updates: &BTreeMap<String, String>,
    arrives: &impl Fn(&ArrivalRules) -> Arrival,
) -> Option<FieldError> {
    let will_be = |key: &str| match updates.get(key) {
        Some(value) => Some(value.as_str()),
        None => snapshot.setting(key).map(|setting| setting.value.as_str()),
    };
    let before = ArrivalRules::from_snapshot(snapshot).ok()?;
    let after = ArrivalRules::of(will_be(TRUSTED_PROXY)?, will_be(HTTPS_ONLY)?).ok()?;
    if before == after {
        return None;
    }
    if after.https_only && !before.https_only && !arrives(&before).https {
        return Some(FieldError::on(
            HTTPS_ONLY,
            "To turn this on, open Hatchdoor at its https:// address first. That way you can't \
             lock yourself out.",
        ));
    }
    if crate::door::lets_in(&after, &arrives(&after), false) {
        return None;
    }
    Some(FieldError::on(
        TRUSTED_PROXY,
        if after.https_only {
            "\"HTTPS only\" is on, and with this address Hatchdoor can't see that you use HTTPS. \
             It would lock you out, so nothing was saved."
        } else {
            "With this address Hatchdoor would see you come from outside without HTTPS, and refuse \
             you. So nothing was saved. Make the proxy send X-Forwarded-Proto first."
        },
    ))
}

fn is_reindex_setting_changed(snapshot: &ConfigSnapshot, key: &str, value: &str) -> bool {
    SETTINGS.iter().any(|(known, class, _)| {
        key == *known
            && *class == "reindex"
            && snapshot
                .setting(key)
                .is_some_and(|setting| setting.value != value)
    })
}

fn setting_rows(snapshot: &ConfigSnapshot) -> Vec<SettingResponse> {
    SETTINGS
        .iter()
        .filter_map(|&(key, class, kind)| {
            let setting = snapshot.setting(key)?;
            let locked = if key == "HATCHDOOR_GIT_BRANCH" {
                Some("never")
            } else if setting.pinned {
                Some("environment")
            } else {
                None
            };
            let secret = kind == "secret";
            // A switch reaches the page as the value the server acts on, so
            // `1`, `yes` or `on` pinned by `.env` reads as On (#581).
            let value = if kind == "switch" {
                crate::runtime_config::is_truthy(&setting.value).to_string()
            } else if kind == "choice" {
                resolved_choice(key, &setting.value)
            } else {
                setting.value.clone()
            };
            Some(SettingResponse {
                key,
                value: (!secret).then_some(value),
                configured: secret.then(|| !setting.value.trim().is_empty()),
                source: match setting.source {
                    SettingSource::Environment => "environment",
                    SettingSource::Stored => "stored",
                    SettingSource::Default => "default",
                },
                locked,
                class,
                kind,
            })
        })
        .collect()
}

fn settings_response(
    snapshot: &ConfigSnapshot,
    demo_mode: bool,
    last_agent: Option<crate::instance_state::AgentConnection>,
    update_check: crate::update_check::UpdateCheckStatus,
    usage_report: crate::usage_report::UsageReportStatus,
) -> SettingsResponse {
    let mut settings = setting_rows(snapshot);

    // Not a live-applicable setting at all (it is boot-only: AppConfig reads
    // it once from the environment and it shapes the whole server's write
    // posture), so it never goes through RuntimeConfig/validate_updates. It
    // is surfaced here purely so the page can report it as locked, for a
    // reason distinct from both "environment" (a live setting pinned by
    // .env) and "never" (HATCHDOOR_GIT_BRANCH's fixed-by-checkout case).
    settings.push(SettingResponse {
        key: "HATCHDOOR_DEMO_MODE",
        value: Some(demo_mode.to_string()),
        configured: None,
        source: "environment",
        locked: Some("demo"),
        class: "instant",
        kind: "switch",
    });

    SettingsResponse {
        settings,
        last_agent,
        update_check,
        usage_report,
        external_search_model: None,
    }
}

/// Why a save of a retired key is refused, naming it as retired.
fn retired_setting_message(key: &str) -> &'static str {
    if key == "HATCHDOOR_EXCLUDE" {
        "This setting is retired and has no effect: each Vault keeps its own exclusion patterns."
    } else {
        "This setting is retired and has no effect: each Vault keeps its own Git settings."
    }
}

fn validate_updates(
    snapshot: &ConfigSnapshot,
    updates: &BTreeMap<String, String>,
) -> Vec<FieldError> {
    let mut errors = Vec::new();
    for (key, value) in updates {
        // Refused before any other check, so no value of a retired key is
        // ever stored or queues a reindex (#644).
        if RETIRED_SETTINGS.contains(&key.as_str()) {
            errors.push(FieldError::on(key, retired_setting_message(key)));
            continue;
        }
        let Some((_, _, kind)) = SETTINGS.iter().find(|(known, ..)| known == key) else {
            errors.push(FieldError::on(key, "This setting is not available."));
            continue;
        };
        if snapshot.setting(key).is_some_and(|setting| setting.pinned) {
            errors.push(FieldError::on(
                key,
                "This value is managed by your .env file.",
            ));
            continue;
        }
        if key == SIGN_IN_DAYS {
            if crate::people::days(value).is_none() {
                errors.push(FieldError::on(
                    key,
                    format!("Pick a number from 1 to {LONGEST_SIGN_IN_DAYS}."),
                ));
            }
        } else if *kind == "number" {
            match value.trim().parse::<u64>() {
                Ok(number) if number > 0 => {
                    if matches!(
                        key.as_str(),
                        "HATCHDOOR_MAX_ATTACHMENT_BYTES" | "HATCHDOOR_MCP_MAX_BASE64_BYTES"
                    ) && number > MAX_IN_MEMORY_UPLOAD_BYTES
                    {
                        errors.push(FieldError::on(key, "Choose 512 MB or less: uploads are held in memory while Hatchdoor writes them."));
                    }
                }
                _ => errors.push(FieldError::on(
                    key,
                    "Enter a whole number greater than zero.",
                )),
            }
        }
        if key == TRUSTED_PROXY && ArrivalRules::of(value, "false").is_err() {
            errors.push(FieldError::on(
                key,
                "Type an address in numbers, such as 172.20.0.2.",
            ));
        }
        if key == "HATCHDOOR_PUBLIC_URL" && crate::mcp::config::parse_public_url(value).is_err() {
            errors.push(FieldError::on(
                key,
                "Enter a full address starting with http:// or https://, such as https://notes.example.com, or leave it empty.",
            ));
        }
        if *kind == "switch" && !matches!(value.trim(), "true" | "false") {
            errors.push(FieldError::on(key, "Choose on or off."));
        }
        if *kind == "choice" && !choices_of(key).contains(&value.trim()) {
            errors.push(FieldError::on(
                key,
                format!("Choose one of: {}.", choices_of(key).join(", ")),
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests;
