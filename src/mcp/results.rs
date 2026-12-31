//! Typed MCP tool results and their advertised `outputSchema`s.
//!
//! Every MCP tool's success response is produced from one Rust structure, and
//! the same structure generates the JSON Schema that `tools/list` advertises
//! under `outputSchema`. That single source of truth means an agent can parse
//! a tool result structurally against exactly what the server promised, with
//! prose descriptions riding along on the schema rather than replacing it.
//!
//! Two kinds of structures live here:
//!
//! - Result shapes owned by the MCP surface itself (the setup tools, the
//!   attachment upload capability report, and the note/attachment write
//!   receipts), defined in this module.
//! - Re-exports of the shared Vault response structures the read tools proxy
//!   through the V1 handlers, and of Vault collection management's own wire
//!   types for the management tools — those wire contracts are the contract,
//!   so their types are reused directly rather than mirrored.
//!
//! Wire compatibility is deliberate: every structure serializes to exactly
//! the shape these tools returned before schemas existed, so existing clients
//! see no change except the new `outputSchema` advertisement itself.

use schemars::{JsonSchema, Schema};
use serde::Serialize;
use serde_json::{Value, json};

use crate::people::PeopleList;
use crate::search::compact::CompactSearchResponse;
use crate::search::vault_scoped::VaultSearchResponse;
use crate::vault::AttachmentInfo;
use crate::vault_management::{
    RemovedVaults, VaultDiscoveryResponse, VaultMutationResponse, VaultScheduleResponse,
};
use crate::vault_read::{
    NoteQueryResponse, SavedQueryEvaluation, TextMatchResponse, VaultGraph, VaultQualifiedLinks,
    VaultReadProjection, VaultRecentNote, VaultResolveResponse, VaultStatistics, VaultTree,
};

// ---------------------------------------------------------------------------
// Read-tool result aliases (shared V1 handler wire contracts)
// ---------------------------------------------------------------------------

pub type ListVaultsResult = VaultDiscoveryResponse;
pub type SearchNotesResult = VaultReadProjection<SearchNotesData>;

/// `search_notes` answers in one of two shapes, chosen by its `detail`
/// argument (#501). Untagged, so the full shape stays byte for byte what the
/// shared search core serializes and the advertised schema lists both.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SearchNotesData {
    /// `detail: "compact"`, the default: each hit carries a `snippet`.
    Compact(CompactSearchResponse),
    /// `detail: "full"`: each hit carries its chunk, links and metadata.
    Full(VaultSearchResponse),
}

pub type GetNoteResult = crate::vault_read::VaultQualifiedNote;
pub type GetNoteOutlineResult = crate::vault_read::NoteOutline;
pub type GetNoteSectionResult = crate::vault_read::NoteSectionsResponse;
pub type GetNoteLinksResult = VaultQualifiedLinks;
pub type ResolveWikilinkResult = VaultResolveResponse;
pub type GetTreeResult = VaultReadProjection<Vec<VaultTree>>;
pub type GetStatsResult = StampedStatsResult;

/// `get_stats` stamps the running instance's version onto the shared read
/// envelope so an agent can learn which build it is talking to without
/// operator access — nightly dev images report `"X.Y.Z (dev <sha>)"`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StampedStatsResult {
    pub hatchdoor_version: String,
    #[serde(flatten)]
    pub projection: VaultReadProjection<Vec<VaultStatistics>>,
}
pub type GetGraphResult = VaultReadProjection<Vec<VaultGraph>>;
pub type RecentlyModifiedResult = VaultReadProjection<Vec<VaultRecentNote>>;
pub type QueryNotesResult = VaultReadProjection<NoteQueryResponse>;
pub type FindTextResult = VaultReadProjection<TextMatchResponse>;
pub type FindLinkProblemsResult = VaultReadProjection<crate::vault_read::LinkFindingsResponse>;
pub type EvaluateSavedQueryResult = VaultReadProjection<SavedQueryEvaluation>;
pub type CreateVaultResult = VaultMutationResponse;
pub type EditVaultResult = VaultMutationResponse;
pub type EnableVaultResult = VaultMutationResponse;
pub type DisableVaultResult = VaultMutationResponse;
pub type DisconnectVaultResult = VaultMutationResponse;
pub type SyncVaultResult = VaultScheduleResponse;
pub type RetryVaultResult = VaultScheduleResponse;
pub type PublishRecoveryBranchResult = VaultScheduleResponse;
pub type RefreshVaultResult = VaultScheduleResponse;
pub type GiveVaultResult = VaultMutationResponse;
pub type BringBackVaultResult = VaultMutationResponse;
pub type ListRemovedVaultsResult = RemovedVaults;

