//! Vault-scoped MCP read tools, the eight Vault collection management
//! tools, and the two that read the bundled manual. These are deliberately
//! thin in-process adapters over the same shared cores used by HTTP: MCP owns
//! JSON-RPC framing, while scope parsing, projections, and error shapes stay
//! in the core.
//!
//! Since #188 no tool here proxies an HTTP handler. Each read parses its
//! arguments, calls `VaultReadCore`, `VaultSearchCore`, or (for the
//! collection tools) `vault_management::VaultCollectionManagement` through the
//! read core's own off-runtime offload, and serialises the resulting
//! projection once, through exactly the structure whose schema `tools/list`
//! advertises. There is no axum extractor, no HTTP response body, and no byte
//! cap between a tool and its answer — that was ADR-19's last piece of
//! MCP-to-handler proxying.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::str::FromStr;

use crate::app_state::AppState;
use crate::mcp::results;
use crate::search::compact::CompactSearchResponse;
use crate::search::vault_scoped::{VaultSearchCore, VaultSearchRequest};
use crate::vault::allowed_attachment_extensions;
use crate::vault_error::VaultOperationError;
use crate::vault_management::{
    CreateVaultRequest, EditVaultRequest, HttpsCredentialsPatch, VaultCollectionManagement,
};
use crate::vault_read::{
    AssetPathError, AssetReadError, NoteQuery, NoteQueryCondition, OffloadedReadError,
    ResolvedAsset, TextMatchRequest, TreeScope, VaultReadError, VaultReadProjection, VaultReads,
    VaultResolveResponse, VaultScope, clamp_recent_limit, clamp_search_limit,
    clamp_search_per_note_cap, clamp_tree_max_depth, note_not_found,
};
use crate::vault_registry::VaultId;

use super::super::config::McpConfig;
use super::super::docs_pointers;
use super::super::protocol::{JsonRpcFailure, tool_structured_error, tool_success};
use super::read_only_tool_annotations;
use crate::people::{Need, VaultAccess};

/// One tool's answer: the structure whose schema `tools/list` advertises,
/// serialised once.
fn tool_result<T: Serialize>(result: &T) -> Value {
    tool_success(results::result_to_value(result))
}

/// The MCP half of ADR-19's mapping for a Vault read: one structured core
/// failure becomes a tool error carrying that same
/// `{code, message, vault_id?, retryable}` payload — byte-identical to the
/// body these tools used to decode back out of a proxied HTTP response — while
/// a blocking task that never completed is an instance-side fault, reported as
/// a JSON-RPC internal error whose detail the dispatcher masks.
fn read_failure(error: OffloadedReadError) -> Result<Value, JsonRpcFailure> {
    match error {
        OffloadedReadError::Read(error) => Ok(structured_error(error.into_operation_error())),
        OffloadedReadError::Failed(message) => Err(JsonRpcFailure::internal(message)),
    }
}

/// A domain failure as a tool error carrying the shared
/// `{code, message, vault_id?, retryable}` object, so an agent branches on
/// `code` rather than on human text. Byte-identical to the body these tools
/// used to decode back out of a proxied HTTP response.
pub(super) fn structured_error(error: VaultOperationError) -> Value {
    tool_structured_error(
        serde_json::to_value(&error).unwrap_or_else(|_| json!({ "code": error.code })),
    )
}

/// The `vault_id` argument of a Vault-qualified *read*, refused with the same
/// structured `invalid_vault_id` error the HTTP adapter reports for the same
/// malformed path segment — the shape these tools have always returned, back
/// when they decoded that route's `400` body.
fn read_vault_id(raw: &str) -> Result<VaultId, Value> {
    crate::vault_management::parse_vault_id(raw).map_err(structured_error)
}

/// The `vault_id` argument of the attachment and frontmatter tools, which have
/// always refused a malformed ID at the protocol level instead: they resolved
/// their Vault before parsing any other argument, rather than through a route
/// that had already shaped one. Kept distinct from [`read_vault_id`] so neither
/// group's existing refusal changes.
fn scoped_vault_id(raw: &str) -> Result<VaultId, JsonRpcFailure> {
    VaultId::from_str(raw)
        .map_err(|_| JsonRpcFailure::invalid_params("vault_id must be a canonical Vault ID"))
}

/// The `scope` argument of a collection read, refused as the core's structured
/// `invalid_scope` error.
fn tool_scope(raw: &str) -> Result<VaultScope, Value> {
    VaultScope::parse(raw).map_err(|error| structured_error(error.into_operation_error()))
}

