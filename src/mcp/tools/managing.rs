//! The tools for an owner's and an admin's work besides the Vault controls in
//! `read` (ADR-59 decision 3): who has access to a Vault, the people, the
//! groups, their agent keys, removed Vaults and the settings.
//!
//! Every one calls the core the web app calls, as whoever [`VaultAccess`]
//! names, and that core decides. The gate here only refuses a key that is too
//! low for a tool whatever it is asked about.
//!
//! No tool makes or unmakes an admin, deletes the files of a Vault, lists the
//! folders of the server or reads the activity record.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::super::config::McpConfig;
use super::super::protocol::JsonRpcFailure;
use super::read::{management_result, management_vault_id, parse, vault_id_schema};
use super::{read_only_tool_annotations, write_tool_annotations};
use crate::app_state::AppState;
use crate::arrival::Arrival;
use crate::mcp::results;
use crate::people::{
    Caller, Doer, Holder, KeyChange, KeyLevel, KeyVaults, Level, NewKey, OneTimeLink, Refused,
    VaultAccess,
};
use crate::settings::{self, PatchSettingsRequest, SettingsRefusal};
use crate::vault_error::VaultOperationError;
use crate::vault_management::{
    GroupChange, SharingRefused, VaultCollectionManagement, add_group, add_person, change_group,
    remove_person, rename_person,
};

const AT_MANAGE: [&str; 3] = ["list_people", "share_vault", "stop_sharing_vault"];

const AT_ADMIN: [&str; 21] = [
    "add_person",
    "rename_person",
    "remove_person",
    "make_invite_link",
    "make_reset_link",
    "cancel_reset_link",
    "remove_authenticator",
    "remove_outside_account",
    "add_group",
    "rename_group",
    "remove_group",
    "add_person_to_group",
    "remove_person_from_group",
    "make_agent_key",
    "change_agent_key",
    "cancel_agent_key",
    "give_vault",
    "list_removed_vaults",
    "bring_back_vault",
    "get_settings",
    "change_settings",
];