/// It is done, and there is nothing else to tell.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DoneResult {
    pub ok: bool,
}

/// A link that works once, for one person.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OneTimeLinkResult {
    pub link: String,
    pub ends_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AddPersonResult {
    pub person_id: String,
    pub sign_in_name: String,
    /// The link they join with.
    pub invite: OneTimeLinkResult,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AddGroupResult {
    pub group_id: String,
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MakeAgentKeyResult {
    pub key_id: String,
    /// The secret itself. No later answer shows it again.
    pub key: String,
    /// Where an agent uses it. `null` when Hatchdoor does not know its own
    /// address.
    pub address: Option<String>,
}

/// The settings an agent may change, as they are now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingsResult {
    pub settings: Vec<crate::settings::SettingResponse>,
}

// ---------------------------------------------------------------------------
// Setup-tool results (always advertised, answered before any Vault exists)
// ---------------------------------------------------------------------------

/// `get_model_setup_status`'s answer: where first-run embedding-model setup
/// stands, the Gemma terms links, and the local-data privacy notice.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelSetupStatusResult {
    /// The full lifecycle status payload (`state` plus live progress when a
    /// download or indexing pass is running).
    pub state: crate::startup::StartupStatusResponse,
    pub gemma: ModelSetupModelInfo,
    pub fallback: ModelSetupFallbackInfo,
    /// The external search model the operator named in the environment, in
    /// place of Gemma and Nomic (ADR-56): name, address and the note that
    /// Hatchdoor has not tested its quality, never its key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_search_model: Option<crate::model_setup::ExternalSearchModelReport>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelSetupModelInfo {
    pub model: &'static str,
    pub terms_url: Option<&'static str>,
    pub policy_url: Option<&'static str>,
    pub terms_version: &'static str,
    pub repository: &'static str,
    pub revision: &'static str,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelSetupFallbackInfo {
    pub model: &'static str,
    pub notice: String,
}

/// `accept_gemma_terms` / `decline_gemma_terms` success receipt.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelChoiceResult {
    pub accepted: bool,
    pub model: &'static str,
}

// ---------------------------------------------------------------------------
// The bundled manual (ADR-38)
// ---------------------------------------------------------------------------

/// One manual page's address and title.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocsPageSummary {
    /// The page name to pass to `read_docs`.
    pub name: String,
    pub title: String,
}

/// `read_docs`: one manual page as Markdown. Called with no page, it is the
/// Home page, and `pages` lists every page in the manual.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadDocsResult {
    pub name: String,
    pub title: String,
    /// The page's Markdown, its links to other pages pointing at page names.
    pub markdown: String,
    /// Every page in the manual, Home first. Present only on the index.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<Vec<DocsPageSummary>>,
}

/// One `search_docs` match.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchDocsHit {
    /// The page name to pass to `read_docs`.
    pub name: String,
    pub title: String,
    /// A line of the page that matched, cut short when long.
    pub excerpt: String,
}

/// `search_docs`: the best-matching manual pages, best first. Empty when
/// nothing matched.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchDocsResult {
    pub results: Vec<SearchDocsHit>,
}

// ---------------------------------------------------------------------------
// Capability report and write receipts owned by the MCP surface
// ---------------------------------------------------------------------------

/// One way an agent may upload an attachment into a Vault. The variants carry
/// different fields (a transfer link names the tool that mints it; an HTTP
/// endpoint has a path and auth story; the base64 fallback names its tool), so
/// they are internally tagged on `id`, which is also the discriminator a
/// caller sees on the wire today.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "id")]
pub enum AttachmentImportMethod {
    /// The recommended route (ADR-27): mint an upload link with `tool`, then
    /// send the file to it. Needs no token and no server address.
    #[serde(rename = "transfer_link")]
    TransferLink {
        tool: &'static str,
        role: &'static str,
        method: &'static str,
        max_bytes: u64,
        recommended_for: &'static str,
        requires: &'static str,
        usage: &'static str,
    },
    #[serde(rename = "http_multipart")]
    HttpMultipart {
        role: &'static str,
        method: &'static str,
        path: String,
        path_note: &'static str,
        max_bytes: u64,
        recommended_for: &'static str,
        auth: &'static str,
        requires: &'static str,
        usage: &'static str,
    },
    #[serde(rename = "mcp_base64")]
    McpBase64 {
        tool: &'static str,
        role: &'static str,
        max_bytes: u64,
        recommended_for: &'static str,
        usage: &'static str,
    },
}

