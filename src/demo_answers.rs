//! What a visitor to a public demo reads of the instance itself (ADR-63
//! decisions 6 and 7).
//!
//! With a demo person, the Settings pages answer a visitor as they do that
//! person. Every such answer passes through here first, and only what is
//! marked below gets out. A new field is left out until somebody marks it,
//! and so is every answer of a route that has no marks at all.
//!
//! What is left out on purpose is named beside it, under [`HIDDEN`], so that
//! the page can say so.

use axum::Json;
use axum::body::to_bytes;
use axum::extract::{MatchedPath, Request};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};

use crate::vault_read::VaultParticipant;
use Mark::{Fields, Hidden, Safe, Settings, TextOr};

/// Where an object names those of its fields that a demo hides.
pub const HIDDEN: &str = "hidden_in_a_demo";

/// What happens to one field. For a list it is said of each thing in it.
#[derive(Clone, Copy, Debug)]
enum Mark {
    /// A visitor reads it. Only a plain value: an object needs its own marks.
    Safe,
    /// A folder of the server, or a network address that is not the visitor's.
    Hidden,
    Fields(Marks),
    /// A word, or an object with these fields.
    TextOr(Marks),
    /// One row of the instance settings, which [`SHOWN_SETTINGS`] and
    /// [`HIDDEN_SETTINGS`] mark by key.
    Settings,
}

type Marks = &'static [(&'static str, Mark)];

/// The settings a visitor reads with their value.
const SHOWN_SETTINGS: &[&str] = &[
    "HATCHDOOR_ARCHIVE_PREFIX",
    "HATCHDOOR_DEMO_MODE",
    "HATCHDOOR_EMBED_LAYERS",
    "HATCHDOOR_EXCLUDE",
    "HATCHDOOR_GIT_AUTHOR_EMAIL",
    "HATCHDOOR_GIT_AUTHOR_NAME",
    "HATCHDOOR_GIT_BRANCH",
    "HATCHDOOR_GIT_DEBOUNCE_SECONDS",
    "HATCHDOOR_GIT_SYNC_ENABLED",
    "HATCHDOOR_HTTPS_ONLY",
    "HATCHDOOR_MAX_ATTACHMENT_BYTES",
    "HATCHDOOR_MCP_ENABLED",
    "HATCHDOOR_MCP_MAX_BASE64_BYTES",
    "HATCHDOOR_MCP_RATE_LIMITS_ENABLED",
    "HATCHDOOR_MCP_WRITE_ENABLED",
    "HATCHDOOR_NOTE_WIDTH",
    "HATCHDOOR_SECOND_STEP",
    "HATCHDOOR_SIDEBAR_CHANGED_ON_DISK",
    "HATCHDOOR_SIDEBAR_RECENTLY_VIEWED",
    "HATCHDOOR_SIGN_IN_DAYS",
    "HATCHDOOR_UPDATE_CHECK_ENABLED",
    "HATCHDOOR_USAGE_REPORT_ENABLED",
];

/// The settings a visitor reads without their value: an address, or a way in
/// to a Git server.
const HIDDEN_SETTINGS: &[&str] = &[
    "HATCHDOOR_GIT_HTTPS_TOKEN",
    "HATCHDOOR_GIT_HTTPS_USERNAME",
    "HATCHDOOR_MCP_ALLOWED_ORIGINS",
    "HATCHDOOR_PUBLIC_URL",
    "HATCHDOOR_TRUSTED_PROXY",
];

const SETTING: Marks = &[
    ("key", Safe),
    ("value", Safe),
    ("configured", Safe),
    ("source", Safe),
    ("locked", Safe),
    ("class", Safe),
    ("kind", Safe),
];

const PERSON: Marks = &[("id", Safe), ("sign_in_name", Safe), ("admin", Safe)];

/// `GET /api/v1/session`
const SESSION: Marks = &[
    ("state", Safe),
    ("person", Fields(PERSON)),
    ("sign_in_days", Safe),
];