pub(super) fn parse<T: for<'de> Deserialize<'de>>(
    tool: &str,
    arguments: Value,
) -> Result<T, JsonRpcFailure> {
    serde_json::from_value(arguments).map_err(|error| {
        JsonRpcFailure::invalid_params(format!("Invalid {tool} arguments: {error}"))
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopeArgs {
    scope: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkFindingsArgs {
    vault_id: String,
    kind: crate::vault_read::LinkFindingKind,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    scope: String,
    query: String,
    #[serde(default)]
    mode: Option<crate::search::SearchMode>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    per_note_cap: Option<usize>,
    #[serde(default)]
    layers: Vec<String>,
    #[serde(default)]
    detail: SearchDetail,
}

/// How much of each hit `search_notes` returns (#501). Compact is the
/// default because most searches only locate a note that `get_note` then
/// reads; the HTTP search route has no such argument and always answers in
/// full.
#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SearchDetail {
    #[default]
    Compact,
    Full,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecentArgs {
    scope: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// `query_notes`' arguments. The conditions are the query; everything else
/// shapes the answer.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryArgs {
    scope: String,
    conditions: Vec<NoteQueryCondition>,
    #[serde(default)]
    properties: Vec<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// `find_text`'s arguments. Only `scope` and `text` are required; the rest
/// narrow the sweep or shape the answer, and the core owns every default.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FindTextArgs {
    scope: String,
    text: String,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    layers: Vec<String>,
    #[serde(default)]
    path_prefix: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    snippets_per_note: Option<usize>,
}

/// `get_tree`'s arguments. The three narrowing ones are optional and default to
/// the whole Vault, so a caller that passes only `scope` reads the tree it
/// always did.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TreeArgs {
    scope: String,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    max_depth: Option<u32>,
    #[serde(default = "notes_included_by_default")]
    include_notes: bool,
}

fn notes_included_by_default() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExactSlugArgs {
    vault_id: String,
    slug: String,
}

/// `get_note_section`'s arguments. How many `headings` a call may carry, and
/// what each may be, is the read core's rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteSectionArgs {
    vault_id: String,
    slug: String,
    headings: Vec<String>,
}

/// `evaluate_saved_query`'s arguments. There is deliberately no `scope`: a
/// saved query reads its Note's own Vault whoever asks (ADR-21 part 2), so a
/// caller sending one is refused like any other unknown argument.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedQueryArgs {
    vault_id: String,
    slug: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolveArgs {
    vault_id: String,
    target: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultControlArgs {
    vault_id: String,
    expected_registry_revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultIdArgs {
    vault_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditVaultArgs {
    vault_id: String,
    expected_registry_revision: u64,
    name: String,
    source: crate::vault_management::DescribedSource,
    #[serde(default)]
    exclude_patterns: Vec<String>,
    #[serde(default)]
    https_credentials: Option<HttpsCredentialsPatch>,
    #[serde(default)]
    confirm_identity_change: bool,
    #[serde(default)]
    archive_folder: Option<String>,
    #[serde(default)]
    commit_identity: Option<crate::vault_registry::VaultCommitIdentity>,
}

pub(super) async fn search_notes_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: SearchArgs = parse("search_notes", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    let reads = VaultReads::new(&state, access.clone());
    let surface = reads.surface();
    // The same comma-separated token grammar the `layers=` query uses, so a
    // selector means the same thing on both surfaces.
    let layers = surface.layer_selection(
        (!args.layers.is_empty())
            .then(|| args.layers.join(","))
            .as_deref(),
    );
    let detail = args.detail;
    let query = args.query.clone();
    let request = VaultSearchRequest {
        scope,
        query: args.query,
        mode: args.mode.unwrap_or_default(),
        limit: clamp_search_limit(args.limit),
        per_note_cap: clamp_search_per_note_cap(args.per_note_cap),
        layers,
    };
    let cache = state.startup_sqlite.clone();
    let vaults = state.vaults.clone();
    let embedder = state.embedder.clone();
    // Query embedding (semantic mode) and SQLite work both run off the async
    // runtime, exactly as the HTTP search route runs them.
    let result = tokio::task::spawn_blocking(move || {
        VaultSearchCore::new(&cache, &vaults, embedder.as_ref(), access)
            .on_surface(surface)
            .search(request)
    })
    .await;
    match result {
        Ok(Ok(projection)) => {
            let data = match detail {
                SearchDetail::Compact => results::SearchNotesData::Compact(
                    CompactSearchResponse::from_full(projection.data, &query),
                ),
                SearchDetail::Full => results::SearchNotesData::Full(projection.data),
            };
            Ok(tool_result::<results::SearchNotesResult>(
                &VaultReadProjection {
                    scope: projection.scope,
                    collection_revision: projection.collection_revision,
                    partial: projection.partial,
                    participants: projection.participants,
                    data,
                },
            ))
        }
        Ok(Err(error)) => Ok(structured_error(error.into_operation_error())),
        Err(join_error) => Err(JsonRpcFailure::internal(format!(
            "background task panicked: {join_error}"
        ))),
    }
}

pub(super) async fn get_note_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ExactSlugArgs = parse("get_note", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    let slug = args.slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.exact_note(vault_id, &slug))
        .await
    {
        Ok(Some(note)) => Ok(tool_result::<results::GetNoteResult>(&note)),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &args.slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_note_outline_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ExactSlugArgs = parse("get_note_outline", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    let slug = args.slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.note_outline(vault_id, &slug))
        .await
    {
        Ok(Some(outline)) => Ok(tool_result::<results::GetNoteOutlineResult>(&outline)),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &args.slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_note_section_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: NoteSectionArgs = parse("get_note_section", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    let slug = args.slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.note_sections(vault_id, &slug, &args.headings))
        .await
    {
        Ok(Some(sections)) => Ok(tool_result::<results::GetNoteSectionResult>(&sections)),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &args.slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn evaluate_saved_query_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: SavedQueryArgs = parse("evaluate_saved_query", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    let slug = args.slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.saved_query(vault_id, &slug, args.name.as_deref()))
        .await
    {
        Ok(Some(evaluation)) => Ok(tool_result::<results::EvaluateSavedQueryResult>(
            &evaluation,
        )),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &args.slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_note_links_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ExactSlugArgs = parse("get_note_links", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    let slug = args.slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.exact_note_links(vault_id, &slug))
        .await
    {
        Ok(Some(links)) => Ok(tool_result::<results::GetNoteLinksResult>(&links)),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &args.slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn resolve_wikilink_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ResolveArgs = parse("resolve_wikilink", arguments)?;
    let vault_id = match read_vault_id(&args.vault_id) {
        Ok(vault_id) => vault_id,
        Err(refusal) => return Ok(refusal),
    };
    match VaultReads::new(&state, access)
        .read(move |core| core.resolve_wikilink(vault_id, &args.target))
        .await
    {
        Ok(resolved) => Ok(tool_result::<results::ResolveWikilinkResult>(
            &VaultResolveResponse {
                vault_id,
                slug: resolved.map(|resolved| resolved.slug),
            },
        )),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_tree_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: TreeArgs = parse("get_tree", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    let tree_scope = TreeScope {
        folder: args.folder,
        max_depth: clamp_tree_max_depth(args.max_depth),
        include_notes: args.include_notes,
        // An agent gets no canvases in its tree (ADR-53).
        include_files: false,
    };
    match VaultReads::new(&state, access)
        .read(move |core| core.trees(scope, tree_scope))
        .await
    {
        Ok(projection) => Ok(tool_result::<results::GetTreeResult>(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_stats_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ScopeArgs = parse("get_stats", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    match VaultReads::new(&state, access)
        .read(move |core| core.statistics(scope))
        .await
    {
        Ok(projection) => Ok(tool_result(&results::StampedStatsResult {
            hatchdoor_version: crate::config::version_string(),
            projection,
        })),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_graph_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    collection_read(state, access, "get_graph", arguments, |core, scope| {
        core.graphs(scope)
    })
    .await
}

/// The three scope-only collection reads differ by nothing but the projection
/// they ask the core for.
async fn collection_read<T, F>(
    state: AppState,
    access: VaultAccess,
    tool: &str,
    arguments: Value,
    project: F,
) -> Result<Value, JsonRpcFailure>
where
    T: Serialize + Send + 'static,
    F: FnOnce(&crate::vault_read::VaultReadCore<'_>, VaultScope) -> Result<T, VaultReadError>
        + Send
        + 'static,
{
    let args: ScopeArgs = parse(tool, arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    match VaultReads::new(&state, access)
        .read(move |core| project(core, scope))
        .await
    {
        Ok(projection) => Ok(tool_result(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn find_link_problems_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: LinkFindingsArgs = parse("find_link_problems", arguments)?;
    let vault_id = scoped_vault_id(&args.vault_id)?;
    match VaultReads::new(&state, access)
        .read(move |core| {
            core.find_link_problems(vault_id, args.kind, args.limit, args.cursor.as_deref())
        })
        .await
    {
        Ok(projection) => Ok(tool_result::<results::FindLinkProblemsResult>(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn recently_modified_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: RecentArgs = parse("recently_modified", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    let limit = clamp_recent_limit(args.limit);
    match VaultReads::new(&state, access)
        .read(move |core| core.recently_modified(scope, limit))
        .await
    {
        Ok(projection) => Ok(tool_result::<results::RecentlyModifiedResult>(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn query_notes_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: QueryArgs = parse("query_notes", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    let request = NoteQuery {
        conditions: args.conditions,
        properties: args.properties,
        // Clamped by the core, so the two adapters cannot bound it differently.
        limit: args.limit,
    };
    match VaultReads::new(&state, access)
        .read(move |core| core.query_notes(scope, &request))
        .await
    {
        Ok(projection) => Ok(tool_result::<results::QueryNotesResult>(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn find_text_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: FindTextArgs = parse("find_text", arguments)?;
    let scope = match tool_scope(&args.scope) {
        Ok(scope) => scope,
        Err(refusal) => return Ok(refusal),
    };
    let request = TextMatchRequest {
        text: args.text,
        case_sensitive: args.case_sensitive,
        layers: args.layers,
        path_prefix: args.path_prefix,
        // Clamped by the core, like the snippet count.
        limit: args.limit,
        snippets_per_note: args.snippets_per_note,
    };
    match VaultReads::new(&state, access)
        .read(move |core| core.find_text(scope, &request))
        .await
    {
        Ok(projection) => Ok(tool_result::<results::FindTextResult>(&projection)),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn get_frontmatter_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ExactSlugArgs = parse("get_frontmatter", arguments)?;
    let vault_id = scoped_vault_id(&args.vault_id)?;
    // The empty-slug refusal this tool has always applied before looking a
    // Note up, kept at the protocol level rather than folded into not-found.
    let slug = super::non_empty_argument("slug", args.slug)?;
    let lookup_slug = slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.exact_note_frontmatter(vault_id, &lookup_slug))
        .await
    {
        Ok(Some(frontmatter)) => Ok(tool_result(&results::GetFrontmatterResult {
            vault_id: vault_id.to_string(),
            slug: frontmatter.slug,
            relative_path: frontmatter.relative_path,
            content_hash: frontmatter.content_hash,
            has_frontmatter: frontmatter.has_frontmatter,
            tags: frontmatter.metadata.tags,
            aliases: frontmatter.metadata.aliases,
            properties: frontmatter.metadata.properties,
        })),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &slug))),
        Err(error) => read_failure(error),
    }
}

pub(super) async fn list_note_attachments_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: ExactSlugArgs = parse("list_note_attachments", arguments)?;
    let vault_id = scoped_vault_id(&args.vault_id)?;
    let slug = super::non_empty_argument("slug", args.slug)?;
    let lookup_slug = slug.clone();
    match VaultReads::new(&state, access)
        .read(move |core| core.note_attachments(vault_id, &lookup_slug))
        .await
    {
        Ok(Some(attachments)) => Ok(tool_result(&results::NoteAttachmentsResult {
            vault_id: vault_id.to_string(),
            attachments,
        })),
        Ok(None) => Ok(structured_error(note_not_found(vault_id, &slug))),
        Err(error) => read_failure(error),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetAttachmentArgs {
    vault_id: String,
    relative_path: String,
    #[serde(default)]
    encoding: Option<AttachmentEncoding>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AttachmentEncoding {
    Url,
    Base64,
}

/// One attachment resolved for this tool: what to report about it, and its
/// bytes when the caller asked for base64 and they fit under the cap. The
/// attachment keeps being named by the `relative_path` the caller asked with,
/// which is also what `download_url` addresses.
struct FetchedAttachment {
    size_bytes: u64,
    content_type: &'static str,
    bytes: Option<Vec<u8>>,
}

/// Fetch one attachment's bytes: an HTTP download URL by default, or
/// base64-inline content as the fallback when an out-of-band HTTP request
/// isn't possible or the URL's own credential isn't available to this client.
/// Addressed by `relative_path`, resolved through the read core's
/// contained-resource seam — the same Vault gate, containment check, extension
/// allow-list, and browse surface the `/assets/{*path}` route answers on, so a
/// path one surface refuses is refused identically by the other.
///
/// `max_base64_bytes` is the base64 cap for this call: the config's
/// [`McpConfig::base64_limit`] standalone, and less inside a `batch` whose
/// reply has already spent part of its budget (#632). A file over it is
/// refused with `attachment_too_large_for_base64` before any byte is read.
pub(super) async fn get_attachment_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
    config: &McpConfig,
    max_base64_bytes: u64,
) -> Result<Value, JsonRpcFailure> {
    let args: GetAttachmentArgs = parse("get_attachment", arguments)?;
    let vault_id = scoped_vault_id(&args.vault_id)?;
    let relative_path = super::non_empty_argument("relative_path", args.relative_path)?;
    let encoding = args.encoding.unwrap_or(AttachmentEncoding::Url);

    // Resolution, the size check, and the read are all blocking filesystem
    // work; they happen in one offloaded trip rather than on a tokio worker.
    let lookup_path = relative_path.clone();
    let fetched = VaultReads::new(&state, access.clone())
        .read(move |core| {
            let asset: ResolvedAsset = match core.contained_asset(vault_id, &lookup_path)? {
                Ok(asset) => asset,
                Err(error) => return Ok(Err(AttachmentFailure::Path(error))),
            };
            let bytes = match encoding {
                AttachmentEncoding::Url => None,
                AttachmentEncoding::Base64 => {
                    if asset.size_bytes > max_base64_bytes {
                        return Ok(Err(AttachmentFailure::TooLargeForBase64(asset.size_bytes)));
                    }
                    match asset.read_bytes() {
                        Ok(bytes) => Some(bytes),
                        Err(AssetReadError::TooLarge) => {
                            return Ok(Err(AttachmentFailure::Path(AssetPathError::TooLarge)));
                        }
                        Err(AssetReadError::Io(_)) => {
                            return Ok(Err(AttachmentFailure::Path(AssetPathError::Internal)));
                        }
                    }
                }
            };
            Ok(Ok(FetchedAttachment {
                size_bytes: asset.size_bytes,
                content_type: asset.content_type,
                bytes,
            }))
        })
        .await;

    let fetched = match fetched {
        Ok(Ok(fetched)) => fetched,
        Ok(Err(AttachmentFailure::Path(error))) => {
            return Ok(structured_error(VaultOperationError::new(
                error.code(),
                error.message(&relative_path),
                Some(vault_id),
                false,
            )));
        }
        // A structured tool error like every other outcome of this tool
        // (#327), so an agent can branch on the code and retry with
        // `encoding: "url"` rather than meet a bare JSON-RPC error its
        // harness may surface as a transport failure.
        Ok(Err(AttachmentFailure::TooLargeForBase64(size_bytes))) => {
            return Ok(structured_error(VaultOperationError::new(
                "attachment_too_large_for_base64",
                format!(
                    "attachment exceeds max size for base64 encoding: {size_bytes} > {max_base64_bytes}; call get_attachment again with encoding \"url\" instead"
                ),
                Some(vault_id),
                false,
            )));
        }
        Err(error) => return read_failure(error),
    };

    let content = match fetched.bytes {
        None => {
            // A transfer link (ADR-27): the agent knows neither its own key nor
            // the server's address, so the link gives it what it needs.
            let (key_id, base) = super::link_for(&access, config)?;
            let link = state
                .transfer_links
                .mint_download(key_id, base, vault_id, &relative_path);
            results::AttachmentContent::Url {
                download_url: link.url,
                expires_at: link.expires_at,
                path_note: "Absolute URL; fetch it as it is, e.g. curl -o <file> '<download_url>'.",
                auth: "None needed: the link carries its own credential for this one file. It works any number of times until expires_at, five minutes after it was issued, and stops sooner if the server restarts, the agent key that asked for it ends or loses this Vault, or MCP is disabled; call get_attachment again for a fresh one. The download is limited to HATCHDOOR_MCP_MAX_BASE64_BYTES and counts against this session's tool quota. If this client cannot make an out-of-band HTTP request at all, call get_attachment again with encoding \"base64\".",
            }
        }
        Some(bytes) => {
            use base64::Engine as _;
            results::AttachmentContent::Base64 {
                content: base64::engine::general_purpose::STANDARD.encode(&bytes),
            }
        }
    };

    Ok(tool_result(&results::GetAttachmentResult {
        vault_id: vault_id.to_string(),
        relative_path,
        size_bytes: fetched.size_bytes,
        content_type: fetched.content_type.to_string(),
        content,
    }))
}

enum AttachmentFailure {
    Path(AssetPathError),
    TooLargeForBase64(u64),
}

/// Report how an agent may upload an attachment into one Vault.  Advertised
/// and answerable whatever the write posture is: the answer an agent needs
/// when uploads are unavailable ("not here, and why") is as useful as the
/// methods themselves, so this reports capability rather than refusing.
///
/// Three independent gates decide `enabled`, and they fail for different
/// reasons an agent should not conflate: `HATCHDOOR_MCP_WRITE_ENABLED` is
/// instance-wide and operator-owned, while `capabilities.mutate` belongs to
/// this Vault's own source mode and lifecycle phase (a pull-only or
/// not-yet-Ready Vault refuses writes on an instance where write mode is on),
/// and the agent's key can stop at reading.
pub(super) async fn attachment_import_config_tool(
    state: AppState,
    access: VaultAccess,
    config: &McpConfig,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultIdArgs = parse("get_attachment_import_config", arguments)?;
    let vault_id = scoped_vault_id(&args.vault_id)?;
    let capabilities = match VaultReads::new(&state, access.clone())
        .read(move |core| core.vault_capabilities(vault_id))
        .await
    {
        Ok(capabilities) => capabilities,
        Err(error) => return read_failure(error),
    };
    let vault_mutable = capabilities.mutate;
    let refused = access.allows(vault_id, Need::Change).err();
    let enabled = config.write_enabled && vault_mutable && refused.is_none();

    let methods: Vec<results::AttachmentImportMethod> = if enabled {
        vec![
            results::AttachmentImportMethod::TransferLink {
                tool: "create_upload_link",
                role: "default",
                method: "POST",
                max_bytes: config.max_attachment_bytes,
                recommended_for: "the default for any file size; use whenever the client can make an out-of-band HTTP request. Needs no token and no server address.",
                requires: "ability to make an HTTP request outside MCP (e.g. shell/curl)",
                usage: "Call create_upload_link with this vault_id and a Vault-relative `target_relative_path`, then POST multipart/form-data with the file in a field named `file` to the upload_url it returns. The link works once and expires after five minutes. A target ending in .md imports the file as a note, written as create_note writes one, whatever the extension list below says; to replace an existing note, pass overwrite true and expected_content_hash, the note's current hash from get_frontmatter.",
            },
            results::AttachmentImportMethod::HttpMultipart {
                role: "alternative",
                method: "POST",
                path: format!("/api/v1/vaults/{vault_id}/attachments"),
                path_note: "Relative path — resolve it against the same scheme, host, and port as this MCP endpoint.",
                max_bytes: config.max_attachment_bytes,
                recommended_for: "clients that hold their agent key and the server's address; an agent inside an MCP client usually holds neither, so use create_upload_link instead",
                auth: "Send `Authorization: Bearer <key>` with this session's agent key. It is accepted only while MCP and MCP write mode are both currently enabled, checked per request: if an operator disables either one, it loses upload access immediately even though the same key still reads.",
                requires: "ability to make an HTTP request outside MCP (e.g. shell/curl)",
                usage: "POST multipart/form-data with fields `target_relative_path` and `file`.",
            },
            results::AttachmentImportMethod::McpBase64 {
                tool: "import_attachment",
                role: "fallback",
                max_bytes: config.base64_limit(),
                recommended_for: "fallback when an out-of-band HTTP request is not possible; universal, works with any MCP client, but size-limited",
                usage: "Call import_attachment with this vault_id, base64-encoded `content`, and a Vault-relative `target_relative_path`.",
            },
        ]
    } else {
        Vec::new()
    };

    let usage = if enabled {
        "Upload methods are available for this Vault. Prefer create_upload_link and send the file to the link it returns; use the HTTP endpoint only if this client holds its agent key itself; fall back to import_attachment (base64) only when an out-of-band HTTP request is not possible. To import an existing Markdown file as a note, use create_upload_link with a .md target: it is the only method that takes a note, and the file never passes through this conversation.".to_string()
    } else if !config.write_enabled {
        "Attachment upload is disabled for this instance. An operator must set HATCHDOOR_MCP_WRITE_ENABLED; no other Vault will accept uploads either until they do.".to_string()
    } else if let Some(refused) = refused {
        format!("Attachment upload is unavailable for this Vault. {refused}")
    } else {
        "Attachment upload is unavailable for this Vault's current source mode and lifecycle phase, though MCP write mode is enabled. Read this Vault's status and capabilities from list_vaults; another Vault may still accept uploads.".to_string()
    };

    Ok(tool_result(&results::AttachmentImportConfigResult {
        vault_id: vault_id.to_string(),
        enabled,
        write_mode_enabled: config.write_enabled,
        vault_accepts_mutation: vault_mutable,
        allowed_extensions: allowed_attachment_extensions()
            .iter()
            .map(|extension| extension.to_string())
            .collect(),
        methods,
        usage,
    }))
}

/// One Vault collection management outcome: the core's typed response
/// serialized through exactly the structure whose schema `tools/list`
/// advertises, or its structured failure as a tool error.
pub(super) fn management_result<T: Serialize>(
    result: Result<T, VaultOperationError>,
) -> Result<Value, JsonRpcFailure> {
    Ok(match result {
        Ok(response) => tool_result(&response),
        Err(error) => structured_error(error),
    })
}

/// The Vault ID every control of an existing Vault carries, parsed by the
/// same core function the HTTP adapter uses so a malformed ID is refused
/// identically on both surfaces. Its refusal is an ordinary structured
/// management error, so it flows through `management_result` with every other
/// outcome rather than returning early on its own path.
pub(super) fn management_vault_id(raw: &str) -> Result<VaultId, VaultOperationError> {
    crate::vault_management::parse_vault_id(raw)
}

pub(super) async fn list_vaults_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let _: EmptyArgs = parse("list_vaults", arguments)?;
    // Off the async runtime: a Vault's link style can mean reading every note.
    let listing =
        tokio::task::spawn_blocking(move || VaultCollectionManagement::new(&state, access).list())
            .await
            .map_err(|join_error| {
                JsonRpcFailure::internal(format!("background task panicked: {join_error}"))
            })?;
    Ok(match listing {
        // A Vault status error the manual explains names its page (#583).
        Ok(listing) => tool_success(docs_pointers::attach_to_vault_listing(
            results::result_to_value::<results::ListVaultsResult>(&listing),
        )),
        Err(error) => structured_error(error),
    })
}

/// The code `read_docs` answers with when no bundled page has the name asked
/// for.
const DOCS_PAGE_NOT_FOUND: &str = "docs_page_not_found";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadDocsArgs {
    #[serde(default)]
    page: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchDocsArgs {
    query: String,
}

/// The bundled manual (ADR-38): the index with no `page`, otherwise that one
/// page. It reads nothing but the binary, so it needs no Vault, no index and
/// no offload.
pub(super) fn read_docs_tool(arguments: Value) -> Result<Value, JsonRpcFailure> {
    let args: ReadDocsArgs = parse("read_docs", arguments)?;
    let Some(name) = args.page else {
        let pages = crate::docs_bundle::pages()
            .iter()
            .map(|page| results::DocsPageSummary {
                name: page.name.clone(),
                title: page.title.clone(),
            })
            .collect();
        return Ok(docs_page_result(crate::docs_bundle::home(), Some(pages)));
    };
    let name = super::non_empty_argument("page", name)?;
    Ok(match crate::docs_bundle::page(&name) {
        Some(page) => docs_page_result(page, None),
        None => structured_error(VaultOperationError::new(
            DOCS_PAGE_NOT_FOUND,
            format!(
                "No manual page is named {name:?}. Call read_docs with no page for the list of pages, or search_docs to find one."
            ),
            None,
            false,
        )),
    })
}

fn docs_page_result(
    page: &crate::docs_bundle::ManualPage,
    pages: Option<Vec<results::DocsPageSummary>>,
) -> Value {
    tool_result(&results::ReadDocsResult {
        name: page.name.clone(),
        title: page.title.clone(),
        markdown: page.markdown.clone(),
        pages,
    })
}

/// Word search over the bundled manual (ADR-38). No embedding model is
/// involved, so it answers before any model has downloaded.
pub(super) fn search_docs_tool(arguments: Value) -> Result<Value, JsonRpcFailure> {
    let args: SearchDocsArgs = parse("search_docs", arguments)?;
    let query = super::non_empty_argument("query", args.query)?;
    Ok(tool_result(&results::SearchDocsResult {
        results: crate::docs_bundle::search(&query)
            .into_iter()
            .map(|hit| results::SearchDocsHit {
                name: hit.page.name.clone(),
                title: hit.page.title.clone(),
                excerpt: hit.excerpt,
            })
            .collect(),
    }))
}

/// Registry writes go straight to the Vault collection management core, the
/// same one the HTTP routes call. The create operation is the sole control
/// without a `vault_id`: the shared registry generates the immutable ID
/// atomically when the expected registry revision commits; every control of
/// an existing Vault takes exactly one `vault_id`.
///
/// `create_vault` and `edit_vault` reach the core through
/// `within_vault_mount`: an agent may name a folder on this machine only
/// inside `VAULT_PATH` (ADR-54).
pub(super) async fn create_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let request: CreateVaultRequest = parse("create_vault", arguments)?;
    management_result::<results::CreateVaultResult>(
        VaultCollectionManagement::within_vault_mount(&state, access)
            .create(request)
            .await,
    )
}

pub(super) async fn edit_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: EditVaultArgs = parse("edit_vault", arguments)?;
    let request = EditVaultRequest {
        expected_registry_revision: args.expected_registry_revision,
        name: args.name,
        source: args.source,
        exclude_patterns: args.exclude_patterns,
        https_credentials: args
            .https_credentials
            .unwrap_or(HttpsCredentialsPatch::Keep),
        confirm_identity_change: args.confirm_identity_change,
        archive_folder: args.archive_folder,
        commit_identity: args.commit_identity,
    };
    let core = VaultCollectionManagement::within_vault_mount(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => core.edit(vault_id, request).await,
        Err(error) => Err(error),
    };
    management_result::<results::EditVaultResult>(result)
}

pub(super) async fn enable_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultControlArgs = parse("enable_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => {
            core.set_enabled(vault_id, args.expected_registry_revision, true)
                .await
        }
        Err(error) => Err(error),
    };
    management_result::<results::EnableVaultResult>(result)
}

pub(super) async fn disable_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultControlArgs = parse("disable_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => {
            core.set_enabled(vault_id, args.expected_registry_revision, false)
                .await
        }
        Err(error) => Err(error),
    };
    management_result::<results::DisableVaultResult>(result)
}

pub(super) async fn disconnect_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultControlArgs = parse("disconnect_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => {
            core.disconnect(vault_id, args.expected_registry_revision)
                .await
        }
        Err(error) => Err(error),
    };
    management_result::<results::DisconnectVaultResult>(result)
}

pub(super) async fn sync_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultIdArgs = parse("sync_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    management_result::<results::SyncVaultResult>(
        management_vault_id(&args.vault_id).and_then(|vault_id| core.sync(vault_id)),
    )
}

pub(super) async fn retry_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultIdArgs = parse("retry_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => core.retry(vault_id).await,
        Err(error) => Err(error),
    };
    management_result::<results::RetryVaultResult>(result)
}

/// Admits one recovery-branch publish (ADR-30); the outcome is read back
/// from `list_vaults`' `recovery_branch`, the way `sync_vault`'s is read
/// from `git`/`git_error`.
pub(super) async fn publish_recovery_branch_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultIdArgs = parse("publish_recovery_branch", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let asked = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => core.publish_recovery(vault_id).await,
        Err(error) => Err(error),
    };
    management_result::<results::PublishRecoveryBranchResult>(asked)
}

/// Unlike `sync_vault`/`retry_vault` above, this one talks to no Git remote:
/// it admits the Vault's next Index turn, which is what republishes the
/// snapshot every collection read projects from. It is the only MCP path to
/// that turn, and the reason a client can now act on a collection read that
/// reports itself stale rather than only observe it (#228).
pub(super) async fn refresh_vault_tool(
    state: AppState,
    access: VaultAccess,
    arguments: Value,
) -> Result<Value, JsonRpcFailure> {
    let args: VaultIdArgs = parse("refresh_vault", arguments)?;
    let core = VaultCollectionManagement::new(&state, access);
    let result = match management_vault_id(&args.vault_id) {
        Ok(vault_id) => core.refresh(vault_id).await,
        Err(error) => Err(error),
    };
    management_result::<results::RefreshVaultResult>(result)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

fn scope_schema() -> Value {
    json!({"type":"string", "minLength":1, "description":"A canonical Vault ID or the literal all."})
}

pub(super) fn vault_id_schema() -> Value {
    json!({"type":"string", "minLength":1, "description":"A canonical Vault ID. The literal all is invalid."})
}

/// The persisted `VaultSource` contract, spelled out rather than described in
/// prose.  `vault_registry::VaultSource` is internally tagged on `type` and
/// carries `deny_unknown_fields`, so an agent that guesses a field name gets a
/// hard rejection with nothing to correct against.  `edit_vault` callers can
/// copy the `source` object straight back out of `list_vaults`; a first
/// `create_vault` has no such prior to copy, which is why the per-variant
/// constraints enforced by `vault_registry`'s normalization (which `mode` each
/// source accepts, the poll-interval floor, HTTPS-only URLs) are stated here
/// rather than discovered by rejection.
fn vault_source_schema() -> Value {
    let branch = json!({
        "type": ["string", "null"],
        "description": "Branch to track. Null or absent tracks the remote's default branch."
    });
    let vault_subdirectory = json!({
        "type": ["string", "null"],
        "description": "Vault root relative to the repository root. Null or absent uses the repository root itself."
    });
    let poll_interval_secs = json!({
        "type": "integer",
        "minimum": 60,
        "default": 86400,
        "description": "How often Hatchdoor polls the remote, in seconds, absent a manual sync_vault or retry_vault. Minimum 60. Ignored for local_history, which has no remote."
    });
    json!({
        "description": "Where this Vault's Markdown lives and how Hatchdoor versions it. Exactly one of the three shapes below, chosen by the type tag. Unknown fields are rejected.",
        "oneOf": [
            {
                "title": "local",
                "description": "A plain directory on this machine. Hatchdoor never runs Git for it.",
                "type": "object",
                "properties": {
                    "type": {"const": "local"},
                    "path": {"type": "string", "minLength": 1, "description": "Absolute path to the Vault directory."}
                },
                "required": ["type", "path"],
                "additionalProperties": false
            },
            {
                "title": "existing_git",
                "description": "A Git working copy that already exists on this machine. Hatchdoor uses it in place. A Vault that list_vaults shows with downloaded true is on a clone Hatchdoor made: change its repository_url or branch and Hatchdoor sets the old clone aside and downloads again.",
                "type": "object",
                "properties": {
                    "type": {"const": "existing_git"},
                    "repository_path": {"type": "string", "minLength": 1, "description": "Absolute path to the existing repository on this machine."},
                    "repository_url": {
                        "type": ["string", "null"],
                        "description": "Credential-free HTTPS remote URL. Required for pull_only and two_way; may be null only for local_history."
                    },
                    "branch": branch,
                    "vault_subdirectory": vault_subdirectory,
                    "mode": {
                        "type": "string",
                        "enum": ["local_history", "pull_only", "two_way"],
                        "description": "local_history commits locally and never contacts a remote; pull_only also fetches; two_way also pushes."
                    },
                    "poll_interval_secs": poll_interval_secs
                },
                "required": ["type", "repository_path", "mode"],
                "additionalProperties": false
            },
            {
                "title": "managed_git",
                "description": "A remote repository Hatchdoor clones, and it looks after the clone. There is no local_history mode: a managed Vault exists to track a remote.",
                "type": "object",
                "properties": {
                    "type": {"const": "managed_git"},
                    "repository_url": {"type": "string", "minLength": 1, "description": "Credential-free HTTPS remote URL. Embedded credentials are rejected; supply a token through https_credentials instead."},
                    "branch": branch,
                    "vault_subdirectory": vault_subdirectory,
                    "mode": {
                        "type": "string",
                        "enum": ["pull_only", "two_way"],
                        "description": "pull_only fetches only; two_way also pushes Hatchdoor's commits."
                    },
                    "poll_interval_secs": poll_interval_secs
                },
                "required": ["type", "repository_url", "mode"],
                "additionalProperties": false
            }
        ]
    })
}

/// The same for an edit, where a folder left out is the one the Vault is on:
/// `list_vaults` keeps it from every other key than those that choose folders.
fn edited_vault_source_schema() -> Value {
    let mut schema = vault_source_schema();
    for shape in schema["oneOf"].as_array_mut().into_iter().flatten() {
        for folder in ["path", "repository_path"] {
            if !shape["properties"][folder].is_object() {
                continue;
            }
            shape["properties"][folder]["description"] = json!(
                "Absolute path to the folder on this machine. Leave it out to keep the folder the Vault is on, as when list_vaults does not show it to this key. Sending one needs an admin key, or the shared token from 2.x while it is at manage."
            );
            if let Some(required) = shape["required"].as_array_mut() {
                required.retain(|field| field != folder);
            }
        }
    }
    schema
}

/// The same to add a Vault, which can also start as a folder of its own.
fn new_vault_source_schema() -> Value {
    let mut schema = vault_source_schema();
    schema["description"] = json!(
        "Where this Vault's Markdown lives and how Hatchdoor versions it. Exactly one of the four shapes below, chosen by the type tag. Unknown fields are rejected."
    );
    if let Some(shapes) = schema["oneOf"].as_array_mut() {
        shapes.insert(
            0,
            json!({
                "title": "new_folder",
                "description": "A new, empty folder named after the Vault, made in a home folder on the server. The Vault's name must then be usable as a folder name: no slash, no leading dot, and not taken there. On an instance without a people folder this is refused with no_people_folder, whose message holds the line the operator has to add.",
                "type": "object",
                "properties": {"type": {"const": "new_folder"}},
                "required": ["type"],
                "additionalProperties": false
            }),
        );
    }
    schema
}

/// The credential a Vault presents to an HTTPS remote, on create.  `username`
/// is optional because token providers accept any non-empty username; the
/// registry substitutes a fixed placeholder when it is omitted.
fn https_credentials_input_schema() -> Value {
    json!({
        "type": "object",
        "description": "Optional HTTPS token for the remote. Write-only: it is redacted from every response, and list_vaults reports only whether a credential is configured.",
        "properties": {
            "username": {
                "type": ["string", "null"],
                "description": format!("Optional. Omitted or null uses the fixed placeholder {}, which token providers accept.", crate::vault_registry::HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER)
            },
            "token": {"type": "string", "minLength": 1}
        },
        "required": ["token"],
        "additionalProperties": false
    })
}

/// The three-state credential update, on edit.  The tag exists so "leave the
/// stored credential alone" stays distinguishable from "clear it" without
/// relying on JSON null-versus-absent.
fn https_credentials_patch_schema() -> Value {
    json!({
        "description": "What to do with this Vault's stored HTTPS credential. Absent means keep. The replacement token is never echoed back.",
        "oneOf": [
            {
                "title": "keep",
                "description": "Leave the stored credential exactly as it is.",
                "type": "object",
                "properties": {"action": {"const": "keep"}},
                "required": ["action"],
                "additionalProperties": false
            },
            {
                "title": "remove",
                "description": "Delete the stored credential. A remote needing authentication will then fail to sync.",
                "type": "object",
                "properties": {"action": {"const": "remove"}},
                "required": ["action"],
                "additionalProperties": false
            },
            {
                "title": "replace",
                "type": "object",
                "properties": {
                    "action": {"const": "replace"},
                    "username": {
                        "type": ["string", "null"],
                        "description": format!("Optional. Omitted or null uses the fixed placeholder {}.", crate::vault_registry::HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER)
                    },
                    "token": {"type": "string", "minLength": 1}
                },
                "required": ["action", "token"],
                "additionalProperties": false
            }
        ]
    })
}

/// Per-Vault overrides of instance-wide defaults.  Absent means "inherit",
/// which is a different statement from any particular value, so both tools
/// describe them the same way.
fn archive_folder_schema() -> Value {
    json!({
        "type": "string",
        "description": "Optional per-Vault archive folder for archive_note. Absent means the instance-wide default applies."
    })
}

fn commit_identity_schema() -> Value {
    json!({
        "type": "object",
        "description": "Optional per-Vault commit author identity. Absent means the instance-wide default applies.",
        "properties": {
            "name": {"type": "string", "minLength": 1},
            "email": {"type": "string", "minLength": 1}
        },
        "required": ["name", "email"],
        "additionalProperties": false
    })
}

fn exclude_patterns_schema() -> Value {
    json!({
        "type": "array",
        "items": {"type": "string"},
        "default": [],
        "description": "Glob patterns for paths this Vault's index ignores. Replaces the stored list wholesale; an empty array clears it."
    })
}

pub(super) fn read_tools_list() -> Vec<Value> {
    vec![
        json!({"name":"list_vaults", "description":"Discover the Vault collection, its registry and collection revisions, redacted credentials, status, and capabilities before calling any Vault-dependent tool. collection_revision counts Vault collection status changes and does not advance on note writes; to tell whether a collection read is current, use that read's participants. index_turn is running while a Vault indexes and waiting while its indexing is queued behind another Vault's or paused to let one through; search says what the Vault answers meanwhile.", "inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"search_notes", "description":collection_description("Search one Vault or all enabled Vaults. Every hit is Vault-qualified. Hits are compact by default: each names its note and carries a snippet of at most 200 characters, centred on the first matched word in keyword mode and otherwise the start of the matched chunk, except for a #tag query, where it names the matched tag. get_note returns the content. Pass detail: \"full\" to get the whole matched chunk, the note's outbound links, its tags and aliases and the chunk_id on every hit instead of the snippet. Results are ranked and may include notes that do not contain the query's words, so to learn which notes contain exactly a given string, or how many times, use find_text."), "inputSchema":{"type":"object","properties":{"scope":scope_schema(),"query":{"type":"string","minLength":1},"mode":{"type":"string","enum":["semantic","keyword"],"default":"semantic"},"limit":{"type":"integer","minimum":1,"maximum":50,"default":10},"per_note_cap":{"type":"integer","minimum":1,"maximum":10,"default":2},"layers":{"type":"array","items":{"type":"string"},"default":[]},"detail":{"type":"string","enum":["compact","full"],"default":"compact","description":"compact returns a snippet per hit; full returns the matched chunk, outbound links and metadata."}},"required":["scope","query"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"get_note", "description":"Read one exact Note from its authoritative Vault Markdown directory. note.content is always the file exactly as written, including any saved query definitions; no argument ever returns computed rows in its place. note.metadata holds the frontmatter's tags, aliases and remaining properties, the same values get_frontmatter returns, and is null when the frontmatter does not parse, in which case the note is still returned whole so it can be repaired. saved_queries lists the Note's saved queries (fenced base blocks) in document order, each with the name to pass to evaluate_saved_query, or null for one without a name. For a long note, get_note_outline lists its headings with their sizes and get_note_section returns only the sections you name.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"slug":{"type":"string","minLength":1}},"required":["vault_id","slug"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        get_note_outline_tool_schema(),
        get_note_section_tool_schema(),
        json!({"name":"get_note_links", "description":"Read outgoing links and backlinks for one exact Vault Note.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"slug":{"type":"string","minLength":1}},"required":["vault_id","slug"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"resolve_wikilink", "description":"Resolve a wikilink target within exactly one Vault.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"target":{"type":"string","minLength":1}},"required":["vault_id","target"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        tree_tool(),
        collection_tool(
            "get_stats",
            "Return grouped statistics for one Vault or all enabled Vaults.",
        ),
        collection_tool(
            "get_graph",
            "Return grouped graphs for one Vault or all enabled Vaults.",
        ),
        json!({"name":"get_frontmatter", "description":"Read one exact Note's frontmatter metadata — tags, aliases, and properties — from its authoritative Vault Markdown directory, without returning the Markdown body. A note without a frontmatter block returns an empty/default projection rather than an error. Also returns the note's content_hash — the same string get_note reports — so a hash-protected write can be prepared without reading the body.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"slug":{"type":"string","minLength":1}},"required":["vault_id","slug"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"list_note_attachments", "description":"List the existing attachments one Note references, without returning the Note's full content. Every non-Markdown file the Note points at counts, not only the types get_attachment can fetch back.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"slug":{"type":"string","minLength":1}},"required":["vault_id","slug"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"get_attachment", "description":"Fetch one attachment's bytes, addressed by relative_path exactly as list_note_attachments reports it. Fetchable types are narrower than the set Hatchdoor manages: png, jpg, jpeg, gif, webp, svg, avif, bmp, pdf and canvas (an Obsidian canvas, returned as its JSON text). A file of any other type - video, audio, data, an archive - is listed, moved, renamed and deleted like any other attachment but is refused here, so do not assume every path list_note_attachments returns can be fetched. encoding \"url\" (the default) returns an absolute HTTP download_url built on the server's configured public address if one is set, else on the address the client reached this MCP endpoint on, as reported by a reverse proxy's Forwarded or X-Forwarded-Proto/X-Forwarded-Host headers; encoding \"base64\" returns inline base64 content instead, for a client that cannot make an out-of-band HTTP request or cannot obtain the download URL's own credential, bounded by the same size limit as import_attachment's base64 path.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema(),"relative_path":{"type":"string","minLength":1},"encoding":{"type":"string","enum":["url","base64"],"default":"url"}},"required":["vault_id","relative_path"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"get_attachment_import_config", "description":"Report how to upload an attachment into one Vault: the available methods (the HTTP endpoint and the base64 import_attachment tool), their size limits in bytes, the allowed file extensions, and whether uploads are currently possible at all. Call before uploading an attachment to that Vault.", "inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema()},"required":["vault_id"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        query_notes_tool_schema(),
        find_link_problems_tool_schema(),
        find_text_tool_schema(),
        evaluate_saved_query_tool_schema(),
        json!({"name":"recently_modified", "description":collection_description("List recently modified Notes for one Vault or all enabled Vaults."), "inputSchema":{"type":"object","properties":{"scope":scope_schema(),"limit":{"type":"integer","minimum":1,"maximum":25,"default":5}},"required":["scope"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"read_docs", "description":"Read Hatchdoor's own manual, the one bundled with this running version. With no page, returns the Home page plus the name and title of every page; with a page name, returns that page as Markdown, its links to other pages pointing at page names you can pass back here. Takes no Vault and works during model setup. A name that matches no page is the structured docs_page_not_found error.", "inputSchema":{"type":"object","properties":{"page":{"type":"string","minLength":1,"description":"A page name from the index or a link, such as guides/how-to-set-up-a-git-backed-vault. Omit it for the index."}},"additionalProperties":false},"annotations":read_only_tool_annotations()}),
        json!({"name":"search_docs", "description":"Search Hatchdoor's own manual by plain, case-insensitive word matching: pages holding a punctuated query word such as find_text exactly as typed rank first, then pages whose title matches, then pages whose headings match, then body text. Returns up to five pages, best first, each with its name, title and a matching line; read a page with read_docs. Takes no Vault, uses no search model and works during model setup. A query that matches nothing returns an empty list.", "inputSchema":{"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"],"additionalProperties":false},"annotations":read_only_tool_annotations()}),
    ]
}

pub(super) fn management_tools_list() -> Vec<Value> {
    let vault_control = |name: &str, description: &str| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type":"object","properties":{
                "vault_id": vault_id_schema(),
                "expected_registry_revision":{"type":"integer","minimum":0}
            },"required":["vault_id","expected_registry_revision"],"additionalProperties":false},
            "annotations": super::write_tool_annotations(true, false)
        })
    };
    vec![
        json!({
            "name": "create_vault",
            "description": "Create a Vault, which the key's person then owns, and which joins the Vaults picked for the key. Needs a key at manage. Read expected_registry_revision from list_vaults first; the create is rejected if the registry moved since. The registry assigns the immutable Vault ID after a successful create; use list_vaults to discover it. A local or existing_git source needs an admin key, or the shared token from 2.x while it is at manage, or it is refused with vault_folder_needs_admin, and must name a folder inside the Vault mount (VAULT_PATH), after symlinks and .. are resolved; any other folder is refused with vault_path_outside_mount, which is not retryable: an admin can add such a folder in the web app. A new_folder source needs no folder from you, and neither does managed_git: its clone goes into a home folder named after the Vault, and list_vaults then shows it as existing_git with downloaded true. On an instance without a people folder an admin key's clone goes into Hatchdoor's own state directory instead, and so does one of the shared token from 2.x while nobody has set the instance up; any other key is refused with no_people_folder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "expected_registry_revision": {"type":"integer","minimum":0,"description":"The registry_revision most recently read from list_vaults. A mismatch rejects the create rather than racing another writer."},
                    "name": {"type":"string","minLength":1},
                    "enabled": {"type":"boolean","default":true},
                    "source": new_vault_source_schema(),
                    "exclude_patterns": exclude_patterns_schema(),
                    "https_credentials": https_credentials_input_schema(),
                    "archive_folder": archive_folder_schema(),
                    "commit_identity": commit_identity_schema()
                },
                "required": ["expected_registry_revision","name","source"],
                "additionalProperties": false
            },
            "annotations": super::write_tool_annotations(true, false)
        }),
        json!({
            "name": "edit_vault",
            "description": "Rename a Vault or change its settings and its Git settings, with optimistic registry revision control. Needs a key at manage and a Vault its person owns, or an admin key for any Vault. This replaces the definition wholesale rather than patching named fields: read the Vault from list_vaults, change what you mean to change, and send the rest back unchanged. name and source are required for that reason, and an omitted exclude_patterns, archive_folder, or commit_identity clears the stored value rather than preserving it. The one exception is https_credentials, whose explicit keep|remove|replace action exists so a secret never has to be resent to survive an edit. An edit that moves a local or existing_git Vault to another folder needs an admin key, or the shared token from 2.x while it is at manage, and must move it inside the Vault mount (VAULT_PATH), or it is refused with vault_path_outside_mount; a Vault an admin added outside the mount keeps its folder and stays editable in every other field, so send its path back unchanged. When list_vaults shows no path, as to most keys at manage, leave path or repository_path out, and the Vault keeps its folder. Naming one with such a key is refused with vault_folder_needs_admin.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "vault_id": vault_id_schema(),
                    "expected_registry_revision": {"type":"integer","minimum":0,"description":"The registry_revision most recently read from list_vaults. A mismatch rejects the edit rather than overwriting a concurrent change."},
                    "name": {"type":"string","minLength":1},
                    "source": edited_vault_source_schema(),
                    "exclude_patterns": exclude_patterns_schema(),
                    "https_credentials": https_credentials_patch_schema(),
                    "confirm_identity_change": {
                        "type": "boolean",
                        "default": false,
                        "description": "Consent to an edit that repoints this Vault at different content: its path, repository URL, branch, or subdirectory. Changing any of those makes the indexed notes a different set, so the edit is refused until this is true, and the Vault must be disabled first (disable_vault) — an identity change on an enabled Vault is refused whatever this says. Changing mode, poll_interval_secs, name, credentials, exclusions, archive folder, or commit identity is not an identity change and needs none of this. Leave it false for ordinary edits so an accidental repoint is caught rather than applied."
                    },
                    "archive_folder": archive_folder_schema(),
                    "commit_identity": commit_identity_schema()
                },
                "required": ["vault_id","expected_registry_revision","name","source"],
                "additionalProperties": false
            },
            "annotations": super::write_tool_annotations(true, false)
        }),
        vault_control("enable_vault", "Enable exactly one Vault definition."),
        vault_control(
            "disable_vault",
            "Disable exactly one Vault definition without deleting its files.",
        ),
        vault_control(
            "disconnect_vault",
            "Disconnect exactly one Vault definition without deleting local files, checkouts, Git history, or credentials outside its registry record.",
        ),
        json!({"name":"sync_vault","description":"Request immediate managed-Git synchronization for exactly one eligible Vault.","inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema()},"required":["vault_id"],"additionalProperties":false},"annotations":super::write_tool_annotations(false, true)}),
        json!({"name":"retry_vault","description":"Retry exactly one Vault's failed operation now. On a Vault with Git it retries the sync or commit. On a plain local folder Vault it looks at the folder again: one that can be read again becomes active and is indexed, and one that still cannot is refused with retryable vault_unavailable and the reason.","inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema()},"required":["vault_id"],"additionalProperties":false},"annotations":super::write_tool_annotations(false, true)}),
        json!({"name":"publish_recovery_branch","description":"Publish exactly one Two-way Vault's side of a sync conflict to its recovery branch, hatchdoor-recovery/<branch>/<vault_id> on the Vault's remote, so the conflict can be resolved on the Git host or in another clone. Only allowed while the Vault's capabilities.publish_recovery is true, which means its git_error is managed_git_conflict. Pending saves are committed first. The push only ever fast-forwards the recovery branch: it never force-pushes, never touches the configured branch, and never deletes a branch. If someone added commits to the recovery branch, the publish is refused rather than overwriting them. Returns once admitted (schedule queued, or coalesced with a request already pending); read the outcome from list_vaults, whose recovery_branch names the branch and the published commit, or carries an error explaining a refusal. Once the configured branch contains the resolution, the Vault's next sync resumes on its own and recovery_branch clears; the branch itself stays on the remote.","inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema()},"required":["vault_id"],"additionalProperties":false},"annotations":super::write_tool_annotations(false, true)}),
        json!({"name":"refresh_vault","description":"Request one Vault's next index turn: Hatchdoor re-scans that Vault's Markdown and republishes the snapshot get_tree, get_graph, get_stats, recently_modified, search_notes and query_notes project from. Call this when one of those reads comes back with partial: true and a stale participant for the Vault. This is not sync_vault: it contacts no Git remote and works on any enabled Vault with usable local Markdown. It returns as soon as the turn is admitted, not when the turn finishes — schedule is queued, or coalesced when a turn for that Vault is already pending — so observe the outcome by re-reading a collection read's freshness fields rather than by this response.","inputSchema":{"type":"object","properties":{"vault_id":vault_id_schema()},"required":["vault_id"],"additionalProperties":false},"annotations":super::write_tool_annotations(false, true)}),
    ]
}

/// The description does the steering here. An agent that reads a definition
/// and rebuilds it as a `query_notes` call can drop or reinterpret a
/// condition, which is what this tool exists to prevent (#277).
fn evaluate_saved_query_tool_schema() -> Value {
    json!({
        "name": "evaluate_saved_query",
        "description": collection_description("Evaluate one saved query stored in a Note and return the Notes it selects as structured rows. Use this rather than reading the definition in get_note and rebuilding it as a query_notes call: the definition is evaluated exactly as its author wrote it. get_note's saved_queries lists what a Note holds and the names to pass. The saved query always reads the Vault its Note lives in; there is no scope argument. status is populated (rows holds at least one row) or empty (every Note was checked and none qualified). Each row carries the matched Note's vault_id, title, slug and relative_path, and cells, one value per entry in columns, in the same order; a property the Note does not carry is null. truncated is present when more Notes qualified than rows holds, with reason definition_limit (the view's own limit) or ceiling (Hatchdoor's cap of 500 rows). ignored names presentation instructions such as groupBy that were not carried out; the rows are complete without them. Every request that reaches no answer is a structured error, never an empty result: no_saved_queries (the Note holds none), saved_query_name_required (name omitted while the Note holds several; the message lists the names), saved_query_not_found (no saved query has that name), saved_query_name_ambiguous (several share it), saved_query_refused (the definition uses something Hatchdoor cannot evaluate; the message names it), saved_query_stopped (evaluating it would pass Hatchdoor's ceiling). The rows come from the Vault's published index, like a collection read's."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "vault_id": vault_id_schema(),
                "slug": {"type": "string", "minLength": 1, "description": "The Note holding the saved query."},
                "name": {"type": "string", "minLength": 1, "description": "The saved query's name, as get_note's saved_queries reports it. Omit it only when the Note holds exactly one saved query."}
            },
            "required": ["vault_id", "slug"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations(),
    })
}

/// `get_note_outline` (#502). The description has to say what a section's
/// size measures, since that number is what an agent budgets a read on.
fn get_note_outline_tool_schema() -> Value {
    json!({
        "name": "get_note_outline",
        "description": "List one exact Note's headings and sizes without returning any of its text, read from its authoritative Vault Markdown directory. Use it on a long note to choose which sections to read with get_note_section. Returns the note's content_hash (the same string get_note reports, so a hash-protected write can follow), size_bytes for the whole file, frontmatter_bytes, opening_text_bytes for the text between the frontmatter and the first heading, and headings in document order. Each heading has its text without the '#' characters, its level (1 to 6), its heading_path (the headings above it and its own text joined with ' > ', the form a search_notes hit's heading_path has) and size_bytes, the size of its section: the heading line and everything under it up to the next heading of the same or a higher level, subsections included, which is exactly what get_note_section returns for it and what replace_section replaces. A '#' line inside a fenced code block is not a heading. A note with no headings returns an empty list, not an error.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "vault_id": vault_id_schema(),
                "slug": {"type": "string", "minLength": 1}
            },
            "required": ["vault_id", "slug"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

/// `get_note_section` (#502). The description has to keep an agent from
/// handing a section to `update_note` as if it were the whole note.
fn get_note_section_tool_schema() -> Value {
    json!({
        "name": "get_note_section",
        "description": "Read whole sections of one exact Note, picked by heading, without the rest of the note. The note is read once from its authoritative Vault Markdown directory and the reply has one entry per requested heading, in the order asked. A section is the heading line and everything under it up to the next heading of the same or a higher level, subsections included: the span replace_section replaces. A found entry has requested (the string you sent), the heading_path it resolved to, its level, and the text in section, byte for byte as the file holds it. This is part of a note, never a whole one: do not pass it to update_note, which replaces the entire note. A string that matches nothing has error.code heading_not_found in its entry. One that matches several headings has heading_ambiguous, with error.matches listing each matching heading_path to ask for next; two headings that share a full heading path cannot be told apart. The other entries still come back. The reply's content_hash is the whole note's, the same string get_note reports, so edit_note or replace_section can follow. The frontmatter and the text before the first heading are not sections: use get_frontmatter or get_note for those. Call get_note_outline first when you do not know the headings.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "vault_id": vault_id_schema(),
                "slug": {"type": "string", "minLength": 1},
                "headings": {
                    "type": "array",
                    "items": {"type": "string", "minLength": 1},
                    "minItems": 1,
                    "maxItems": crate::vault_read::MAX_SECTION_HEADINGS,
                    "description": "One to ten headings. Each is a heading's exact text without its '#' characters, such as Filing rules, or a heading path such as Rules > Filing rules, as get_note_outline and search_notes report it. A string that is the text of exactly one heading selects it; otherwise it is read as a heading path. Matching is exact, including case. An empty list, an empty string or more than ten is refused with the structured invalid_heading_selection error."
                }
            },
            "required": ["vault_id", "slug", "headings"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

/// One paged list of findings, not an automatic judgement about a Vault.
fn find_link_problems_tool_schema() -> Value {
    json!({
        "name": "find_link_problems",
        "description": collection_description("List one Vault's link findings. kind is broken_links, orphans or dead_ends. No score or repair. Each finding asks for a judgement: isolated notes can be useful and missing targets intentional. An orphan has no resolved links in or out, as in statistics. A note linking out but never linked to appears under neither orphans nor dead ends. Dead ends have no resolved outgoing links. Broken findings group missing or ambiguous wiki targets and missing Markdown note targets as written, embeds of notes included, with source notes. Code and attachment embeds are ignored. All readable layers participate. total counts findings; pass next_cursor as cursor to page. Works read-only and in batch."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "vault_id": vault_id_schema(),
                "kind": {"type": "string", "enum": ["broken_links", "orphans", "dead_ends"]},
                "limit": {"type": "integer", "minimum": 1, "maximum": crate::vault_read::LINK_FINDINGS_MAX_LIMIT, "default": crate::vault_read::LINK_FINDINGS_DEFAULT_LIMIT},
                "cursor": {"type": "string", "description": "The previous page's next_cursor. Omit for the first page."}
            },
            "required": ["vault_id", "kind"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

/// `find_text` (ADR-46). The description has to keep an agent from reaching
/// for `search_notes` when the question is exact, and has to say the two
/// things that differ from its neighbours: it reads every layer, and it reads
/// the files rather than the index.
fn find_text_tool_schema() -> Value {
    json!({
        "name": "find_text",
        "description": collection_description("Find every Note in one Vault, or all enabled Vaults, that contains one literal string, with how many times each contains it. Use it for exact questions: does anything still say the old name, did a bulk edit land everywhere, which notes cite this path or ID. Nothing is ranked and there is no score: a Note either contains the string or it does not, and Notes come back ordered by path. Every character means itself, so there are no wildcards or patterns, and one call takes one string. The string is looked for in three places, and each occurrence is counted under its place: the body, the frontmatter block (aliases, tags and properties as written), and the Vault-relative file path. Case is ignored unless case_sensitive is true. Accents always count, so resume does not match résumé. total_notes and total_occurrences are true for the whole scope even when limit cut the list, and truncated says when it did; there is no paging, so narrow with path_prefix or raise limit. Unlike search_notes this covers every layer unless layers narrows it, and each Note reports its layer. Each Note's text is read from its Markdown file when the call runs, so an edit is matched at once, with no wait for indexing. Only the list of Notes comes from the index, so a Note created in the last few seconds can be absent; its Vault usually reports stale meanwhile. Occurrences are counted without overlap. A Note whose file could not be read is listed in unread and was not checked, so check total_unread is 0 before treating an empty result as proof."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "scope": scope_schema(),
                "text": {"type": "string", "minLength": 1, "maxLength": 4096, "description": "The literal string to find. Punctuation, brackets and spaces are matched as written. An empty string is refused with the structured invalid_text_match error."},
                "case_sensitive": {"type": "boolean", "default": false, "description": "true matches case exactly. The composed and decomposed Unicode forms of an accented letter are equal either way."},
                "layers": {"type": "array", "items": {"type": "string"}, "default": [], "description": "Omit to cover every layer. Otherwise only the named layers, with default naming the default surface. A name no Vault in scope declares is the structured invalid_layer_selection error, as in search_notes."},
                "path_prefix": {"type": "string", "minLength": 1, "description": "Only Notes inside this Vault-relative folder, at any depth, such as 40-reference/Parenting. Matched case-insensitively and by whole path segment, so notes never selects notes-archive or a note notes.md beside the folder."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Maximum Notes to return. The totals count every match regardless."},
                "snippets_per_note": {"type": "integer", "minimum": 0, "maximum": 3, "default": 3, "description": "Matched lines shown per Note, one per line, each cut to about 200 characters with its place and line number. 0 returns counts only."}
            },
            "required": ["scope", "text"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

/// `query_notes` gets its own builder rather than a one-line entry: the tool is
/// only usable if an agent can tell it apart from `search_notes`, and the
/// operators' exact semantics — which one selects an absent property, what a
/// list compares equal to — are not guessable from their names.
fn query_notes_tool_schema() -> Value {
    json!({
        "name": "query_notes",
        "description": collection_description("Select the Notes in one Vault, or all enabled Vaults, whose tags, path, or frontmatter properties satisfy stated conditions. This selects rather than searches: a Note either qualifies or it does not, results are unranked and in a stable order, and no embedding is involved, so a Vault that is still being indexed answers in full. Use it when the answer is decided by what a Note is - every note tagged project/active, everything under 40-reference, notes whose review-date is before today. Use search_notes when the answer is decided by what a Note says. Unlike search_notes this reads every layer, so it selects demoted Notes that a default search would not return, and it takes no layers argument."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "scope": scope_schema(),
                "conditions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 50,
                    "description": "Every condition must hold for a Note to qualify. At least one is required; there is no whole-Vault query - use get_tree or recently_modified for that.",
                    "items": {
                        "oneOf": [
                            {
                                "type": "object",
                                "properties": {
                                    "type": {"const": "tag"},
                                    "tag": {"type": "string", "minLength": 1, "description": "A tag, with or without its leading #. Matched case-insensitively and includes nested tags: project selects project and project/active, never projects."}
                                },
                                "required": ["type", "tag"],
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": {"const": "path_prefix"},
                                    "prefix": {"type": "string", "minLength": 1, "description": "A Vault-relative folder, such as 40-reference/Parenting; selects the Notes inside it, at any depth. Matched case-insensitively and by whole path segment, so notes never selects notes-archive or a note notes.md beside the folder."}
                                },
                                "required": ["type", "prefix"],
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": {"const": "property"},
                                    "name": {"type": "string", "minLength": 1, "description": "A frontmatter property name, matched exactly and case-sensitively. tags and aliases are refused here rather than answering missing for every Note: select by tag with a tag condition, and name either in properties to have it returned."},
                                    "operator": {
                                        "type": "string",
                                        "enum": ["eq", "ne", "lt", "lte", "gt", "gte", "exists", "missing", "empty", "not_empty"],
                                        "description": "eq/ne/lt/lte/gt/gte each need a value; exists/missing/empty/not_empty must not carry one. Only missing selects a Note that lacks the property - ne does not. eq against a multi-value property matches when any entry equals the value. Ordered comparison works between two numbers, two strings, or two booleans, and selects nothing across types; strings compare byte-wise, which orders ISO-8601 dates correctly. empty means present but null, blank, an empty list, or an empty mapping."
                                    },
                                    "value": {"description": "The value to compare against, for the six comparing operators."}
                                },
                                "required": ["type", "name", "operator"],
                                "additionalProperties": false
                            }
                        ]
                    }
                },
                "properties": {
                    "type": "array",
                    "items": {"type": "string", "minLength": 1},
                    "maxItems": 50,
                    "default": [],
                    "description": "Frontmatter property names to return on each row. A name a Note does not carry is omitted from that row rather than returned as null. tags and aliases may be named here and come back as lists.",
                },
                "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 50, "description": "Maximum rows to return. The response reports truncated: true when more Notes qualified."}
            },
            "required": ["scope", "conditions"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

/// Appended to every collection read's description (#259), so a caller
/// reading any one of these tools learns from it alone whether a result is
/// current and what to do when it is not. `refresh_vault`, which it points
/// at, is not advertised in read-only mode, hence the reread advice beside
/// it. The `collection_revision` sentence follows
/// `VaultCollectionState::collection_revision`.
const COLLECTION_FRESHNESS: &str = "Every result says whether it is current, in participants[].state, one entry per Vault read: fresh, stale, not_searchable (semantic search only: some or all of the notes searched in that Vault have no embeddings, because they are not embedded yet or sit in a demoted layer with layer embedding switched off; any hits it returned still count, and keyword search reaches every note) or unavailable (nothing read; see its error; under a one-Vault scope the read fails with that error instead). partial is true when any participant is not fresh. A stale participant is still answered, but its part may be behind its Markdown: usually it is a prior index generation served while a turn catches up. When a participant reports stale, call refresh_vault for that Vault (write mode only; read-only callers read again in a few seconds, since a turn is usually already queued). A successful Hatchdoor write marks its index stale before returning; outside edits can still look fresh until the watcher notices them. collection_revision does not answer any of this. It counts Vault collection status changes (a Vault added, edited, enabled, disabled or disconnected, or its index, Git, watcher or local-file status moving) and does not track note content: a note write does not advance it, and the index turn that follows moves it only through the Vault's index status.";

fn collection_description(summary: &str) -> String {
    format!("{summary} {COLLECTION_FRESHNESS}")
}

fn collection_tool(name: &str, description: &str) -> Value {
    json!({"name":name,"description":collection_description(description),"inputSchema":{"type":"object","properties":{"scope":scope_schema()},"required":["scope"],"additionalProperties":false},"annotations":read_only_tool_annotations()})
}

/// `get_tree` no longer shares [`collection_tool`]'s scope-only schema: it takes
/// three optional narrowing arguments (#192) that `get_stats` and `get_graph`
/// deliberately do not.
///
/// The description carries its own weight here. An agent choosing between a
/// whole-Vault dump and a one-kilobyte orientation call has nothing else to go
/// on, so the cheap call is named in it rather than left to be discovered.
fn tree_tool() -> Value {
    json!({
        "name": "get_tree",
        "description": collection_description("Return grouped explorer trees for one Vault or all enabled Vaults. With no folder, max_depth or include_notes the entire Vault is returned, which is large. To see a Vault's shape cheaply, call with include_notes false: that returns every folder at every level with its note count and no notes. Use folder to read one subtree, and max_depth to stop descending. Every folder reports note_count, the notes directly inside it; a folder held back by max_depth is marked truncated."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "scope": scope_schema(),
                "folder": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Vault-relative folder to return as the tree root, such as \"40-reference/Parenting\". Matched case-insensitively. A folder that does not exist is an error, not an empty tree. Defaults to the whole Vault."
                },
                "max_depth": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "How far below the starting folder to descend, the starting folder being depth 0. A folder at this depth is listed with its note count but not expanded. Defaults to unlimited."
                },
                "include_notes": {
                    "type": "boolean",
                    "default": true,
                    "description": "Whether notes appear at all. Folders and their note counts are returned either way."
                }
            },
            "required": ["scope"],
            "additionalProperties": false
        },
        "annotations": read_only_tool_annotations()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_catalogue_requires_explicit_scope_and_retires_legacy_tools() {
        let tools = read_tools_list();
        let named = |name: &str| {
            tools
                .iter()
                .find(|tool| tool["name"] == name)
                .unwrap_or_else(|| panic!("{name} is advertised"))
        };
        for name in [
            "search_notes",
            "get_tree",
            "get_stats",
            "get_graph",
            "recently_modified",
        ] {
            let tool = named(name);
            assert!(
                tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("scope"))
            );
        }
        for name in [
            "get_note",
            "get_note_links",
            "resolve_wikilink",
            "get_attachment",
            "get_attachment_import_config",
        ] {
            let tool = named(name);
            assert!(
                tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("vault_id"))
            );
        }
        for retired in ["refresh_index", "layer_diagnostics", "get_git_sync_status"] {
            assert!(!tools.iter().any(|tool| tool["name"] == retired));
        }
    }

    #[test]
    fn only_get_tree_advertises_the_tree_narrowing_arguments() {
        let tools = read_tools_list();
        let named = |name: &str| {
            tools
                .iter()
                .find(|tool| tool["name"] == name)
                .unwrap_or_else(|| panic!("{name} is advertised"))
        };

        let tree = named("get_tree");
        let properties = &tree["inputSchema"]["properties"];
        for argument in ["folder", "max_depth", "include_notes"] {
            assert!(
                properties[argument].is_object(),
                "get_tree advertises {argument}"
            );
        }
        // Optional, so a caller passing only `scope` still reads the whole
        // tree, exactly as it did before #192.
        assert_eq!(
            tree["inputSchema"]["required"],
            json!(["scope"]),
            "the narrowing arguments must stay optional"
        );
        assert_eq!(properties["include_notes"]["default"], json!(true));
        assert_eq!(properties["max_depth"]["minimum"], json!(1));
        // The cheap orientation call has only the description to announce it.
        let description = tree["description"].as_str().expect("get_tree description");
        assert!(description.contains("include_notes"));

        // `get_stats` and `get_graph` shared `get_tree`'s schema builder until
        // this split. They take scope and nothing else, and still do.
        for name in ["get_stats", "get_graph"] {
            assert_eq!(
                named(name)["inputSchema"]["properties"]
                    .as_object()
                    .unwrap_or_else(|| panic!("{name} has properties"))
                    .keys()
                    .collect::<Vec<_>>(),
                vec!["scope"],
                "{name} takes scope alone"
            );
        }
    }

    /// Every tool whose result is the shared envelope says, in its own
    /// description, how to read the envelope's freshness (#259). The set is
    /// discovered from the advertised output schemas, so a new collection
    /// read without the paragraph fails here, and then pinned, so one that
    /// stops returning the envelope is noticed too.
    #[test]
    fn every_collection_read_describes_its_own_freshness() {
        let mut checked = Vec::new();
        for tool in read_tools_list() {
            let name = tool["name"].as_str().expect("tool name");
            let schema = serde_json::to_value(
                results::output_schema_for(name).unwrap_or_else(|| panic!("{name} has a schema")),
            )
            .expect("schema serializes");
            if schema["properties"]["participants"].is_null() {
                continue;
            }
            let description = tool["description"].as_str().expect("description");
            assert!(
                description.ends_with(COLLECTION_FRESHNESS),
                "{name} must carry the freshness paragraph"
            );
            checked.push(name.to_owned());
        }
        checked.sort();
        assert_eq!(
            checked,
            [
                "evaluate_saved_query",
                "find_link_problems",
                "find_text",
                "get_graph",
                "get_stats",
                "get_tree",
                "query_notes",
                "recently_modified",
                "search_notes",
            ]
        );
    }

    /// A caller arriving at `collection_revision` from `list_vaults` or from
    /// an output schema meets the same statement as one reading a
    /// collection read's description.
    #[test]
    fn collection_revision_is_described_wherever_a_caller_meets_it() {
        let tools = read_tools_list();
        let list_vaults = tools
            .iter()
            .find(|tool| tool["name"] == "list_vaults")
            .expect("list_vaults is advertised");
        assert!(
            list_vaults["description"]
                .as_str()
                .expect("description")
                .contains("does not advance on note writes")
        );
        for name in ["get_tree", "list_vaults"] {
            let schema = serde_json::to_value(results::output_schema_for(name).expect("schema"))
                .expect("schema serializes");
            let described = schema["properties"]["collection_revision"]["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{name} describes collection_revision"))
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                described.contains("note write does not advance it"),
                "{name}: {described}"
            );
        }
        assert!(crate::mcp::config::SERVER_INSTRUCTIONS.contains("not note content"));
    }

    #[test]
    fn management_catalogue_uses_revisioned_shared_contracts() {
        let tools = management_tools_list();
        for name in [
            "edit_vault",
            "enable_vault",
            "disable_vault",
            "disconnect_vault",
            "sync_vault",
            "retry_vault",
            "refresh_vault",
        ] {
            let tool = tools
                .iter()
                .find(|tool| tool["name"] == name)
                .expect("tool");
            assert!(
                tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("vault_id")),
                "{name}"
            );
        }
        let create = tools
            .iter()
            .find(|tool| tool["name"] == "create_vault")
            .expect("create");
        assert!(
            create["inputSchema"]["required"]
                .as_array()
                .unwrap()
                .contains(&json!("expected_registry_revision"))
        );
        assert!(
            !create["inputSchema"]["required"]
                .as_array()
                .unwrap()
                .contains(&json!("vault_id")),
            "the shared registry assigns IDs only after a successful create"
        );
    }

    /// Issue #132's last acceptance criterion, `edit_vault` half: `source`'s
    /// `inputSchema` carries no nested `additionalProperties: false` (only
    /// the outer args object does — see `management_tools_list`'s literal
    /// JSON above), and `EditVaultArgs.source` deserializes straight into
    /// the real `vault_registry::VaultSource`, which already accepts
    /// `poll_interval_secs` on an `existing_git` source. This proves the
    /// Rust-level parse actually succeeds, not just that the schema doesn't
    /// forbid it.
    #[test]
    fn edit_vault_args_accept_the_schedule_on_an_existing_git_source() {
        let value = json!({
            "vault_id": "018f47a0-7768-4d0c-8da3-5aa28d1c31c7",
            "expected_registry_revision": 0,
            "name": "Existing checkout",
            "source": {
                "type": "existing_git",
                "repository_path": "/tmp/hatchdoor-mcp-test-repo",
                "repository_url": "https://example.test/notes.git",
                "branch": null,
                "vault_subdirectory": null,
                "mode": "pull_only",
                "poll_interval_secs": 60
            },
            "exclude_patterns": []
        });
        let args: EditVaultArgs = serde_json::from_value(value)
            .expect("edit_vault must accept poll_interval_secs on an existing_git source");
        assert!(matches!(
            args.source,
            crate::vault_management::DescribedSource::ExistingGit {
                poll_interval_secs: 60,
                ..
            }
        ));
    }

    /// Same acceptance criterion, `create_vault` half: `create_vault_tool`
    /// parses straight into the collection core's `CreateVaultRequest`, which embeds the
    /// same `VaultSource`.
    #[test]
    fn create_vault_request_accepts_the_schedule_on_an_existing_git_source() {
        let value = json!({
            "expected_registry_revision": 0,
            "name": "Existing checkout",
            "source": {
                "type": "existing_git",
                "repository_path": "/tmp/hatchdoor-mcp-test-repo",
                "repository_url": "https://example.test/notes.git",
                "branch": null,
                "vault_subdirectory": null,
                "mode": "pull_only",
                "poll_interval_secs": 60
            }
        });
        let request: CreateVaultRequest = serde_json::from_value(value)
            .expect("create_vault must accept poll_interval_secs on an existing_git source");
        assert!(matches!(
            request.source,
            crate::vault_management::DescribedSource::ExistingGit {
                poll_interval_secs: 60,
                ..
            }
        ));
    }

    /// The advertised `source` schema is the only thing a first `create_vault`
    /// has to go on: there is no stored definition to copy from yet, and
    /// `VaultSource` carries `deny_unknown_fields`, so a schema that overstates
    /// or understates what is required sends an agent into rejections it
    /// cannot correct. Each variant's declared `required` must therefore be
    /// exactly what the deserializer accepts as a minimal source.
    #[test]
    fn advertised_vault_source_variants_match_the_deserializer() {
        use crate::vault_management::DescribedSource as VaultSource;

        let schema = new_vault_source_schema();
        let variants = schema["oneOf"].as_array().expect("oneOf variants");
        let minimal = [
            ("new_folder", json!({"type":"new_folder"})),
            (
                "local",
                json!({"type":"local","path":"/tmp/hatchdoor-source-schema"}),
            ),
            (
                "existing_git",
                json!({"type":"existing_git","repository_path":"/tmp/hatchdoor-source-schema","mode":"local_history"}),
            ),
            (
                "managed_git",
                json!({"type":"managed_git","repository_url":"https://example.test/notes.git","mode":"pull_only"}),
            ),
        ];
        assert_eq!(variants.len(), minimal.len());

        for (title, value) in minimal {
            let variant = variants
                .iter()
                .find(|variant| variant["title"] == title)
                .unwrap_or_else(|| panic!("{title} is an advertised source variant"));

            let mut required: Vec<&str> = variant["required"]
                .as_array()
                .expect("required list")
                .iter()
                .map(|field| field.as_str().expect("required field name"))
                .collect();
            let mut supplied: Vec<&str> = value
                .as_object()
                .expect("minimal source object")
                .keys()
                .map(String::as_str)
                .collect();
            required.sort_unstable();
            supplied.sort_unstable();
            assert_eq!(required, supplied, "{title} required fields");

            // Every required field is also described, so an agent reading the
            // schema learns what to put in each one.
            for field in &required {
                assert!(
                    variant["properties"][field].is_object(),
                    "{title}.{field} is described"
                );
            }

            serde_json::from_value::<VaultSource>(value.clone())
                .unwrap_or_else(|error| panic!("{title} minimal source must deserialize: {error}"));

            // `additionalProperties: false` is not decoration: the
            // deserializer really does reject an invented field, so an agent
            // must not be led to guess one.
            let mut invented = value.clone();
            invented["definitely_not_a_field"] = json!("x");
            assert_eq!(variant["additionalProperties"], false);
            assert!(
                serde_json::from_value::<VaultSource>(invented).is_err(),
                "{title} must reject unknown fields"
            );
        }
    }

    /// The credential patch's whole reason to exist is that "keep" is
    /// distinguishable from "clear", so the advertised actions must be the
    /// ones the deserializer answers to.
    #[test]
    fn advertised_credential_actions_match_the_deserializer() {
        let schema = https_credentials_patch_schema();
        let actions: Vec<&str> = schema["oneOf"]
            .as_array()
            .expect("oneOf variants")
            .iter()
            .map(|variant| {
                variant["properties"]["action"]["const"]
                    .as_str()
                    .expect("action")
            })
            .collect();
        assert_eq!(actions, vec!["keep", "remove", "replace"]);

        for value in [
            json!({"action":"keep"}),
            json!({"action":"remove"}),
            json!({"action":"replace","token":"secret"}),
        ] {
            serde_json::from_value::<HttpsCredentialsPatch>(value.clone())
                .unwrap_or_else(|error| panic!("{value} must deserialize: {error}"));
        }
    }
}