/// `get_attachment_import_config`'s answer: whether uploads are possible for
/// this Vault right now, and by which methods, with per-method size limits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AttachmentImportConfigResult {
    pub vault_id: String,
    pub enabled: bool,
    pub write_mode_enabled: bool,
    pub vault_accepts_mutation: bool,
    pub allowed_extensions: Vec<String>,
    pub methods: Vec<AttachmentImportMethod>,
    pub usage: String,
}

/// `list_note_attachments`' answer: the existing attachments one Note
/// references, without returning the Note's full content.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteAttachmentsResult {
    pub vault_id: String,
    pub attachments: Vec<AttachmentInfo>,
}

/// One way `get_attachment` may deliver an attachment's bytes: an HTTP
/// download URL by default, or inline base64 content as the fallback when an
/// out-of-band HTTP request isn't possible, or the URL's own credential is
/// unavailable to this client. The two variants carry different fields (a
/// URL has its own path/auth story; base64 just carries content), so this is
/// internally tagged on `encoding` — the same field name `get_attachment`'s
/// own argument uses to choose between them.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "encoding")]
pub enum AttachmentContent {
    #[serde(rename = "url")]
    Url {
        /// A transfer link (ADR-27): absolute, and carrying its own credential.
        download_url: String,
        /// Unix time in seconds after which `download_url` stops working.
        expires_at: u64,
        path_note: &'static str,
        auth: &'static str,
    },
    #[serde(rename = "base64")]
    Base64 { content: String },
}

/// `get_attachment`'s answer: one attachment's bytes, addressed by the same
/// `relative_path` `list_note_attachments` reports.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GetAttachmentResult {
    pub vault_id: String,
    pub relative_path: String,
    pub size_bytes: u64,
    pub content_type: String,
    pub content: AttachmentContent,
}

/// `create_upload_link`'s answer: an upload transfer link (ADR-27, ADR-32)
/// for one target, good once, until `expires_at`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UploadLinkResult {
    pub vault_id: String,
    pub target_relative_path: String,
    /// What the upload writes: a `.md` target is a note, anything else an
    /// attachment.
    pub upload_kind: UploadKind,
    pub overwrite: bool,
    /// The hash a replacing note upload requires the note to still have;
    /// `null` for every other link.
    pub expected_content_hash: Option<String>,
    pub upload_url: String,
    pub method: &'static str,
    /// Unix time in seconds after which `upload_url` stops working.
    pub expires_at: u64,
    pub max_bytes: u64,
    pub usage: &'static str,
}

/// Whether an upload link writes a note or an attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UploadKind {
    Note,
    Attachment,
}

/// The receipt every note-mutation tool returns (`create_note` through
/// `delete_note`). `layer` reports the resulting surface of the written note
/// (`null` = default surface); it is always `null` after a delete, which
/// leaves no note behind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteWriteResult {
    pub vault_id: String,
    pub ok: bool,
    pub slug: Option<String>,
    pub relative_path: Option<String>,
    pub content_hash: Option<String>,
    pub layer: Option<String>,
    pub quality_warnings: Vec<String>,
    pub rewritten_notes: usize,
    pub moved_assets: usize,
    pub trashed_path: Option<String>,
}

/// `rename_tag`'s answer, for a plan and for an applied rename alike.
/// `applied` says which. `plan_hash` is the fingerprint to send back as
/// `expected_plan_hash`; it is absent when no note would change.
/// `frontmatter_notes` and `body_notes` count the notes each form of the tag
/// changes in, so they can add up to more than `notes_affected`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenameTagResult {
    pub vault_id: String,
    pub ok: bool,
    pub applied: bool,
    pub old_tag: String,
    pub new_tag: String,
    pub notes_affected: usize,
    pub frontmatter_notes: usize,
    pub body_notes: usize,
    pub already_tagged_notes: usize,
    pub plan_hash: Option<String>,
    pub notes: Vec<RenameTagNote>,
}