/// `GET /api/settings`
const SETTINGS: Marks = &[
    ("settings", Settings),
    (
        "last_agent",
        Fields(&[("name", Safe), ("connected_at", Safe)]),
    ),
    (
        "update_check",
        Fields(&[
            ("enabled", Safe),
            ("checked_at", Safe),
            (
                "update_available",
                Fields(&[("version", Safe), ("release_url", Safe)]),
            ),
        ]),
    ),
    (
        "usage_report",
        Fields(&[
            ("enabled", Safe),
            ("install_id", Safe),
            ("report", Safe),
            ("last_sent_at", Safe),
        ]),
    ),
    (
        "external_search_model",
        Fields(&[("model", Safe), ("address", Hidden), ("note", Safe)]),
    ),
];

const VAULT_AND_NAME: Marks = &[("vault_id", Safe), ("name", Safe)];

const HOME_FOLDERS: Marks = &[
    ("ready", Safe),
    ("to_add", Hidden),
    ("in_the_way", Fields(VAULT_AND_NAME)),
];

/// `GET /api/v1/security`
const SECURITY: Marks = &[
    ("as_of", Safe),
    (
        "events",
        Fields(&[
            ("at", Safe),
            ("what", Safe),
            ("by", Safe),
            ("person", Safe),
            ("key", Safe),
            ("service", Safe),
            ("tries", Safe),
            ("is_new", Safe),
        ]),
    ),
    (
        "wrong_tries",
        Fields(&[
            ("passwords", Safe),
            ("codes", Safe),
            ("agent_keys", Safe),
            ("links", Safe),
            ("made_to_wait", Safe),
            ("plain_http", Safe),
            (
                "names",
                Fields(&[
                    ("person_id", Safe),
                    ("sign_in_name", Safe),
                    ("has_code", Safe),
                    ("tries", Safe),
                    ("lately", Safe),
                ]),
            ),
            ("nobody", Safe),
            ("nobody_lately", Safe),
        ]),
    ),
    ("guessing_from", Safe),
    ("without_a_code", Safe),
    ("agent_keys", Safe),
    (
        "token_from_2x",
        Fields(&[("ends_at", Safe), ("yours", Safe)]),
    ),
    ("home_folders", Fields(HOME_FOLDERS)),
    (
        "service",
        Fields(&[
            ("name", Safe),
            ("address", Hidden),
            ("client_id", Safe),
            ("strong_words", Safe),
            ("direct", Safe),
            ("set_on_server", Safe),
            ("people", Safe),
            ("only_way_in", Safe),
        ]),
    ),
    ("an_admin_has_a_password", Safe),
    ("shipped_strong_words", Safe),
    (
        "arrival",
        Fields(&[
            // The visitor's own: `SeenArrival::for_a_visitor` sees to that.
            ("address", Safe),
            ("at_home", Safe),
            ("https", Safe),
            ("proxy", Hidden),
            ("proxy_is_named", Safe),
            ("claimed_address", Hidden),
        ]),
    ),
    ("settings", Settings),
    ("public_url", Hidden),
    ("public_demo", Fields(&[("on", Safe), ("person", Safe)])),
];

/// `GET /api/v1/security/demo`
const PUBLIC_DEMO: Marks = &[
    ("demo", Safe),
    ("agents_can_connect", Safe),
    ("two_way_vaults", Fields(VAULT_AND_NAME)),
    (
        "vaults",
        Fields(&[
            ("vault_id", Safe),
            ("name", Safe),
            ("enabled", Safe),
            ("notes", Safe),
            ("demoted_notes", Safe),
        ]),
    ),
    ("person_id", Safe),
    ("named_on_server", Safe),
    ("nobody_has_that_name", Safe),
    (
        "people",
        Fields(&[
            ("id", Safe),
            ("sign_in_name", Safe),
            ("admin", Safe),
            ("joined", Safe),
            ("reads", Safe),
            ("agent_keys", Safe),
            ("an_agent_key", Safe),
            ("devices", Safe),
            ("a_device", Safe),
        ]),
    ),
    ("groups", Safe),
    ("service", Safe),
];