/// What a key needs for one of these tools, or `None` for a name that is none
/// of them.
pub(super) fn level_for(name: &str) -> Option<KeyLevel> {
    if AT_MANAGE.contains(&name) {
        Some(KeyLevel::Manage)
    } else if AT_ADMIN.contains(&name) {
        Some(KeyLevel::Admin)
    } else {
        None
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShareArgs {
    vault_id: String,
    person_id: Option<String>,
    group_id: Option<String>,
    level: Level,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopSharingArgs {
    vault_id: String,
    person_id: Option<String>,
    group_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddPersonArgs {
    sign_in_name: String,
    #[serde(default)]
    group_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenamePersonArgs {
    person_id: String,
    sign_in_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonArgs {
    person_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddGroupArgs {
    name: String,
    #[serde(default)]
    person_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameGroupArgs {
    group_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupArgs {
    group_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupPersonArgs {
    group_id: String,
    person_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MakeKeyArgs {
    person_id: String,
    name: String,
    level: KeyLevel,
    vaults: KeyVaults,
    ends_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeKeyArgs {
    person_id: String,
    key_id: String,
    name: Option<String>,
    level: Option<KeyLevel>,
    vaults: Option<KeyVaults>,
    /// `null` takes the end date away.
    #[serde(default, deserialize_with = "crate::people::sent")]
    ends_at: Option<Option<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyArgs {
    person_id: String,
    key_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GiveVaultArgs {
    vault_id: String,
    person_id: String,
    expected_registry_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BringBackArgs {
    vault_id: String,
    expected_registry_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeSettingsArgs {
    settings: BTreeMap<String, String>,
    #[serde(default)]
    confirm_reindex: bool,
}

/// Runs one of the tools [`level_for`] knows. Writes are on.
pub(super) async fn dispatch(
    state: AppState,
    access: VaultAccess,
    name: &str,
    arguments: Value,
    config: &McpConfig,
) -> Result<Value, JsonRpcFailure> {
    let by = match access.doer() {
        Ok(by) => by.clone(),
        Err(refused) => return done(Err(refused)),
    };
    let caller = Caller::default();
    match name {
        "list_people" => {
            let NoArgs {} = parse(name, arguments)?;
            answer(state.people.list(by).await)
        }
        "share_vault" => {
            let args: ShareArgs = parse(name, arguments)?;
            let holder = holder(args.person_id, args.group_id)?;
            let vault_id = match management_vault_id(&args.vault_id) {
                Ok(vault_id) => vault_id,
                Err(error) => return management_result::<results::DoneResult>(Err(error)),
            };
            let core = VaultCollectionManagement::new(&state, access);
            shared(core.share(vault_id, holder, args.level).await)
        }
        "stop_sharing_vault" => {
            let args: StopSharingArgs = parse(name, arguments)?;
            let holder = holder(args.person_id, args.group_id)?;
            let vault_id = match management_vault_id(&args.vault_id) {
                Ok(vault_id) => vault_id,
                Err(error) => return management_result::<results::DoneResult>(Err(error)),
            };
            let core = VaultCollectionManagement::new(&state, access);
            shared(core.stop_sharing(vault_id, holder).await)
        }
        "add_person" => {
            let args: AddPersonArgs = parse(name, arguments)?;
            let added = add_person(&state, by, args.sign_in_name, args.group_ids, caller).await;
            answer(added.map(|added| results::AddPersonResult {
                person_id: added.id,
                sign_in_name: added.sign_in_name,
                invite: link(config, &added.invite),
            }))
        }
        "rename_person" => {
            let args: RenamePersonArgs = parse(name, arguments)?;
            done(rename_person(&state, by, args.person_id, args.sign_in_name, caller).await)
        }
        "remove_person" => {
            let args: PersonArgs = parse(name, arguments)?;
            let removed = remove_person(&state, by, args.person_id, None, caller).await;
            done(removed)
        }
        "make_invite_link" => {
            let args: PersonArgs = parse(name, arguments)?;
            let made = state.people.invite_again(by, args.person_id, caller).await;
            answer(made.map(|made| link(config, &made)))
        }
        "make_reset_link" => {
            let args: PersonArgs = parse(name, arguments)?;
            let people = &state.people;
            let made = people.make_reset_link(by, args.person_id, None, caller);
            answer(made.await.map(|made| link(config, &made)))
        }
        "cancel_reset_link" => {
            let args: PersonArgs = parse(name, arguments)?;
            let people = &state.people;
            done(people.cancel_reset_link(by, args.person_id, caller).await)
        }
        "remove_authenticator" => {
            let args: PersonArgs = parse(name, arguments)?;
            let people = &state.people;
            let removed = people.remove_authenticator(by, args.person_id, None, caller);
            done(removed.await)
        }
        "remove_outside_account" => {
            let args: PersonArgs = parse(name, arguments)?;
            let people = &state.people;
            done(people.untie_person(by, args.person_id, None, caller).await)
        }
        "add_group" => {
            let args: AddGroupArgs = parse(name, arguments)?;
            let added = add_group(&state, by, args.name, args.person_ids, caller).await;
            answer(added.map(|added| results::AddGroupResult {
                group_id: added.id,
                name: added.name,
            }))
        }
        "rename_group" => {
            let args: RenameGroupArgs = parse(name, arguments)?;
            let change = GroupChange::Rename(args.name);
            done(change_group(&state, by, args.group_id, change, caller).await)
        }
        "remove_group" => {
            let args: GroupArgs = parse(name, arguments)?;
            done(change_group(&state, by, args.group_id, GroupChange::Remove, caller).await)
        }
        "add_person_to_group" => {
            let args: GroupPersonArgs = parse(name, arguments)?;
            let change = GroupChange::PutIn(args.person_id);
            done(change_group(&state, by, args.group_id, change, caller).await)
        }
        "remove_person_from_group" => {
            let args: GroupPersonArgs = parse(name, arguments)?;
            let change = GroupChange::TakeOut(args.person_id);
            done(change_group(&state, by, args.group_id, change, caller).await)
        }
        "make_agent_key" => make_agent_key(&state, by, arguments, config).await,
        "change_agent_key" => {
            let args: ChangeKeyArgs = parse(name, arguments)?;
            let change = KeyChange {
                name: args.name,
                level: args.level,
                vaults: args.vaults,
                ends_at: args.ends_at,
            };
            let people = &state.people;
            let changed = people.change_key(by, args.person_id, args.key_id, change, None, caller);
            done(keys_changed(&state, changed.await))
        }
        "cancel_agent_key" => {
            let args: KeyArgs = parse(name, arguments)?;
            let people = &state.people;
            let cancelled = people.cancel_key(by, args.person_id, args.key_id, caller);
            done(keys_changed(&state, cancelled.await))
        }
        "give_vault" => {
            let args: GiveVaultArgs = parse(name, arguments)?;
            let vault_id = match management_vault_id(&args.vault_id) {
                Ok(vault_id) => vault_id,
                Err(error) => return management_result::<results::GiveVaultResult>(Err(error)),
            };
            let core = VaultCollectionManagement::new(&state, access);
            let given = core
                .give_away(vault_id, args.person_id, args.expected_registry_revision)
                .await;
            management_result::<results::GiveVaultResult>(given.map_err(as_operation_error))
        }
        "list_removed_vaults" => {
            let NoArgs {} = parse(name, arguments)?;
            // Off the async runtime: it looks for the folder of each one.
            let core = move || VaultCollectionManagement::new(&state, access).removed_vaults();
            let listed = tokio::task::spawn_blocking(core).await.map_err(|error| {
                JsonRpcFailure::internal(format!("background task panicked: {error}"))
            })?;
            management_result::<results::ListRemovedVaultsResult>(listed)
        }
        "bring_back_vault" => {
            let args: BringBackArgs = parse(name, arguments)?;
            let back = match management_vault_id(&args.vault_id) {
                Ok(vault_id) => {
                    VaultCollectionManagement::new(&state, access)
                        .bring_back(vault_id, args.expected_registry_revision)
                        .await
                }
                Err(error) => Err(error),
            };
            management_result::<results::BringBackVaultResult>(back)
        }
        "get_settings" => {
            let NoArgs {} = parse(name, arguments)?;
            let settings = settings::for_a_key(&state, &access);
            answer(settings.map(|settings| results::SettingsResult { settings }))
        }
        "change_settings" => {
            let args: ChangeSettingsArgs = parse(name, arguments)?;
            let request = PatchSettingsRequest {
                updates: args.settings,
                confirm: (args.confirm_reindex.then(|| "reindex".to_string()))
                    .into_iter()
                    .collect(),
                proof: None,
            };
            // The settings about how requests arrive are none an agent changes.
            let saved = settings::save(&state, &access, request, |_| Arrival::default()).await;
            management_result(saved.map_err(settings_refused).map(|saved| {
                results::SettingsResult {
                    settings: settings::that_a_key_changes(saved.settings),
                }
            }))
        }
        // Unreachable while `level_for` and the arms above agree, which the
        // test `every_managing_tool_an_admin_key_is_shown_has_an_answer`
        // checks.
        _ => Err(JsonRpcFailure::invalid_params(format!(
            "MCP tool is catalogued as a managing tool but has no dispatch: {name}"
        ))),
    }
}

async fn make_agent_key(
    state: &AppState,
    by: Doer,
    arguments: Value,
    config: &McpConfig,
) -> Result<Value, JsonRpcFailure> {
    let args: MakeKeyArgs = parse("make_agent_key", arguments)?;
    let asked = NewKey {
        name: args.name,
        level: args.level,
        vaults: args.vaults,
        ends_at: args.ends_at,
    };
    let people = &state.people;
    let made = people.make_key(by, args.person_id, asked, None, Caller::default());
    answer(made.await.map(|made| results::MakeAgentKeyResult {
        key_id: made.id,
        key: made.secret,
        address: config.link_base().map(|base| format!("{base}/mcp")),
    }))
}

/// Whom a Vault is shared with: a person or a group.
fn holder(person_id: Option<String>, group_id: Option<String>) -> Result<Holder, JsonRpcFailure> {
    match (person_id, group_id) {
        (Some(id), None) => Ok(Holder::Person(id)),
        (None, Some(id)) => Ok(Holder::Group(id)),
        _ => Err(JsonRpcFailure::invalid_params(
            "Send either person_id or group_id, as list_people gives them",
        )),
    }
}

fn link(config: &McpConfig, made: &OneTimeLink) -> results::OneTimeLinkResult {
    results::OneTimeLinkResult {
        link: made.at(config.link_base().unwrap_or_default()),
        ends_at: made.ends_at.clone(),
    }
}

/// An agent whose key changed or ended looks at its tools again.
fn keys_changed(state: &AppState, changed: Result<(), Refused>) -> Result<(), Refused> {
    changed.inspect(|()| state.tell_agents())
}

fn answer<T: serde::Serialize>(outcome: Result<T, Refused>) -> Result<Value, JsonRpcFailure> {
    management_result(outcome.map_err(|refused| VaultOperationError::refused(&refused, None)))
}

fn done(outcome: Result<(), Refused>) -> Result<Value, JsonRpcFailure> {
    answer(outcome.map(|()| results::DoneResult { ok: true }))
}

fn shared(outcome: Result<(), SharingRefused>) -> Result<Value, JsonRpcFailure> {
    management_result(
        outcome
            .map_err(as_operation_error)
            .map(|()| results::DoneResult { ok: true }),
    )
}

fn as_operation_error(refused: SharingRefused) -> VaultOperationError {
    match refused {
        SharingRefused::Vault(error) => error,
        SharingRefused::Person(refused) => VaultOperationError::refused(&refused, None),
    }
}

fn settings_refused(refusal: SettingsRefusal) -> VaultOperationError {
    let error = |code: &str, message: String| VaultOperationError::new(code, message, None, false);
    match refusal {
        SettingsRefusal::Validation(fields) => {
            let fields = fields.into_iter().map(|field| match field.key {
                Some(key) => format!("{key}: {}", field.message),
                None => field.message,
            });
            let fields: Vec<String> = fields.collect();
            error(
                "invalid_settings",
                format!("Nothing was saved. {}", fields.join(" ")),
            )
        }
        SettingsRefusal::Confirmation { .. } => error(
            "confirmation_required",
            "Nothing was saved. This makes Hatchdoor index every Vault again. Send confirm_reindex true to go on.".to_string(),
        ),
        SettingsRefusal::NotForAKey(keys) => error(
            "not_for_an_agent_key",
            format!(
                "Nothing was saved. No agent key changes {}. An admin does that in the web app.",
                keys.join(", ")
            ),
        ),
        SettingsRefusal::Person(refused) => VaultOperationError::refused(&refused, None),
        SettingsRefusal::Internal(detail) => {
            tracing::error!("Could not save settings for an agent: {detail}");
            error(
                "internal_error",
                "Hatchdoor could not save that. Its log says why.".to_string(),
            )
        }
    }
}

/// These tools as `tools/list` shows them, for a key of any level.
pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str], marks| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false
            },
            "annotations": marks
        })
    };
    let id = |of: &str| json!({"type": "string", "minLength": 1, "description": of});
    let person = id("The person's ID, as list_people gives it.");
    let group = id("The group's ID, as list_people gives it.");
    let key = id("The key's ID, as list_people gives it under agent_keys.");
    let revision = json!({
        "type": "integer",
        "minimum": 0,
        "description": "The registry_revision most recently read from list_vaults or list_removed_vaults."
    });
    let sign_in_name = json!({"type": "string", "minLength": 1, "description": "What the person signs in with. A name anybody ever used here is refused."});
    let grant = json!({"type": "string", "enum": ["read", "read_write"]});
    let key_level = json!({"type": "string", "enum": ["read", "read_write", "manage"], "description": "The most its agent does on any Vault. Its person's own access still limits it. An admin makes an admin key in the web app."});
    let key_vaults = json!({
        "description": "every for each Vault the person reaches, later ones included, or {\"picked\": [Vault IDs]}.",
        "anyOf": [
            {"const": "every"},
            {
                "type": "object",
                "properties": {"picked": {"type": "array", "items": vault_id_schema()}},
                "required": ["picked"],
                "additionalProperties": false
            }
        ]
    });
    let end = "When the key stops working, in RFC 3339 such as 2027-03-31T12:00:00Z. Leave it out for a key that goes on until it is cancelled.";
    let changes = || write_tool_annotations(true, true);
    let adds = || write_tool_annotations(false, false);
    let one_time = "Give the link to that person only: whoever opens it first uses it up. With no public address set, the link starts with the address this agent reaches Hatchdoor at, which that person may not be able to open.";
    vec![
        tool(
            "list_people",
            "List the people and groups of this Hatchdoor with their IDs, for share_vault. Needs a key at manage. An admin key also gets how each person signs in, their unused reset link's end and their agent keys, never a secret.",
            json!({}),
            &[],
            read_only_tool_annotations(),
        ),
        tool(
            "share_vault",
            "Let one person or one group into a Vault, or change what they can do there. Needs a key at manage and a Vault its person owns, or an admin key for any Vault. An admin key that shares a Vault with its own admin can then read it, and that shows in the Vault's access list. Send person_id or group_id, not both. list_vaults shows who has access under access.",
            json!({"vault_id": vault_id_schema(), "person_id": person, "group_id": group, "level": grant}),
            &["vault_id", "level"],
            write_tool_annotations(false, true),
        ),
        tool(
            "stop_sharing_vault",
            "Take one person or one group out of a Vault. The owner cannot be taken out. Needs what share_vault needs. Send person_id or group_id, not both.",
            json!({"vault_id": vault_id_schema(), "person_id": person, "group_id": group}),
            &["vault_id"],
            changes(),
        ),
        tool(
            "add_person",
            &format!(
                "Add a person to this Hatchdoor and get the one-time link they join with. Needs an admin key. {one_time}"
            ),
            json!({"sign_in_name": sign_in_name, "group_ids": {"type": "array", "items": group, "description": "The groups they are in from the start."}}),
            &["sign_in_name"],
            adds(),
        ),
        tool(
            "rename_person",
            "Change the name a person signs in with. Needs an admin key, and refuses an admin.",
            json!({"person_id": person, "sign_in_name": sign_in_name}),
            &["person_id", "sign_in_name"],
            changes(),
        ),
        tool(
            "remove_person",
            "Remove a person: they are signed out, their agent keys stop, and what was shared with them ends. The Vaults they owned stay, for an admin to give away. Needs an admin key, and refuses an admin. It cannot be undone.",
            json!({"person_id": person}),
            &["person_id"],
            changes(),
        ),
        tool(
            "make_invite_link",
            &format!(
                "Make a new link for a person who has not joined yet. The one before it stops working. Needs an admin key. {one_time}"
            ),
            json!({"person_id": person}),
            &["person_id"],
            write_tool_annotations(true, false),
        ),
        tool(
            "make_reset_link",
            &format!(
                "Make a link with which a person chooses a new password. The one before it stops working. Needs an admin key, and refuses an admin. {one_time}"
            ),
            json!({"person_id": person}),
            &["person_id"],
            write_tool_annotations(true, false),
        ),
        tool(
            "cancel_reset_link",
            "Stop a person's unused reset link. Needs an admin key, and refuses an admin.",
            json!({"person_id": person}),
            &["person_id"],
            changes(),
        ),
        tool(
            "remove_authenticator",
            "Take a person's authenticator app off file, for a lost phone. They add another at their next sign-in. Needs an admin key, and refuses an admin.",
            json!({"person_id": person}),
            &["person_id"],
            changes(),
        ),
        tool(
            "remove_outside_account",
            "Take a person's account at the outside sign-in service off file, and sign out the browsers that came in through it. It can be their only way in: then make them a reset link right after. Needs an admin key, and refuses an admin.",
            json!({"person_id": person}),
            &["person_id"],
            changes(),
        ),
        tool(
            "add_group",
            "Add a group of people, to share Vaults with all of them at once. Needs an admin key.",
            json!({"name": {"type": "string", "minLength": 1}, "person_ids": {"type": "array", "items": person, "description": "The people in it from the start."}}),
            &["name"],
            adds(),
        ),
        tool(
            "rename_group",
            "Rename a group. Needs an admin key.",
            json!({"group_id": group, "name": {"type": "string", "minLength": 1}}),
            &["group_id", "name"],
            changes(),
        ),
        tool(
            "remove_group",
            "Remove a group. Its people lose the Vaults that were shared with the group. Needs an admin key.",
            json!({"group_id": group}),
            &["group_id"],
            changes(),
        ),
        tool(
            "add_person_to_group",
            "Put a person in a group, which lets them into the Vaults shared with it. Needs an admin key.",
            json!({"group_id": group, "person_id": person}),
            &["group_id", "person_id"],
            write_tool_annotations(false, true),
        ),
        tool(
            "remove_person_from_group",
            "Take a person out of a group. They lose the Vaults that only the group gave them. Needs an admin key.",
            json!({"group_id": group, "person_id": person}),
            &["group_id", "person_id"],
            changes(),
        ),
        tool(
            "make_agent_key",
            "Make an agent key for a person who is not an admin, and get its secret, which nothing shows again. Give it to that person only. Needs an admin key. No tool makes an admin key.",
            json!({
                "person_id": person,
                "name": {"type": "string", "minLength": 1},
                "level": key_level,
                "vaults": key_vaults,
                "ends_at": {"type": ["string", "null"], "description": end}
            }),
            &["person_id", "name", "level", "vaults"],
            adds(),
        ),
        tool(
            "change_agent_key",
            "Change the name, level, Vaults or end date of an agent key of a person who is not an admin. What is left out stays. Needs an admin key. A key that has ended can only be cancelled.",
            json!({
                "person_id": person,
                "key_id": key,
                "name": {"type": "string", "minLength": 1},
                "level": key_level,
                "vaults": key_vaults,
                "ends_at": {"type": ["string", "null"], "description": "When the key stops working, in RFC 3339. null takes the end date away."}
            }),
            &["person_id", "key_id"],
            changes(),
        ),
        tool(
            "cancel_agent_key",
            "Cancel an agent key of a person who is not an admin. Its agent is refused from then on. Needs an admin key.",
            json!({"person_id": person, "key_id": key}),
            &["person_id", "key_id"],
            changes(),
        ),
        tool(
            "give_vault",
            "Make another person the owner of a Vault, which moves its folder into their home folder. Whoever it is shared with keeps it, and the owner before loses it. Needs an admin key.",
            json!({"vault_id": vault_id_schema(), "person_id": person, "expected_registry_revision": revision}),
            &["vault_id", "person_id", "expected_registry_revision"],
            write_tool_annotations(true, false),
        ),
        tool(
            "list_removed_vaults",
            "List the Vaults that were removed and whose files are still there. Needs an admin key. No tool deletes the files.",
            json!({}),
            &[],
            read_only_tool_annotations(),
        ),
        tool(
            "bring_back_vault",
            "Put a removed Vault back on the list, with the owner it had. Whoever it was shared with has to be let in again. Needs an admin key.",
            json!({"vault_id": vault_id_schema(), "expected_registry_revision": revision}),
            &["vault_id", "expected_registry_revision"],
            write_tool_annotations(false, false),
        ),
        tool(
            "get_settings",
            "Read the settings of this Hatchdoor that change_settings can change. Needs an admin key. locked is environment for one the .env file sets.",
            json!({}),
            &[],
            read_only_tool_annotations(),
        ),
        tool(
            "change_settings",
            "Change settings of this Hatchdoor, for everybody on it. Needs an admin key. The settings about sign-in, agent access, the public address and the usage report are refused with not_for_an_agent_key: an admin changes those in the web app.",
            json!({
                "settings": {
                    "type": "object",
                    "minProperties": 1,
                    "additionalProperties": {"type": "string"},
                    "description": "Each key as get_settings gives it, with its new value as a string: true or false for a switch."
                },
                "confirm_reindex": {"type": "boolean", "default": false, "description": "Needed for a setting whose class is reindex: Hatchdoor then indexes every Vault again."}
            }),
            &["settings"],
            changes(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_managing_tool_is_advertised_and_says_its_level() {
        let advertised = tools();
        let advertised = advertised.iter().map(|tool| tool["name"].as_str());
        let mut advertised: Vec<&str> = advertised.map(|name| name.expect("a name")).collect();
        let mut known = [&AT_MANAGE[..], &AT_ADMIN[..]].concat();
        advertised.sort_unstable();
        known.sort_unstable();
        assert_eq!(advertised, known);

        for tool in tools() {
            let name = tool["name"].as_str().expect("a name");
            let description = tool["description"].as_str().expect("a description");
            let says = match level_for(name) {
                Some(KeyLevel::Manage) => "Needs a key at manage",
                Some(KeyLevel::Admin) => "Needs an admin key",
                other => panic!("{name} needs {other:?}"),
            };
            let says_it = description.contains(says) || description.contains("what share_vault");
            assert!(says_it, "{name}: {description}");
        }
    }
}