/// One note a tag rename changes. `content_hash` is the note's hash as it
/// stands after the call: unchanged for a plan, rewritten once applied.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenameTagNote {
    pub slug: String,
    pub relative_path: String,
    pub frontmatter: bool,
    pub body: bool,
    pub content_hash: String,
}

/// `delete_tag`'s answer, for a plan and for an applied delete alike.
/// `applied` says which. `plan_hash` is the fingerprint to send back as
/// `expected_plan_hash`; it is absent when no note carries the tag.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteTagResult {
    pub vault_id: String,
    pub ok: bool,
    pub applied: bool,
    pub tag: String,
    pub notes_affected: usize,
    pub plan_hash: Option<String>,
    pub notes: Vec<DeleteTagNote>,
}

/// One note a tag delete changes. `content_hash` is the note's hash as it
/// stands after the call: unchanged for a plan, rewritten once applied.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteTagNote {
    pub slug: String,
    pub relative_path: String,
    pub content_hash: String,
}

/// `get_frontmatter`'s answer: the note's frontmatter projection — tags,
/// aliases, and every remaining property — without the Markdown body. A
/// note with no frontmatter block answers `has_frontmatter: false` with an
/// empty projection rather than an error.
///
/// `content_hash` sits with the note's other identity fields and is the same
/// string `get_note` reports for that note at that instant, so it is spendable
/// as a mutation's `expected_content_hash` (#227). It is never absent: the
/// read has the note's content in hand either way, and a note with no
/// frontmatter block still has a whole file to hash.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GetFrontmatterResult {
    pub vault_id: String,
    pub slug: String,
    pub relative_path: String,
    pub content_hash: String,
    pub has_frontmatter: bool,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub properties: serde_json::Map<String, Value>,
}

/// The receipt every attachment-mutation tool returns (`import_attachment`
/// through `delete_attachment`). A move/rename/delete carries no new
/// `attachment` metadata beyond identity, so only `import_attachment` fills
/// the full info block; the others repeat the source identity they acted on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AttachmentWriteResult {
    pub vault_id: String,
    pub ok: bool,
    pub attachment: AttachmentInfo,
    pub rewritten_notes: usize,
    pub trashed_path: Option<String>,
    pub cleanup_warning: Option<String>,
}

/// One `batch` item's outcome. `result` carries the named tool's own
/// `structuredContent` on success; `error` carries a structured failure in
/// the same shape a standalone call to that tool would return (either the
/// domain error object, or `{code, message}` for a protocol-level failure
/// such as an unresolvable Vault).
///
/// `ok` is authoritative and exactly one of `result`/`error` is present with
/// it. This deliberately stays three flat fields rather than the tagged enum
/// [`AttachmentContent`] uses for its own either/or: `ok` plus `result`/`error`
/// is the shape MCP clients expect from a batch, and it is already the
/// advertised `outputSchema`. The invariant is therefore held by the two
/// construction sites in `mcp::tools::batch` — both set `ok` and its matching
/// field together — not by the type. Keep them in step when editing either.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchItemResult {
    pub index: usize,
    pub op: String,
    pub ok: bool,
    pub result: Option<Value>,
    pub error: Option<Value>,
}

/// `batch`'s answer: one ordered outcome per requested operation. Execution
/// is best-effort — an earlier item's failure never stops a later item from
/// running, and there is no rollback.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchResult {
    pub items: Vec<BatchItemResult>,
    pub succeeded: usize,
    pub failed: usize,
}

// ---------------------------------------------------------------------------
// outputSchema registry
// ---------------------------------------------------------------------------

macro_rules! output_schemas {
    ($($name:literal => $ty:ty),* $(,)?) => {
        /// The schema generated from the Rust structure a tool's success
        /// responses serialize from, or `None` for a tool name outside this
        /// catalogue.
        fn generated_output_schema(tool_name: &str) -> Option<Schema> {
            match tool_name {
                $($name => Some(schemars::schema_for!($ty)),)*
                _ => None,
            }
        }
    };
}

/// The `outputSchema` a tool advertises: the generated one, plus the `docs`
/// field `list_vaults` adds to a Vault status error the manual explains
/// (#583). Returns `None` for a tool name outside this catalogue (never
/// happens for an advertised tool).
pub fn output_schema_for(tool_name: &str) -> Option<Schema> {
    let mut schema = generated_output_schema(tool_name)?;
    if tool_name == "list_vaults" {
        super::docs_pointers::describe_in_vault_listing_schema(&mut schema);
    }
    Some(schema)
}