const KEY: Marks = &[
    ("id", Safe),
    ("person_id", Safe),
    ("name", Safe),
    ("level", Safe),
    ("vaults", TextOr(&[("picked", Safe)])),
    ("made_at", Safe),
    ("made_by", Safe),
    ("ends_at", Safe),
    ("ended", Safe),
    ("last_used_at", Safe),
    ("from_2x", Safe),
];

const TIE: Marks = &[("service", Safe), ("account", Safe), ("waiting", Safe)];

/// `GET /api/v1/me`. Notices are for the person, so a visitor gets none, and
/// they have no marks.
const OWN_PAGE: Marks = &[
    ("sign_in_name", Safe),
    ("admin", Safe),
    ("other_admins", Safe),
    ("home_folders", Fields(HOME_FOLDERS)),
    ("password", Fields(&[("changed_at", Safe)])),
    ("authenticator", Fields(&[("added_at", Safe)])),
    ("tie", Fields(TIE)),
    ("sign_in_service", Safe),
    ("code_needed", Safe),
    ("proved_until", Safe),
    (
        "sign_ins",
        Fields(&[
            ("id", Safe),
            ("this_device", Safe),
            ("device", Safe),
            ("address", Hidden),
            ("place", Safe),
            ("way_in", Safe),
            ("signed_in_at", Safe),
            ("last_used_at", Safe),
            ("kept", Safe),
            ("ends_at", Safe),
        ]),
    ),
    ("agent_keys", Fields(KEY)),
    ("notices", Fields(&[])),
    (
        "agents",
        Fields(&[("connect", Safe), ("change_notes", Safe)]),
    ),
];

/// `GET /api/v1/people`
const PEOPLE: Marks = &[
    (
        "people",
        Fields(&[
            ("id", Safe),
            ("sign_in_name", Safe),
            ("admin", Safe),
            ("you", Safe),
            ("invite", Fields(&[("ends_at", Safe), ("ran_out", Safe)])),
            (
                "reset_link",
                Fields(&[("ends_at", Safe), ("made_on_server", Safe)]),
            ),
            ("signs_in_with", Safe),
            ("tie", Fields(TIE)),
            ("code_optional", Safe),
            ("agent_keys", Fields(KEY)),
            ("demo_person", Safe),
        ]),
    ),
    (
        "groups",
        Fields(&[("id", Safe), ("name", Safe), ("people", Safe)]),
    ),
];

/// The words of a fault can name a folder or an address. Its code says which
/// fault it is.
const FAULT: Marks = &[
    ("code", Safe),
    ("message", Hidden),
    ("retryable", Safe),
    (
        "detail",
        Fields(&[
            ("kind", Safe),
            ("paths", Safe),
            ("total", Safe),
            ("ahead", Safe),
        ]),
    ),
];

const SOMEONE: Marks = &[("person_id", Safe), ("sign_in_name", Safe), ("you", Safe)];