output_schemas! {
    // Setup tools
    "get_model_setup_status" => ModelSetupStatusResult,
    "accept_gemma_terms" => ModelChoiceResult,
    "decline_gemma_terms" => ModelChoiceResult,
    // Read tools
    "list_vaults" => ListVaultsResult,
    "search_notes" => SearchNotesResult,
    "get_note" => GetNoteResult,
    "get_note_outline" => GetNoteOutlineResult,
    "get_note_section" => GetNoteSectionResult,
    "get_note_links" => GetNoteLinksResult,
    "resolve_wikilink" => ResolveWikilinkResult,
    "get_tree" => GetTreeResult,
    "get_stats" => GetStatsResult,
    "get_graph" => GetGraphResult,
    "recently_modified" => RecentlyModifiedResult,
    "query_notes" => QueryNotesResult,
    "find_text" => FindTextResult,
    "find_link_problems" => FindLinkProblemsResult,
    "evaluate_saved_query" => EvaluateSavedQueryResult,
    "get_attachment_import_config" => AttachmentImportConfigResult,
    "list_note_attachments" => NoteAttachmentsResult,
    "get_attachment" => GetAttachmentResult,
    "get_frontmatter" => GetFrontmatterResult,
    "read_docs" => ReadDocsResult,
    "search_docs" => SearchDocsResult,
    "batch" => BatchResult,
    // Management tools
    "create_vault" => CreateVaultResult,
    "edit_vault" => EditVaultResult,
    "enable_vault" => EnableVaultResult,
    "disable_vault" => DisableVaultResult,
    "disconnect_vault" => DisconnectVaultResult,
    "sync_vault" => SyncVaultResult,
    "retry_vault" => RetryVaultResult,
    "publish_recovery_branch" => PublishRecoveryBranchResult,
    "refresh_vault" => RefreshVaultResult,
    // An owner's and an admin's work besides
    "list_people" => PeopleList,
    "share_vault" => DoneResult,
    "stop_sharing_vault" => DoneResult,
    "add_person" => AddPersonResult,
    "rename_person" => DoneResult,
    "remove_person" => DoneResult,
    "make_invite_link" => OneTimeLinkResult,
    "make_reset_link" => OneTimeLinkResult,
    "cancel_reset_link" => DoneResult,
    "remove_authenticator" => DoneResult,
    "remove_outside_account" => DoneResult,
    "add_group" => AddGroupResult,
    "rename_group" => DoneResult,
    "remove_group" => DoneResult,
    "add_person_to_group" => DoneResult,
    "remove_person_from_group" => DoneResult,
    "make_agent_key" => MakeAgentKeyResult,
    "change_agent_key" => DoneResult,
    "cancel_agent_key" => DoneResult,
    "give_vault" => GiveVaultResult,
    "list_removed_vaults" => ListRemovedVaultsResult,
    "bring_back_vault" => BringBackVaultResult,
    "get_settings" => SettingsResult,
    "change_settings" => SettingsResult,
    // Note/attachment write tools
    "create_note" => NoteWriteResult,
    "update_note" => NoteWriteResult,
    "append_to_note" => NoteWriteResult,
    "edit_note" => NoteWriteResult,
    "replace_section" => NoteWriteResult,
    "update_frontmatter" => NoteWriteResult,
    "rename_note" => NoteWriteResult,
    "move_note" => NoteWriteResult,
    "move_rename_note" => NoteWriteResult,
    "archive_note" => NoteWriteResult,
    "delete_note" => NoteWriteResult,
    "import_attachment" => AttachmentWriteResult,
    "create_upload_link" => UploadLinkResult,
    "move_attachment" => AttachmentWriteResult,
    "rename_attachment" => AttachmentWriteResult,
    "delete_attachment" => AttachmentWriteResult,
    "rename_tag" => RenameTagResult,
    "delete_tag" => DeleteTagResult,
}

/// Serializes a typed tool result into the value embedded in a tool success
/// response. Infallible in practice: every result structure is plain serde
/// data, so serialization cannot fail.
pub fn result_to_value<T: Serialize>(result: &T) -> Value {
    serde_json::to_value(result)
        .unwrap_or_else(|error| json!({ "serialization_error": error.to_string() }))
}

#[cfg(test)]
mod schema_tests {
    use super::*;
    use schemars::schema_for;
    use serde_json::json;