const VAULT: Marks = &[
    ("vault_id", Safe),
    ("name", Safe),
    ("enabled", Safe),
    (
        "source",
        Fields(&[
            ("type", Safe),
            ("path", Hidden),
            ("repository_path", Hidden),
            ("repository_url", Hidden),
            ("branch", Safe),
            // Inside the repository, not on the server.
            ("vault_subdirectory", Safe),
            ("mode", Safe),
            ("poll_interval_secs", Safe),
        ]),
    ),
    ("downloaded", Safe),
    ("exclude_patterns", Safe),
    ("credential_configured", Safe),
    ("archive_folder", Safe),
    (
        "commit_identity",
        Fields(&[("name", Safe), ("email", Safe)]),
    ),
    ("activation", Safe),
    ("local_content", Safe),
    ("search", Safe),
    ("index_turn", Safe),
    ("git", Safe),
    ("last_checked_at", Safe),
    ("next_attempt_at", Safe),
    ("watcher", Safe),
    (
        "capabilities",
        Fields(&[
            ("browse", Safe),
            ("search", Safe),
            ("mutate", Safe),
            ("pull", Safe),
            ("push", Safe),
            ("retry", Safe),
            ("commit", Safe),
            ("sync", Safe),
            ("publish_recovery", Safe),
        ]),
    ),
    ("activation_error", Fields(FAULT)),
    ("search_error", Fields(FAULT)),
    ("git_error", Fields(FAULT)),
    ("watcher_error", Fields(FAULT)),
    (
        "recovery_branch",
        Fields(&[
            ("branch", Safe),
            ("published_commit", Safe),
            ("conflicting_commit", Safe),
            ("published_at", Safe),
            ("error", Fields(FAULT)),
        ]),
    ),
    ("link_style", Safe),
    ("link_path_form", Safe),
    (
        "access",
        Fields(&[
            ("level", Safe),
            ("manages", Safe),
            ("owner", Fields(SOMEONE)),
            (
                "shared_with",
                Fields(&[
                    ("person_id", Safe),
                    ("sign_in_name", Safe),
                    ("you", Safe),
                    ("joined", Safe),
                    ("level", Safe),
                    ("group_id", Safe),
                    ("name", Safe),
                    (
                        "people",
                        Fields(&[
                            ("person_id", Safe),
                            ("sign_in_name", Safe),
                            ("you", Safe),
                            ("joined", Safe),
                        ]),
                    ),
                ]),
            ),
        ]),
    ),
];

/// `GET /api/v1/vaults`
const VAULTS: Marks = &[
    ("registry_revision", Safe),
    ("collection_revision", Safe),
    ("vaults", Fields(VAULT)),
    ("unreadable_vaults", Fields(VAULT)),
    (
        "recovery",
        Fields(&[("code", Safe), ("kind", Safe), ("message", Hidden)]),
    ),
    ("demo_mode", Safe),
];

/// `GET /api/v1/removed-vaults`
const REMOVED_VAULTS: Marks = &[
    ("registry_revision", Safe),
    (
        "vaults",
        Fields(&[
            ("vault_id", Safe),
            ("name", Safe),
            ("removed_at", Safe),
            (
                "owner",
                Fields(&[("person_id", Safe), ("sign_in_name", Safe)]),
            ),
            ("folder", Hidden),
            ("folder_present", Safe),
        ]),
    ),
];

/// A no, in the form each of these routes has for it.
const REFUSAL: Marks = &[
    ("code", Safe),
    ("error", Safe),
    ("message", Safe),
    ("field", Safe),
    ("vault_id", Safe),
    ("retryable", Safe),
];

fn marks_of(route: &str) -> Option<Marks> {
    Some(match route {
        "/api/v1/session" => SESSION,
        "/api/settings" => SETTINGS,
        "/api/v1/security" => SECURITY,
        "/api/v1/security/news" => &[("news", Safe)],
        "/api/v1/security/demo" => PUBLIC_DEMO,
        "/api/v1/me" => OWN_PAGE,
        "/api/v1/people" => PEOPLE,
        "/api/v1/vaults" => VAULTS,
        "/api/v1/removed-vaults" => REMOVED_VAULTS,
        _ => return None,
    })
}

/// What a visitor gets of `answer`, and into `unmarked` the fields that are
/// not in it because nobody marked them.
fn for_a_visitor(answer: Value, marks: Marks, unmarked: &mut Vec<String>) -> Value {
    kept(answer, Fields(marks), "", unmarked).unwrap_or(Value::Null)
}

fn kept(value: Value, mark: Mark, place: &str, unmarked: &mut Vec<String>) -> Option<Value> {
    match (value, mark) {
        (Value::Null, _) => Some(Value::Null),
        (Value::Array(items), mark) => Some(Value::Array(
            items
                .into_iter()
                .filter_map(|item| kept(item, mark, place, unmarked))
                .collect(),
        )),
        (Value::Object(row), Settings) => kept_setting(row, place, unmarked),
        (Value::Object(object), Fields(marks) | TextOr(marks)) => {
            Some(kept_fields(object, marks, place, unmarked))
        }
        (value @ (Value::Bool(_) | Value::Number(_) | Value::String(_)), Safe) => Some(value),
        (value @ Value::String(_), TextOr(_)) => Some(value),
        (_, _) => {
            unmarked.push(place.to_string());
            None
        }
    }
}

fn kept_fields(
    object: Map<String, Value>,
    marks: Marks,
    place: &str,
    unmarked: &mut Vec<String>,
) -> Value {
    let mut left = Map::new();
    let mut hidden = Vec::new();
    for (name, value) in object {
        let place = format!("{place}/{name}");
        match marks.iter().find(|(marked, _)| *marked == name) {
            None => unmarked.push(place),
            // That there is none gives nothing away, and the page says so.
            Some((_, Hidden)) if !is_nothing(&value) => hidden.push(Value::String(name)),
            Some((_, mark)) => {
                let mark = if matches!(mark, Hidden) { Safe } else { *mark };
                if let Some(value) = kept(value, mark, &place, unmarked) {
                    left.insert(name, value);
                }
            }
        }
    }
    if !hidden.is_empty() {
        left.insert(HIDDEN.to_string(), Value::Array(hidden));
    }
    Value::Object(left)
}

fn kept_setting(
    mut row: Map<String, Value>,
    place: &str,
    unmarked: &mut Vec<String>,
) -> Option<Value> {
    let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
    let is_hidden = HIDDEN_SETTINGS.contains(&key);
    if !is_hidden && !SHOWN_SETTINGS.contains(&key) {
        unmarked.push(format!("{place}/{key}"));
        return None;
    }
    let hides = is_hidden && row.get("value").is_some_and(|value| !is_nothing(value));
    if hides {
        row.remove("value");
    }
    let mut left = kept_fields(row, SETTING, place, unmarked);
    if hides {
        left[HIDDEN] = Value::Array(vec![Value::from("value")]);
    }
    Some(left)
}