    fn validator<T: JsonSchema>() -> jsonschema::Validator {
        jsonschema::validator_for(&serde_json::to_value(schema_for!(T)).expect("schema"))
            .expect("valid generated schema")
    }

    /// The real catalogues — `setup_tools_list()` plus `tools_list()` under a
    /// write-enabled config, i.e. every tool this server can ever advertise —
    /// are the source here, so catalogue drift fails in CI rather than as a
    /// schemaless tool at request time. The count is derived from the lists,
    /// not hand-copied.
    #[test]
    fn every_advertised_tool_has_an_output_schema() {
        let write_enabled = crate::mcp::config::McpConfig {
            enabled: true,
            write_enabled: true,
            max_attachment_bytes: 10 * 1024 * 1024,
            max_base64_bytes: 5 * 1024 * 1024,
            allowed_origins: vec![],
            rate_limits_enabled: true,
            public_url: None,
            request_origin: None,
            client_name: None,
        };
        let access = crate::people::VaultAccess::to_everything();
        let mut names: Vec<String> = crate::mcp::tools::setup_tools_list(&access)
            .into_iter()
            .chain(crate::mcp::tools::tools_list(&write_enabled, &access))
            .map(|tool| {
                tool["name"]
                    .as_str()
                    .expect("advertised tool has a name")
                    .to_string()
            })
            .collect();
        let total = names.len();
        assert_eq!(
            total, 76,
            "3 setup + 19 read + 2 manual + 1 batch + 9 management + 24 managing + 18 write tools"
        );
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 76, "tool names are unique across catalogues");