fn is_nothing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// Middleware around every Settings answer of a demo with a demo person.
pub(crate) async fn marked_alone(request: Request, next: Next) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|route| route.as_str().to_string())
        .unwrap_or_default();
    let (mut parts, body) = next.run(request).await.into_parts();
    let marks = if parts.status.is_success() {
        marks_of(&route)
    } else {
        Some(REFUSAL)
    };
    let answer = to_bytes(body, usize::MAX)
        .await
        .ok()
        .and_then(|body| serde_json::from_slice::<Value>(&body).ok());
    let (Some(marks), Some(answer)) = (marks, answer) else {
        tracing::error!(
            route,
            "A demo gives no visitor this answer: nothing in it is marked"
        );
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut unmarked = Vec::new();
    let answer = for_a_visitor(answer, marks, &mut unmarked);
    if !unmarked.is_empty() {
        tracing::debug!(route, ?unmarked, "A demo left out what nobody marked");
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    (parts.status, parts.headers, Json(answer)).into_response()
}

/// Why something cannot be read can name a folder or an address of the server,
/// such as the search model's.
const NO_REASON: &str = "This can't be read right now.";

/// Middleware around the reads of a demo's Vaults, with somebody picked or
/// nobody. A failure of the server keeps its code and not its reason. What is
/// wrong with the request itself is still said.
pub(crate) async fn without_reasons(request: Request, next: Next) -> Response {
    let answer = next.run(request).await;
    if !answer.status().is_server_error() {
        return answer;
    }
    let (mut parts, body) = answer.into_parts();
    let refusal = to_bytes(body, usize::MAX)
        .await
        .ok()
        .and_then(|body| serde_json::from_slice::<Value>(&body).ok());
    let Some(Value::Object(mut refusal)) = refusal else {
        return parts.status.into_response();
    };
    for reason in ["message", "error"] {
        if refusal.contains_key(reason) {
            refusal.insert(reason.to_string(), NO_REASON.into());
        }
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    (parts.status, parts.headers, Json(refusal)).into_response()
}

/// The same for the Vaults that sat out a read which did answer.
pub(crate) fn drop_reasons(participants: &mut [VaultParticipant]) {
    for error in participants
        .iter_mut()
        .filter_map(|each| each.error.as_mut())
    {
        error.message = NO_REASON.to_string();
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// The fields of `answer`, as `route` gives it, that have no mark.
    pub(crate) fn unmarked_in(route: &str, answer: &Value) -> Vec<String> {
        let mut unmarked = Vec::new();
        for_a_visitor(
            answer.clone(),
            marks_of(route).expect("a route with marks"),
            &mut unmarked,
        );
        unmarked
    }

    /// What a visitor gets of `answer` as `route` gives it.
    pub(crate) fn shown(route: &str, answer: &Value) -> Value {
        let marks = marks_of(route).expect("a route with marks");
        for_a_visitor(answer.clone(), marks, &mut Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const HERE: Marks = &[
        ("name", Safe),
        ("folder", Hidden),
        ("inside", Fields(&[("count", Safe)])),
        ("reaches", TextOr(&[("picked", Safe)])),
    ];

    fn shown(answer: Value) -> (Value, Vec<String>) {
        let mut unmarked = Vec::new();
        let left = for_a_visitor(answer, HERE, &mut unmarked);
        (left, unmarked)
    }

    #[test]
    fn a_field_nobody_marked_is_left_out_wherever_it_is() {
        let (left, unmarked) = shown(json!({
            "name": "Family",
            "added": "/srv/new",
            "inside": { "count": 2, "added": 1 },
        }));
        assert_eq!(left, json!({ "name": "Family", "inside": { "count": 2 } }));
        assert_eq!(unmarked, ["/added", "/inside/added"]);
    }

    /// A value that turns into something richer than its mark says is new too.
    #[test]
    fn an_object_where_a_plain_value_is_marked_is_left_out() {
        let (left, unmarked) = shown(json!({ "name": { "secret": "/srv" }, "inside": "/srv" }));
        assert_eq!(left, json!({}));
        assert_eq!(unmarked, ["/inside", "/name"]);
    }

    #[test]
    fn a_hidden_field_is_named_and_an_empty_one_stays() {
        let (left, _) = shown(json!({ "name": "Family", "folder": "/srv/family" }));
        assert_eq!(left, json!({ "name": "Family", HIDDEN: ["folder"] }));
        let (left, _) = shown(json!({ "folder": null }));
        assert_eq!(left, json!({ "folder": null }));
    }

    #[test]
    fn a_word_or_an_object_takes_either_form() {
        let (left, _) = shown(json!({ "reaches": "every" }));
        assert_eq!(left, json!({ "reaches": "every" }));
        let (left, _) = shown(json!({ "reaches": { "picked": ["a"], "added": 1 } }));
        assert_eq!(left, json!({ "reaches": { "picked": ["a"] } }));
    }

    #[test]
    fn a_setting_nobody_marked_is_no_row() {
        let answer = json!({ "settings": [
            { "key": "HATCHDOOR_HTTPS_ONLY", "value": "true" },
            { "key": "HATCHDOOR_TRUSTED_PROXY", "value": "172.18.0.5" },
            { "key": "HATCHDOOR_ADDED", "value": "/srv" },
        ]});
        let left = test_support::shown("/api/settings", &answer);
        assert_eq!(
            left,
            json!({ "settings": [
                { "key": "HATCHDOOR_HTTPS_ONLY", "value": "true" },
                { "key": "HATCHDOOR_TRUSTED_PROXY", HIDDEN: ["value"] },
            ]})
        );
    }
}