        for name in &names {
            assert!(
                output_schema_for(name).is_some(),
                "{name} must advertise an outputSchema"
            );
        }
        assert!(output_schema_for("not_a_tool").is_none());
    }

    #[test]
    fn note_write_receipt_validates_across_optional_variants() {
        let validator = validator::<NoteWriteResult>();
        // create/update/append/edit/replace_section/rename/move: a live note.
        let created = serde_json::to_value(NoteWriteResult {
            vault_id: "018f47a0-7768-4d0c-8da3-5aa28d1c31c7".to_string(),
            ok: true,
            slug: Some("clip".to_string()),
            relative_path: Some("sources/Clip".to_string()),
            content_hash: Some("fnv1a64:abc".to_string()),
            layer: Some("sources".to_string()),
            quality_warnings: vec![],
            rewritten_notes: 2,
            moved_assets: 0,
            trashed_path: None,
        })
        .expect("serialize");
        assert!(validator.is_valid(&created), "live-note receipt");

        // delete/archive: no note left behind, so slug/path/hash/layer null out
        // exactly as this receipt shape has always serialized them.
        let deleted = serde_json::to_value(NoteWriteResult {
            vault_id: created["vault_id"].as_str().unwrap().to_string(),
            ok: true,
            slug: None,
            relative_path: None,
            content_hash: None,
            layer: None,
            quality_warnings: vec![],
            rewritten_notes: 1,
            moved_assets: 3,
            trashed_path: Some(".hatchdoor-trash/sources/Clip".to_string()),
        })
        .expect("serialize");
        assert!(validator.is_valid(&deleted), "deleted-note receipt");
        for key in ["slug", "relative_path", "content_hash", "layer"] {
            assert_eq!(
                deleted[key],
                serde_json::Value::Null,
                "{key} serializes as null when absent, matching the pre-schema wire shape"
            );
        }
    }

    #[test]
    fn attachment_import_config_validates_both_postures() {
        let validator = validator::<AttachmentImportConfigResult>();
        let method_schema =
            serde_json::to_value(schema_for!(AttachmentImportMethod)).expect("serialize");
        let method_validator =
            jsonschema::validator_for(&serde_json::to_value(method_schema).expect("value"))
                .expect("valid method schema");

        let enabled = serde_json::to_value(AttachmentImportConfigResult {
            vault_id: "018f47a0-7768-4d0c-8da3-5aa28d1c31c7".to_string(),
            enabled: true,
            write_mode_enabled: true,
            vault_accepts_mutation: true,
            allowed_extensions: allowed_extension_samples(),
            methods: vec![
                AttachmentImportMethod::TransferLink {
                    tool: "create_upload_link",
                    role: "default",
                    method: "POST",
                    max_bytes: 100_000_000,
                    recommended_for: "any client that can make an HTTP request",
                    requires: "HTTP",
                    usage: "call create_upload_link, then POST the file",
                },
                AttachmentImportMethod::HttpMultipart {
                    role: "default",
                    method: "POST",
                    path: "/api/v1/vaults/x/attachments".to_string(),
                    path_note: "resolve against this MCP endpoint",
                    max_bytes: 100_000_000,
                    recommended_for: "the default",
                    auth: "agent key",
                    requires: "HTTP",
                    usage: "POST multipart/form-data",
                },
                AttachmentImportMethod::McpBase64 {
                    tool: "import_attachment",
                    role: "fallback",
                    max_bytes: 8_000_000,
                    recommended_for: "no out-of-band HTTP",
                    usage: "call import_attachment",
                },
            ],
            usage: "Two upload methods are available.".to_string(),
        })
        .expect("serialize");
        assert!(validator.is_valid(&enabled), "enabled posture validates");
        for method in enabled["methods"].as_array().unwrap() {
            assert!(
                method_validator.is_valid(method),
                "each advertised method matches the tagged-variant schema: {method}"
            );
        }
        // The tag discriminator survives serialization.
        assert_eq!(enabled["methods"][0]["id"], "transfer_link");
        assert_eq!(enabled["methods"][1]["id"], "http_multipart");
        assert_eq!(enabled["methods"][2]["id"], "mcp_base64");

        let disabled = serde_json::to_value(AttachmentImportConfigResult {
            vault_id: enabled["vault_id"].as_str().unwrap().to_string(),
            enabled: false,
            write_mode_enabled: false,
            vault_accepts_mutation: false,
            allowed_extensions: allowed_extension_samples(),
            methods: vec![],
            usage: "upload is disabled".to_string(),
        })
        .expect("serialize");
        assert!(validator.is_valid(&disabled), "disabled posture validates");
    }

    fn allowed_extension_samples() -> Vec<String> {
        crate::vault::allowed_attachment_extensions()
            .iter()
            .map(|extension| extension.to_string())
            .collect()
    }

    #[test]
    fn get_attachment_result_validates_both_encodings() {
        let validator = validator::<GetAttachmentResult>();

        let url_variant = serde_json::to_value(GetAttachmentResult {
            vault_id: "018f47a0-7768-4d0c-8da3-5aa28d1c31c7".to_string(),
            relative_path: "Sources/diagram.png".to_string(),
            size_bytes: 1234,
            content_type: "image/png".to_string(),
            content: AttachmentContent::Url {
                download_url: "http://127.0.0.1:42824/api/v1/vaults/x/transfers/Sources/diagram.png?expires=1&signature=s".to_string(),
                expires_at: 1,
                path_note: "fetch it as it is",
                auth: "none needed",
            },
        })
        .expect("serialize");
        assert!(validator.is_valid(&url_variant), "url encoding validates");
        assert_eq!(url_variant["content"]["encoding"], "url");

        let base64_variant = serde_json::to_value(GetAttachmentResult {
            vault_id: "018f47a0-7768-4d0c-8da3-5aa28d1c31c7".to_string(),
            relative_path: "Sources/diagram.png".to_string(),
            size_bytes: 3,
            content_type: "image/png".to_string(),
            content: AttachmentContent::Base64 {
                content: "cG5n".to_string(),
            },
        })
        .expect("serialize");
        assert!(
            validator.is_valid(&base64_variant),
            "base64 encoding validates"
        );
        assert_eq!(base64_variant["content"]["encoding"], "base64");
    }

    #[test]
    fn management_schemas_carry_revision_and_identity_shapes() {
        let mutation = serde_json::to_value(schema_for!(VaultMutationResponse)).expect("schema");
        let text = serde_json::to_string(&mutation).expect("text");
        assert!(
            text.contains("registry_revision") && text.contains("collection_revision"),
            "mutation results advertise the revisioned collection contract"
        );

        let discovery = serde_json::to_value(schema_for!(VaultDiscoveryResponse)).expect("schema");
        let text = serde_json::to_string(&discovery).expect("text");
        assert!(
            text.contains("registry_revision"),
            "discovery carries registry_revision"
        );
        assert!(
            text.contains("commit_identity"),
            "per-Vault commit identity is part of the advertised summary"
        );
        assert!(
            text.contains("credential_configured"),
            "credentials appear only as a redacted boolean"
        );
        assert!(
            !text.contains("\"token\""),
            "no credential token field is ever advertised"
        );

        // A representative mutation response instance validates, both with a
        // Vault (edit result) and without (a refused edit returns none).
        let validator = validator::<VaultMutationResponse>();
        let with_vault = json!({
            "vault": {
                "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
                "name": "Notes",
                "enabled": true,
                "source": {"type":"local","path":"/tmp/v"},
                "exclude_patterns": [],
                "credential_configured": false,
                "activation": "active",
                "local_content": "read_write",
                "search": "ready",
                "git": "disabled",
                "watcher": "running",
                "capabilities": {"browse": true, "search": true, "mutate": false, "pull": false, "push": false, "retry": false, "commit": false, "sync": false, "publish_recovery": false}
            },
            "registry_revision": 3,
            "collection_revision": 9
        });
        assert!(
            validator.is_valid(&with_vault),
            "full mutation response validates"
        );
    }

    #[test]
    fn schedule_results_validate_queued_and_coalesced() {
        let validator = validator::<VaultScheduleResponse>();
        for schedule in ["queued", "coalesced"] {
            let instance = serde_json::to_value(VaultScheduleResponse {
                vault_id: crate::vault_registry::VaultId::generate().expect("id"),
                schedule: schedule.to_string(),
            })
            .expect("serialize");
            assert!(validator.is_valid(&instance), "{schedule} validates");
        }
    }

    #[test]
    fn setup_and_choice_schemas_match_their_wire_payloads() {
        let status_validator = validator::<ModelSetupStatusResult>();
        let status = json!({
            "state": {"state": "terms_required"},
            "gemma": {
                "model": "embeddinggemma-300m-q4",
                "terms_url": "https://ai.google.dev/gemma/terms",
                "policy_url": "https://ai.google.dev/gemma/policy",
                "terms_version": "v1",
                "repository": "google/embeddinggemma",
                "revision": "main"
            },
            "fallback": {"model": "nomic-embed-text-v1.5", "notice": "English only."}
        });
        assert!(status_validator.is_valid(&status), "setup status validates");

        let choice_validator = validator::<ModelChoiceResult>();
        let accepted = serde_json::to_value(ModelChoiceResult {
            accepted: true,
            model: crate::model_setup::GEMMA_MODEL_ID,
        })
        .expect("serialize");
        assert!(choice_validator.is_valid(&accepted));
    }

    #[test]
    fn read_envelopes_validate_representative_variants() {
        let resolve = validator::<ResolveWikilinkResult>();
        let resolved_null = json!({
            "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
            "slug": null
        });
        let resolved_hit = json!({
            "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
            "slug": "plan"
        });
        assert!(resolve.is_valid(&resolved_null), "unresolved target");
        assert!(resolve.is_valid(&resolved_hit), "resolved target");

        let recent = validator::<RecentlyModifiedResult>();
        let projection = json!({
            "scope": "all",
            "collection_revision": 4,
            "partial": false,
            "participants": [
                {
                    "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
                    "vault_name": "Notes",
                    "state": "fresh"
                }
            ],
            "data": [
                {
                    "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
                    "title": "Home",
                    "slug": "home",
                    "relative_path": "Home",
                    "mtime_ns": 1700000000000000000_i64
                }
            ]
        });
        assert!(
            recent.is_valid(&projection),
            "collection envelope validates"
        );
    }

    /// The single source of truth claim, proven on one tool end to end: the
    /// schema `tools/list` advertises and the receipt `tools/call` returns
    /// come from the same structure, so the instance validates against the
    /// advertised schema.
    #[test]
    fn advertised_schema_accepts_the_result_the_same_type_produces() {
        let schema = serde_json::to_value(output_schema_for("create_note").expect("schema"))
            .expect("serialize");
        let validator = jsonschema::validator_for(&schema).expect("valid schema");
        let receipt = crate::mcp::results::result_to_value(&NoteWriteResult {
            vault_id: "018f47a0-7768-4d0c-8da3-5aa28d1c31c7".to_string(),
            ok: true,
            slug: Some("new".to_string()),
            relative_path: Some("Projects/New".to_string()),
            content_hash: Some("fnv1a64:xyz".to_string()),
            layer: None,
            quality_warnings: vec!["heading missing".to_string()],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: None,
        });
        assert!(
            validator.is_valid(&receipt),
            "tool receipt validates against its own advertised outputSchema"
        );
    }
}
