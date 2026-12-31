//! Shared-core, Vault-qualified reads over authoritative Markdown and the
//! disposable shared SQLite snapshot cache.

use schemars::JsonSchema;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};
use std::str::FromStr;

use crate::cache::{
    SqliteCache,
    vault_snapshots::{NoteBodies, VaultSnapshotRead},
};
use crate::people::VaultAccess;
use crate::search::LayerSelection;
use crate::vault::{Note, NoteLink, NoteLinks};
use crate::vault_error::VaultOperationError;
use crate::vault_registry::VaultId;
use crate::vault_runtime::{IndexedAssets, VaultCapabilities, VaultCollectionRuntime};

mod assets;
mod link_findings;
mod query;
mod saved_query;
mod sections;
mod text_match;

pub(crate) use assets::{AssetPathError, AssetReadError, ResolvedAsset, encode_relative_path};
pub use link_findings::{
    LINK_FINDINGS_DEFAULT_LIMIT, LINK_FINDINGS_MAX_LIMIT, LinkFinding, LinkFindingKind,
    LinkFindingsResponse,
};
pub use query::{NoteQuery, NoteQueryCondition, NoteQueryResponse, NoteQueryRow, PropertyOperator};
pub use saved_query::{
    SavedQueriesResponse, SavedQueryColumn, SavedQueryEmpty, SavedQueryEvaluation,
    SavedQueryIgnored, SavedQueryMarkerProblem, SavedQueryOutcome, SavedQueryRefusal,
    SavedQueryResult, SavedQueryRow, SavedQueryRows, SavedQuerySummary, SavedQueryTable,
    SavedQueryTruncation, SavedQueryTruncationReason,
};
pub use sections::{
    MAX_SECTION_HEADINGS, NoteOutline, NoteSection, NoteSectionEntry, NoteSectionError,
    NoteSectionErrorCode, NoteSectionMiss, NoteSectionsResponse, OutlineHeading,
};
pub use text_match::{
    TextMatchNote, TextMatchPlace, TextMatchPlaces, TextMatchRequest, TextMatchResponse,
    TextMatchSnippet, TextMatchUnread, TextMatchUnreadReason,
};

/// An explicit collection read target. There is deliberately no selected,
/// default, or sole-Vault variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultScope {
    One(VaultId),
    All,
}

impl VaultScope {
    /// Parse the `scope` a caller supplies — the literal `all`, or a canonical
    /// Vault ID. One implementation for both adapters: HTTP takes it from the
    /// `{scope}` path segment and MCP from a tool argument, and a scope one
    /// surface accepts must not be a scope the other refuses. Anything else is
    /// the structured `invalid_scope` failure.
    pub fn parse(raw: &str) -> Result<Self, VaultReadError> {
        if raw == "all" {
            return Ok(VaultScope::All);
        }
        VaultId::from_str(raw)
            .map(VaultScope::One)
            .map_err(|_| VaultReadError {
                code: "invalid_scope".to_string(),
                message: "scope must be the literal 'all' or a canonical Vault ID".to_string(),
                vault_id: None,
                retryable: false,
            })
    }
}

const DEFAULT_RECENT_LIMIT: usize = 5;

/// The default and bounds every collection read applies to `limit`, shared so
/// the two adapters cannot clamp differently, the web's recent list apart
/// ([`web_recent_limit`]). They mirror the legacy `/api/recently-modified` and
/// `/api/search` behaviour the Vault-scoped routes replaced, and match the
/// bounds the MCP tool schemas advertise.
pub(crate) fn clamp_recent_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_RECENT_LIMIT).clamp(1, 25)
}

/// The web's own bounds for the recent list (#850): the same default, and no
/// upper bound, because Home grows its list until every Note in scope is on
/// it. The tree read already answers with every Note in scope, so this gives a
/// caller nothing more to ask for. The MCP tool keeps its limit of 25.
pub(crate) fn web_recent_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_RECENT_LIMIT).max(1)
}

pub(crate) fn clamp_search_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(10).clamp(1, 50)
}

pub(crate) fn clamp_search_per_note_cap(per_note_cap: Option<usize>) -> usize {
    per_note_cap.unwrap_or(2).clamp(1, 10)
}

/// A tree read's `max_depth`, held to the minimum of 1 the tool schema
/// advertises. Depth 0 would return the starting folder with nothing inside it,
/// which is not a tree; a client that asks for it gets the shallowest real one
/// instead, the way every other out-of-range numeric argument here clamps
/// rather than refuses.
pub(crate) fn clamp_tree_max_depth(max_depth: Option<u32>) -> Option<u32> {
    max_depth.map(|depth| depth.max(1))
}

/// The `note_not_found` failure both adapters report when an exact read
/// resolves its slug to nothing on the caller's browse surface. Shared so a
/// Note withheld by the demo surface (#109) is indistinguishable from an absent
/// one on either surface, down to the message.
pub(crate) fn note_not_found(vault_id: VaultId, slug: &str) -> VaultOperationError {
    VaultOperationError::new(
        "note_not_found",
        format!("Note not found: {slug}"),
        Some(vault_id),
        false,
    )
}

/// Serializes as the flat scalar `docs/migrations/vault-scoped-clients.md`'s
/// envelope documents (the Vault ID's canonical text, or the literal
/// `"all"`), mirroring exactly what a caller passes as the `scope` path
/// segment — not serde's derived externally-tagged shape (`{"one": "<uuid>"}`
/// for the data-carrying variant), which no wire consumer expects.
impl Serialize for VaultScope {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            VaultScope::One(vault_id) => vault_id.serialize(serializer),
            VaultScope::All => serializer.serialize_str("all"),
        }
    }
}

/// Deserializes the same flat scalar `Serialize` emits (the canonical text of
/// a Vault ID, or the literal `"all"`), so a typed result can round-trip.
impl<'de> Deserialize<'de> for VaultScope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        if value == "all" {
            return Ok(VaultScope::All);
        }
        VaultId::from_str(&value)
            .map(VaultScope::One)
            .map_err(|_| serde::de::Error::custom("invalid scope"))
    }
}

impl JsonSchema for VaultScope {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "VaultScope".into()
    }

    fn json_schema(_generator: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A canonical Vault ID or the literal all.",
            "examples": ["all"]
        })
    }

    fn inline_schema() -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultReadError {
    pub code: String,
    pub message: String,
    pub vault_id: Option<VaultId>,
    pub retryable: bool,
}

impl VaultReadError {
    /// The stable, caller-facing `code` for this failure.
    ///
    /// The list is exactly what this core can produce, so a code neither
    /// surface knows never leaks as a novel one: the core's own internal
    /// spelling `vault_runtime_not_active`, and anything unforeseen, collapse
    /// to `vault_unavailable`. Adapters go through this rather than each
    /// keeping their own translation table. Widen it only alongside the status
    /// and meaning each adapter should give the new code.
    pub fn public_code(&self) -> &str {
        match self.code.as_str() {
            // Vault gating, collection reads, and search.
            "vault_not_found"
            | "vault_disabled"
            | "vault_scan_config_invalid"
            | "vault_read_unavailable"
            | "invalid_scope"
            | "invalid_query"
            | "invalid_search_query"
            | "invalid_layer_selection"
            | "folder_not_found"
            | "search_unavailable"
            // Exact reads of one Note's contents.
            | "note_not_found"
            | "note_unreadable"
            | "note_too_large"
            | "invalid_frontmatter"
            // One addressed saved query (#277), reported by MCP's
            // `evaluate_saved_query`; no HTTP route evaluates a single one.
            | "no_saved_queries"
            | "saved_query_name_required"
            | "saved_query_not_found"
            | "saved_query_name_ambiguous"
            | "saved_query_refused"
            | "saved_query_stopped"
            // A text match (ADR-46), reported by MCP's `find_text`; no HTTP
            // route runs one, so the HTTP adapter gives it no status yet.
            | "invalid_text_match"
            | "invalid_link_findings_cursor"
            // A section read (#502), reported by MCP's `get_note_section`;
            // no HTTP route runs one either.
            | "invalid_heading_selection"
            // `note_attachments` reads the Note through the write module's
            // attachment lister, which fails on I/O, or as a conflict when an
            // attachment stops being a regular file mid-listing (#736); that
            // one reaches the caller as a retryable `vault_unavailable`.
            | "write_failed" => self.code.as_str(),
            _ => "vault_unavailable",
        }
    }

    /// This failure in the `{code, message, vault_id?, retryable}` shape every
    /// surface reports, with its public code applied.
    pub fn into_operation_error(self) -> VaultOperationError {
        let code = self.public_code().to_string();
        VaultOperationError {
            code,
            message: self.message,
            vault_id: self.vault_id,
            retryable: self.retryable,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultParticipantState {
    /// Read from the Vault's latest published Index generation.
    Fresh,
    /// Served, but possibly behind the Vault's Markdown: usually a prior
    /// generation read while an Index turn catches up, sometimes the latest
    /// one published while a write landed, or one left by a failed turn.
    /// Writes since it was built may be missing.
    Stale,
    /// Some or all of the notes a semantic search selected in this Vault have
    /// no vectors, so the Vault's semantic answer is missing them. Either the
    /// generation has no vectors at all yet (its embedding pass is pending or
    /// failed, whatever its freshness), or it was built with
    /// `HATCHDOOR_EMBED_LAYERS=false` and the selection reaches a demoted
    /// layer, whose notes never get vectors; hits from its embedded notes
    /// still count (#328). Only semantic search reports it: browsing, keyword
    /// and tag search read the structural rows every note has.
    ///
    /// Distinct from `Unavailable`, which means there is nothing to read at
    /// all. Collapsing the two would tell a caller its Notes are missing when
    /// they are merely not yet embedded.
    NotSearchable,
    /// Nothing could be read from this Vault; `error` says why. Under a
    /// one-Vault scope the read fails with that error instead.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultParticipant {
    pub vault_id: VaultId,
    pub vault_name: String,
    pub state: VaultParticipantState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<VaultReadError>,
}

/// The common one-or-all read envelope future HTTP and MCP adapters share.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultReadProjection<T> {
    pub scope: VaultScope,
    /// Counts Vault collection status changes: Vaults added, edited, enabled,
    /// disabled or disconnected, and each Vault's search, Git, watcher or
    /// local-file status moving. It
    /// does not track note content and a note write does not advance it, so
    /// it cannot say whether this result is current. `participants` can.
    pub collection_revision: u64,
    /// True when any participant's state is anything other than `fresh`.
    pub partial: bool,
    /// One entry per Vault the scope selected, each saying whether its part
    /// of `data` is current. `stale` means that Vault's part may be behind its
    /// Markdown, usually a prior Index generation while a turn catches up.
    pub participants: Vec<VaultParticipant>,
    pub data: T,
}

impl<T> VaultReadProjection<T> {
    /// The same envelope around `f(data)`, so a projection's freshness
    /// travels with whatever its data becomes.
    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> VaultReadProjection<U> {
        VaultReadProjection {
            scope: self.scope,
            collection_revision: self.collection_revision,
            partial: self.partial,
            participants: self.participants,
            data: f(self.data),
        }
    }

    /// [`Self::map`] for a conversion that can refuse the data.
    fn try_map<U, E>(self, f: impl FnOnce(T) -> Result<U, E>) -> Result<VaultReadProjection<U>, E> {
        Ok(VaultReadProjection {
            scope: self.scope,
            collection_revision: self.collection_revision,
            partial: self.partial,
            participants: self.participants,
            data: f(self.data)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultQualifiedNote {
    pub vault_id: VaultId,
    /// The Note exactly as its file holds it. `content` is the authoritative
    /// Markdown, saved query definitions included, and never anything
    /// computed from them.
    pub note: Note,
    /// Every saved query (fenced `base` block) the Note holds, in document
    /// order, with the name each is addressed by (#277). Nothing here is
    /// evaluated: rows come only from [`VaultReadCore::saved_query`], so no
    /// exact read pairs computed content with the `content_hash` a write
    /// accepts (ADR-21 part 4).
    #[serde(default)]
    pub saved_queries: Vec<SavedQuerySummary>,
}

impl VaultQualifiedNote {
    fn new(vault_id: VaultId, note: Note) -> Self {
        Self {
            vault_id,
            saved_queries: saved_query::saved_query_summaries(&note.content),
            note,
        }
    }
}

/// The rich, exact single-Vault statistics report — every field the legacy
/// single-Vault `/api/stats` response computed. `stats` reuses
/// `api_types::VaultStatsResponse` directly rather than duplicating its wire
/// shape; `vault_id` sits alongside it, matching `VaultQualifiedNote`'s
/// nesting rather than a flat merge.
#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultQualifiedStats {
    pub vault_id: VaultId,
    pub stats: crate::api_types::VaultStatsResponse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultQualifiedLink {
    pub vault_id: VaultId,
    pub link: NoteLink,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultQualifiedLinks {
    pub vault_id: VaultId,
    pub outgoing: Vec<VaultQualifiedLink>,
    pub backlinks: Vec<VaultQualifiedLink>,
}

/// One batch's resolutions, positionally matching the note targets, the asset
/// targets and the Markdown note-link targets that were asked for. Assets
/// carry a Vault-relative path because they have no slug to name them by.
pub type ResolvedVaultTargets = (
    Vec<Option<ResolvedVaultNote>>,
    Vec<Option<String>>,
    Vec<Option<ResolvedVaultNote>>,
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct ResolvedVaultNote {
    pub vault_id: VaultId,
    pub slug: String,
    pub relative_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultTree {
    pub vault_id: VaultId,
    pub vault_name: String,
    pub tree: VaultExplorerFolder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultExplorerFolder {
    pub name: String,
    /// The Notes held *directly* in this folder, not counting its subfolders.
    /// Reported whether or not `notes` was populated, so the shape of a Vault
    /// is legible from a tree read that omitted the Notes themselves.
    ///
    /// Direct rather than cumulative on purpose: a full-depth read returns
    /// every folder, so any subtree total is a sum of these, and shipping both
    /// numbers would be two ways to say one thing.
    pub note_count: usize,
    /// This folder sat at the `max_depth` limit and holds Notes or subfolders
    /// that were therefore not returned. Without it a depth-limited answer
    /// would be indistinguishable from a genuinely empty leaf.
    ///
    /// Omitted from the payload when false, which is the common case.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    pub folders: Vec<VaultExplorerFolder>,
    pub notes: Vec<VaultExplorerNote>,
    /// The files in this folder that are listed without being notes: its
    /// Obsidian canvases, for the web explorer to offer as downloads
    /// (ADR-53). Present only on a read that asked for them with
    /// [`TreeScope::include_files`], which the agent surface never does, so
    /// it is left out of that surface's schema and out of any payload where
    /// it is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(skip)]
    pub files: Vec<VaultExplorerFile>,
}

/// A listed file that is not a note. `relative_path` is the Vault-relative
/// path the asset route serves it at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultExplorerFile {
    pub name: String,
    pub relative_path: String,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A Note inside a [`VaultTree`]. Deliberately *not* Vault-qualified: a tree is
/// grouped per Vault and already states its own `vault_id`, so repeating it on
/// every Note was a third of the payload. Flat results that mix Vaults in one
/// list — `search_notes`, `recently_modified` — still carry it, because there
/// is no enclosing group to read it from there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultExplorerNote {
    pub title: String,
    pub slug: String,
}

/// How far one tree read is narrowed: where it starts, how deep it goes, and
/// whether Notes appear at all.
///
/// Distinct from [`VaultScope`], which selects *Vaults*. A tree read carries
/// both: the Vault scope picks the trees, this picks the part of each one that
/// is returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeScope {
    /// The Vault-relative folder to return as the root, or the whole Vault.
    pub folder: Option<String>,
    /// How far below the starting folder to descend, the starting folder being
    /// depth 0. `None` descends the whole way.
    pub max_depth: Option<u32>,
    /// Whether Notes appear at all. Folders and their counts always do.
    pub include_notes: bool,
    /// Whether each folder lists its canvases (ADR-53). Off unless asked
    /// for: only the web explorer shows them.
    pub include_files: bool,
}

impl Default for TreeScope {
    /// The whole Vault, at every depth, with its Notes — what a tree read
    /// returned before any narrowing existed.
    fn default() -> Self {
        Self {
            folder: None,
            max_depth: None,
            include_notes: true,
            include_files: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultStatistics {
    pub vault_id: VaultId,
    pub vault_name: String,
    pub note_count: usize,
    pub tag_count: usize,
    pub link_count: usize,
    pub vault_size_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultGraph {
    pub vault_id: VaultId,
    pub vault_name: String,
    pub nodes: Vec<VaultGraphNode>,
    pub edges: Vec<VaultGraphEdge>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultGraphNode {
    pub vault_id: VaultId,
    pub slug: String,
    pub title: String,
    pub primary_tag: Option<String>,
    pub backlink_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultGraphEdge {
    pub vault_id: VaultId,
    pub source_slug: String,
    pub target_slug: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct VaultRecentNote {
    pub vault_id: VaultId,
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    pub mtime_ns: i64,
}

/// The most recently modified Notes in scope, and how many there are to list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecentNotes {
    #[serde(flatten)]
    pub projection: VaultReadProjection<Vec<VaultRecentNote>>,
    /// The Notes in the Vaults that answered, whatever the limit: a Vault that
    /// did not answer adds nothing, as it adds no rows.
    pub total: usize,
}

/// Which layer surface a [`VaultReadCore`] is allowed to see.
///
/// An ordinary instance browses `Everything`: layers demote a Note from the
/// default *search* surface, but the operator still reaches it by slug, in the
/// explorer, and on the graph. A demo with a demo person does the same, for
/// that person (ADR-63 decision 11). On one with nobody picked (#109) there is
/// no operator and no layer toggle, so demoted Notes are withheld from every
/// read instead: they cannot be fetched, searched, resolved, downloaded, or
/// inferred from a tree, graph, recent list, or statistic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowseSurface {
    /// Every Note, demoted or not. The ordinary authenticated instance.
    Everything,
    /// Only Notes on the default surface (`layer IS NULL`).
    DefaultOnly,
}

impl BrowseSurface {
    /// The surface this request may browse. Only a demo with nobody picked
    /// narrows it.
    pub fn of(demo_mode: bool, access: &VaultAccess) -> Self {
        if demo_mode && access.is_for_notes_alone() {
            Self::DefaultOnly
        } else {
            Self::Everything
        }
    }

    /// Whether a Note carrying `layer` is withheld from this surface.
    fn hides(self, layer: Option<&str>) -> bool {
        self == Self::DefaultOnly && layer.is_some()
    }

    /// The [`LayerSelection`] a collection read applies, from the caller's raw
    /// comma-separated tokens (`"all"`, `"default"`, or exact layer names).
    /// One implementation for both adapters: HTTP reads the tokens from a
    /// `layers=` query and MCP joins its `layers` array, and a selector one
    /// surface honours must not mean something else on the other.
    ///
    /// Deliberately does not consult any one Vault's known-layer catalog while
    /// parsing, unlike [`LayerSelection::parse`] (built for the single-Vault
    /// surface, where an unrecognized token degrades to the default surface
    /// with a warning): issue #62 applies one layer selector *independently* to
    /// every participant, so a name valid in one Vault and absent from another
    /// is not a parse-time concern — `VaultSearchCore::search`'s own
    /// `invalid_layer_selection` check already covers the only real error case,
    /// a named layer absent from every usable participant.
    ///
    /// `DefaultOnly` ignores the tokens entirely (#109): a demo has no operator
    /// and no layer toggle, so the selector is not an escape hatch out of the
    /// default surface. Clamping rather than rejecting keeps a saved link with
    /// `?layers=` working and returning what an unadorned read would, so the
    /// demoted Notes' existence cannot be inferred from a differing error.
    pub fn layer_selection(self, raw: Option<&str>) -> LayerSelection {
        if self == Self::DefaultOnly {
            return LayerSelection::default_surface();
        }
        let Some(raw) = raw else {
            return LayerSelection::default_surface();
        };
        let tokens: Vec<&str> = raw
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return LayerSelection::default_surface();
        }
        if tokens.iter().any(|token| token.eq_ignore_ascii_case("all")) {
            return LayerSelection::All;
        }
        let mut include_default = false;
        let mut layers = BTreeSet::new();
        for token in tokens {
            if token.eq_ignore_ascii_case("default") {
                include_default = true;
            } else {
                layers.insert(token.to_string());
            }
        }
        if !include_default && layers.is_empty() {
            include_default = true;
        }
        LayerSelection::Set {
            include_default,
            layers,
        }
    }

    /// Drop every demoted row from one published snapshot before anything
    /// projects it, so a restricted surface (#109's demo mode) cannot reveal a
    /// demoted Note through a tree, graph, recent list, statistic, or a search
    /// result's outbound links. Links are dropped when *either* endpoint is
    /// withheld: a surviving edge would name the hidden Note's slug.
    pub(crate) fn restrict(self, read: VaultSnapshotRead) -> VaultSnapshotRead {
        if self == Self::Everything {
            return read;
        }
        let VaultSnapshotRead {
            notes,
            links,
            mut tags_by_note,
            mut note_bodies,
            ..
        } = read;
        let notes: Vec<_> = notes
            .into_iter()
            .filter(|note| !self.hides(note.layer.as_deref()))
            .collect();
        let visible: BTreeSet<&str> = notes.iter().map(|note| note.slug.as_str()).collect();
        let links = links
            .into_iter()
            .filter(|link| {
                visible.contains(link.source_slug.as_str())
                    && visible.contains(link.target_slug.as_str())
            })
            .collect();
        tags_by_note.retain(|slug, _| visible.contains(slug.as_str()));
        note_bodies.retain(|slug, _| visible.contains(slug.as_str()));
        // A restricted surface can select no layer, so it publishes no
        // catalogue: an empty catalogue is also what a Vault with no markers
        // reports, keeping the two indistinguishable.
        VaultSnapshotRead {
            notes,
            links,
            tags_by_note,
            note_bodies,
            layer_catalog: Vec::new(),
        }
    }
}

/// Which contained assets a [`BrowseSurface`] admits, captured from one
/// catalog of its Vault. A caller checking many paths against one Vault holds
/// this rather than calling [`VaultReadCore::asset_on_surface`] per path.
pub struct AssetSurface {
    surface: BrowseSurface,
    assets: Arc<IndexedAssets>,
}

impl AssetSurface {
    fn capture(surface: BrowseSurface, index: &crate::vault::VaultIndex) -> Self {
        Self::over(surface, Arc::new(IndexedAssets::of(index)))
    }

    fn over(surface: BrowseSurface, assets: Arc<IndexedAssets>) -> Self {
        Self { surface, assets }
    }

    /// Whether a contained, Vault-relative asset path is on this surface.
    /// `Everything` admits every contained asset; `DefaultOnly` admits only
    /// catalogued assets (so nothing excluded or noise) outside a demoted
    /// layer, the same decision the asset route makes.
    pub fn admits(&self, relative_path: &str) -> bool {
        self.surface == BrowseSurface::Everything
            || (self.assets.asset_paths.contains(relative_path)
                && !self
                    .surface
                    .hides(self.assets.layers.layer_for(relative_path)))
    }
}

/// An exact Note, the Markdown directory it was read from, and its Vault's
/// index and asset surface, all from one control-block fetch.
pub struct NoteDownload {
    pub note: VaultQualifiedNote,
    pub vault_root: std::path::PathBuf,
    /// Finds the files the Note names. It knows files `assets` refuses.
    pub index: crate::vault::VaultIndex,
    pub assets: AssetSurface,
}

/// One Vault's resolution of a wikilink target: the Note it names, or nothing.
///
/// A read projection rather than an HTTP response body — it began life in
/// `handlers/vault_content.rs`, which MCP reached by decoding that route's
/// response, and now sits beside the exact-read projections both adapters
/// serialize (#188).
#[derive(Debug, Serialize, JsonSchema, Deserialize)]
pub struct VaultResolveResponse {
    pub vault_id: VaultId,
    pub slug: Option<String>,
}

/// One Note's frontmatter, without its Markdown body. `content_hash` is the
/// same canonical whole-file hash `exact_note` reports, so a caller can
/// harvest a spendable `expected_content_hash` at frontmatter cost instead of
/// pulling every body over the wire (#227).
#[derive(Debug, Clone)]
pub struct VaultNoteFrontmatter {
    pub slug: String,
    pub relative_path: String,
    pub content_hash: String,
    pub has_frontmatter: bool,
    pub metadata: crate::cache::parse::FrontmatterMetadata,
}

/// Why one read run off the async runtime did not produce a value.
pub enum OffloadedReadError {
    /// The read's own structured failure.
    Read(VaultReadError),
    /// The blocking task never completed — a panic or a cancelled runtime.
    /// Distinct from `Read` because it says nothing about the Vault: it is an
    /// instance-side fault, and each adapter reports it the way it reports its
    /// own internal errors.
    Failed(String),
}

/// An owned handle to the read core, for an adapter that must run a read off
/// the async runtime.
///
/// ADR-19 puts that offload behind the core rather than in each adapter:
/// [`VaultReadCore`] borrows the cache and the runtime, so every call site
/// would otherwise repeat the same clone-and-`spawn_blocking` prologue — and
/// they had already drifted, with the MCP tools running index builds and
/// filesystem reads straight on a tokio worker while HTTP offloaded them.
#[derive(Clone)]
pub struct VaultReads {
    cache: Arc<SqliteCache>,
    vaults: VaultCollectionRuntime,
    access: VaultAccess,
    surface: BrowseSurface,
}

impl VaultReads {
    /// The handle for one request of whoever `access` is for, on the browse
    /// surface this instance serves.
    pub fn new(state: &crate::app_state::AppState, access: VaultAccess) -> Self {
        Self {
            cache: state.startup_sqlite.clone(),
            vaults: state.vaults.clone(),
            surface: BrowseSurface::of(state.demo_mode, &access),
            access,
        }
    }

    pub(crate) fn surface(&self) -> BrowseSurface {
        self.surface
    }

    /// Run one read off the async runtime and hand back its outcome. The work
    /// returns the core's own failure; only this handle can produce the
    /// task-never-completed one.
    pub async fn read<T, F>(&self, work: F) -> Result<T, OffloadedReadError>
    where
        F: FnOnce(&VaultReadCore<'_>) -> Result<T, VaultReadError> + Send + 'static,
        T: Send + 'static,
    {
        let cache = self.cache.clone();
        let vaults = self.vaults.clone();
        let access = self.access.clone();
        let surface = self.surface;
        match tokio::task::spawn_blocking(move || {
            work(&VaultReadCore::new(&cache, &vaults, access).on_surface(surface))
        })
        .await
        {
            Ok(outcome) => outcome.map_err(OffloadedReadError::Read),
            Err(join_error) => Err(OffloadedReadError::Failed(format!(
                "background task panicked: {join_error}"
            ))),
        }
    }
}

/// The shared-core facade. Exact reads use the targeted Vault's current
/// Markdown directory; collection projections use only already-published
/// cache snapshots and report their freshness honestly. A text match
/// (`find_text`, ADR-46) is the one collection read that also opens the
/// files: it takes its list of Notes from the snapshot and their text from
/// disk.
pub struct VaultReadCore<'a> {
    cache: &'a SqliteCache,
    vaults: &'a VaultCollectionRuntime,
    /// Asked in [`Self::control_block`] and [`selected_vaults`], which every
    /// read goes through.
    access: VaultAccess,
    surface: BrowseSurface,
}

impl<'a> VaultReadCore<'a> {
    pub fn new(
        cache: &'a SqliteCache,
        vaults: &'a VaultCollectionRuntime,
        access: VaultAccess,
    ) -> Self {
        Self {
            cache,
            vaults,
            access,
            surface: BrowseSurface::Everything,
        }
    }

    /// Restrict every read to the default surface. Demo mode (#109) is the only
    /// production caller: a visitor has no way to reveal a demoted Note, so the
    /// server must not serve one through any surface.
    pub fn on_surface(mut self, surface: BrowseSurface) -> Self {
        self.surface = surface;
        self
    }

    pub fn exact_note(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<VaultQualifiedNote>, VaultReadError> {
        let index = self.catalog(vault_id)?;
        index
            .read_note_by_slug(slug)
            .map(|note| {
                note.filter(|note| !self.surface.hides(note.layer.as_deref()))
                    .map(|note| VaultQualifiedNote::new(vault_id, note))
            })
            .map_err(|error| note_read_error(vault_id, slug, error, "vault_read_unavailable", true))
    }

    pub fn exact_note_links(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<VaultQualifiedLinks>, VaultReadError> {
        let index = self
            .readable_control_block(vault_id)?
            .linked_index()
            .map_err(|error| runtime_error(vault_id, error))?;
        if self.hidden_slug(&index, slug) {
            return Ok(None);
        }
        Ok(index.note_links(slug).map(|mut links| {
            if self.surface == BrowseSurface::DefaultOnly {
                links
                    .outgoing
                    .retain(|link| !self.surface.hides(link.layer.as_deref()));
                links
                    .backlinks
                    .retain(|link| !self.surface.hides(link.layer.as_deref()));
            }
            qualify_links(vault_id, links)
        }))
    }

    pub fn resolve_wikilink(
        &self,
        vault_id: VaultId,
        raw_target: &str,
    ) -> Result<Option<ResolvedVaultNote>, VaultReadError> {
        let index = self.catalog(vault_id)?;
        Ok(index
            .resolve_wikilink(raw_target)
            .filter(|note| !self.surface.hides(note.layer.as_deref()))
            .map(|note| ResolvedVaultNote {
                vault_id,
                slug: note.slug.clone(),
                relative_path: note.relative_path.clone(),
            }))
    }

    /// Resolve every target against one catalog build, for batch-resolve
    /// adapters. `resolve_wikilink` builds a fresh catalog per call, which is
    /// correct for one target but would otherwise walk the Vault once per
    /// batch entry.
    pub fn resolve_wikilinks(
        &self,
        vault_id: VaultId,
        raw_targets: &[String],
    ) -> Result<Vec<Option<ResolvedVaultNote>>, VaultReadError> {
        Ok(self.resolve_batch(vault_id, raw_targets, &[], &[], "")?.0)
    }

    /// Resolve a note's wikilink targets — notes and assets alike — against one
    /// catalog build.
    ///
    /// Assets resolve separately from notes because they are addressed
    /// differently: a note has a slug, an asset only ever has a path, and an
    /// Obsidian-authored embed names it by filename alone (#158). `note_dir` is
    /// the Vault-relative directory of the note the targets were written in,
    /// which decides both the relative reading and which of several namesakes
    /// is nearest; `""` is the Vault root.
    ///
    /// `note_link_targets` are Markdown note-link destinations as written
    /// (ADR-28). They name a note by path, so they resolve from `note_dir` by
    /// the same ladder as assets, never by the wikilink title rule.
    pub fn resolve_batch(
        &self,
        vault_id: VaultId,
        note_targets: &[String],
        asset_targets: &[String],
        note_link_targets: &[String],
        note_dir: &str,
    ) -> Result<ResolvedVaultTargets, VaultReadError> {
        let index = self.catalog(vault_id)?;
        let visible = |note: &crate::vault::NoteEntry| ResolvedVaultNote {
            vault_id,
            slug: note.slug.clone(),
            relative_path: note.relative_path.clone(),
        };
        let notes = note_targets
            .iter()
            .map(|raw_target| {
                index
                    .resolve_wikilink_from(raw_target, note_dir)
                    .filter(|note| !self.surface.hides(note.layer.as_deref()))
                    .map(visible)
            })
            .collect();
        let note_links = note_link_targets
            .iter()
            .map(|raw_target| {
                index
                    .resolve_note_link(raw_target, note_dir)
                    .filter(|note| !self.surface.hides(note.layer.as_deref()))
                    .map(visible)
            })
            .collect();
        // Assets carry no layer, so the browse surface has nothing to hide
        // here: an embed only resolves for a caller already reading the note
        // that contains it.
        let assets = asset_targets
            .iter()
            .map(|raw_target| {
                index
                    .resolve_asset(raw_target, note_dir)
                    .map(str::to_string)
            })
            .collect();
        Ok((notes, assets, note_links))
    }

    /// Whether this surface withholds `slug` entirely, so a caller answers the
    /// same not-found it would give a Note that does not exist. Keeping the
    /// two indistinguishable is the point: a demo visitor must not be able to
    /// infer a demoted Note's existence from a different error.
    fn hidden_slug(&self, index: &crate::vault::VaultIndex, slug: &str) -> bool {
        index
            .find_by_slug(slug)
            .is_some_and(|entry| self.surface.hides(entry.layer.as_deref()))
    }

    /// The explorer trees for the selected Vaults, narrowed by `tree_scope`.
    ///
    /// `TreeScope::default()` is the whole Vault at every depth, which is what
    /// this returned before narrowing existed. A `folder` naming nothing in a
    /// Vault is that Vault's `folder_not_found` failure, never an empty tree:
    /// a mistyped folder name and an empty folder are different facts, and an
    /// agent must not read one as the other. Under `all` that failure lands on
    /// the participant, as any other non-participation does, so one Vault
    /// lacking the folder does not withhold the Vaults that have it; only when
    /// none of them has it does the call itself refuse, and that refusal names
    /// no Vault because none of them is the culprit.
    pub fn trees(
        &self,
        scope: VaultScope,
        tree_scope: TreeScope,
    ) -> Result<VaultReadProjection<Vec<VaultTree>>, VaultReadError> {
        let projection =
            self.try_collection(scope, NoteBodies::Omit, |vault_id, vault_name, snapshot| {
                let files = if tree_scope.include_files {
                    self.listed_files(vault_id)
                } else {
                    Vec::new()
                };
                Ok(VaultTree {
                    vault_id,
                    vault_name: vault_name.to_string(),
                    tree: tree_for(vault_id, snapshot, &tree_scope, &files)?,
                })
            })?;

        // When no Vault has the folder, the caller asked for one thing and
        // would otherwise be handed an empty collection — the very blur the
        // refusal exists to prevent, just moved up a level. Zero enabled
        // Vaults is a different fact and stays the empty projection it is.
        if let Some(requested) = tree_scope.folder.as_deref()
            && projection.data.is_empty()
            && projection
                .participants
                .iter()
                .filter_map(|participant| participant.error.as_ref())
                .any(|error| error.code == FOLDER_NOT_FOUND)
        {
            return Err(no_vault_has_folder(requested));
        }
        Ok(projection)
    }

    /// The Vault-relative paths of the canvases a tree lists for one Vault:
    /// those its latest Index turn catalogued, so nothing excluded or noise,
    /// and none under a layer this surface withholds. Empty before the first
    /// turn has scanned the Vault, or when the Vault cannot be read: the
    /// notes of the same tree come from a published snapshot and say so
    /// themselves.
    fn listed_files(&self, vault_id: VaultId) -> Vec<String> {
        let Some(assets) = self
            .control_block(vault_id)
            .ok()
            .and_then(|control| control.indexed_assets())
        else {
            return Vec::new();
        };
        assets
            .asset_paths
            .iter()
            .filter(|path| is_listed_file(path))
            .filter(|path| !self.surface.hides(assets.layers.layer_for(path)))
            .cloned()
            .collect()
    }

    pub fn statistics(
        &self,
        scope: VaultScope,
    ) -> Result<VaultReadProjection<Vec<VaultStatistics>>, VaultReadError> {
        self.collection(scope, |vault_id, vault_name, snapshot| VaultStatistics {
            vault_id,
            vault_name: vault_name.to_string(),
            note_count: snapshot.notes.len(),
            tag_count: snapshot
                .tags_by_note
                .values()
                .flatten()
                .collect::<BTreeSet<_>>()
                .len(),
            link_count: snapshot.links.len(),
            vault_size_bytes: snapshot.notes.iter().map(|note| note.size_bytes).sum(),
        })
    }

    pub fn graphs(
        &self,
        scope: VaultScope,
    ) -> Result<VaultReadProjection<Vec<VaultGraph>>, VaultReadError> {
        self.collection(scope, |vault_id, vault_name, snapshot| VaultGraph {
            vault_id,
            vault_name: vault_name.to_string(),
            nodes: graph_nodes(vault_id, snapshot),
            edges: snapshot
                .links
                .iter()
                .map(|link| VaultGraphEdge {
                    vault_id,
                    source_slug: link.source_slug.clone(),
                    target_slug: link.target_slug.clone(),
                })
                .collect(),
        })
    }

    pub fn recently_modified(
        &self,
        scope: VaultScope,
        limit: usize,
    ) -> Result<VaultReadProjection<Vec<VaultRecentNote>>, VaultReadError> {
        Ok(self.recent_notes(scope, limit)?.projection)
    }

    /// [`Self::recently_modified`] with the total it was cut from (#850). The
    /// order is modification time, then Vault, then slug, so a longer list
    /// always opens with the shorter one.
    pub fn recent_notes(
        &self,
        scope: VaultScope,
        limit: usize,
    ) -> Result<RecentNotes, VaultReadError> {
        let projection = self.collection(scope, |vault_id, _vault_name, snapshot| {
            snapshot
                .notes
                .iter()
                .map(|note| VaultRecentNote {
                    vault_id,
                    title: note.title.clone(),
                    slug: note.slug.clone(),
                    relative_path: note.relative_path.clone(),
                    mtime_ns: note.mtime_ns,
                })
                .collect::<Vec<_>>()
        })?;
        let mut notes = projection.data.into_iter().flatten().collect::<Vec<_>>();
        notes.sort_by(|left, right| {
            right
                .mtime_ns
                .cmp(&left.mtime_ns)
                .then_with(|| left.vault_id.cmp(&right.vault_id))
                .then_with(|| left.slug.cmp(&right.slug))
        });
        let total = notes.len();
        notes.truncate(limit);
        Ok(RecentNotes {
            projection: VaultReadProjection {
                scope: projection.scope,
                collection_revision: projection.collection_revision,
                partial: projection.partial,
                participants: projection.participants,
                data: notes,
            },
            total,
        })
    }

    /// The Notes in scope whose tags, path, and frontmatter properties satisfy
    /// every stated condition.
    ///
    /// This selects; it does not rank. Nothing here reaches the retrieval path:
    /// conditions are tested against the published snapshot's structural rows,
    /// so a Vault whose generation carries no vectors answers in full and no
    /// score exists to order by. Ordering, the limit, and the truncation flag
    /// are applied once across every participating Vault rather than per Vault,
    /// so which rows survive a `limit` cannot depend on where a Note lives.
    ///
    /// The query is compiled — validated and normalised — before any Vault is
    /// resolved, so a malformed one is refused identically at every scope.
    pub fn query_notes(
        &self,
        scope: VaultScope,
        request: &NoteQuery,
    ) -> Result<VaultReadProjection<NoteQueryResponse>, VaultReadError> {
        let compiled = query::CompiledQuery::compile(request)?;
        let projection = self.collection(scope, |vault_id, _vault_name, snapshot| {
            compiled.rows_for(vault_id, &snapshot.notes)
        })?;
        let mut notes = projection.data.into_iter().flatten().collect::<Vec<_>>();
        query::sort_rows(&mut notes);
        let truncated = notes.len() > compiled.limit;
        notes.truncate(compiled.limit);
        Ok(VaultReadProjection {
            scope: projection.scope,
            collection_revision: projection.collection_revision,
            partial: projection.partial,
            participants: projection.participants,
            data: NoteQueryResponse { notes, truncated },
        })
    }

    /// Every Note whose text contains one literal string (ADR-46): a text
    /// match, unranked, with the true number of matching Notes and of
    /// occurrences across the whole scope.
    ///
    /// The Notes walked are each Vault's published ones, on this core's
    /// browse surface, and each is read from its Markdown file on disk at
    /// call time. So an edit is matched before its Index turn has run, a Note
    /// too new to be indexed is absent, and the envelope reports that Vault
    /// `stale` as on any collection read. A Vault whose directory cannot be
    /// reached is an unavailable participant, never an empty answer.
    pub fn find_text(
        &self,
        scope: VaultScope,
        request: &TextMatchRequest,
    ) -> Result<VaultReadProjection<TextMatchResponse>, VaultReadError> {
        // Every layer unless the caller narrows it. A restricted surface has
        // already lost its demoted rows by the time a Vault is matched, and
        // clamps a named selection the way it does for search.
        let named: Vec<&str> = request
            .layers
            .iter()
            .map(|token| token.trim())
            .filter(|token| !token.is_empty())
            .collect();
        let layers = if named.is_empty() {
            LayerSelection::All
        } else {
            self.surface.layer_selection(Some(&named.join(",")))
        };
        let compiled = text_match::CompiledTextMatch::compile(request, layers)?;
        let projection = self.try_collection(
            scope,
            NoteBodies::Omit,
            |vault_id, _vault_name, snapshot| {
                let root = self.vault_directory(vault_id)?;
                Ok(compiled.matches_for(vault_id, &root, snapshot))
            },
        )?;
        validate_named_layers(
            &compiled.layers,
            projection
                .data
                .iter()
                .flat_map(|vault| vault.declared_layers.iter()),
            projection
                .participants
                .iter()
                .any(|participant| participant.state == VaultParticipantState::Unavailable),
        )?;

        let mut response = TextMatchResponse {
            notes: Vec::new(),
            total_notes: 0,
            total_occurrences: 0,
            truncated: false,
            unread: Vec::new(),
            total_unread: 0,
        };
        for vault in projection.data {
            response.notes.extend(vault.notes);
            response.total_notes += vault.total_notes;
            response.total_occurrences += vault.total_occurrences;
            response.unread.extend(vault.unread);
            response.total_unread += vault.total_unread;
        }
        text_match::sort_notes(&mut response.notes);
        response.notes.truncate(compiled.limit);
        response.truncated = response.total_notes > response.notes.len();
        response.unread.truncate(text_match::MAX_UNREAD_LISTED);
        Ok(VaultReadProjection {
            scope: projection.scope,
            collection_revision: projection.collection_revision,
            partial: projection.partial,
            participants: projection.participants,
            data: response,
        })
    }

    /// Every saved query in one Note, each evaluated against that Note's own
    /// Vault at this moment (#275, ADR-21).
    ///
    /// The definitions come from the Note's authoritative Markdown, like any
    /// exact read, so an edit to one is honoured on the next read; the rows
    /// come from the Vault's published snapshot, and the envelope reports
    /// whether that snapshot is current. Nothing computed here is written
    /// anywhere or reaches the index: a result is derived state, recomputed on
    /// every call, and a filter comparing against the current time is why it
    /// cannot be stored.
    ///
    /// The Vault is fixed by the Note. There is no scope argument, so neither
    /// the definition nor the caller can widen what a saved query sees.
    /// `Ok(None)` is a Note this surface does not have, indistinguishable from
    /// an absent one as every other exact read is.
    pub fn saved_queries(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<VaultReadProjection<saved_query::SavedQueriesResponse>>, VaultReadError>
    {
        let Some(note) = self.exact_note(vault_id, slug)? else {
            return Ok(None);
        };
        let blocks = saved_query::saved_query_blocks(&note.note.content);
        let clock = saved_query::EvaluationClock::current();
        let projection = self.one_vault(vault_id, |vault_id, snapshot| {
            saved_query::evaluate_saved_queries(
                blocks.clone(),
                vault_id,
                &snapshot.notes,
                &clock,
                saved_query::SavedQueryCeiling::ENFORCED,
            )
        })?;
        Ok(Some(projection.map(|evaluated| {
            saved_query::SavedQueriesResponse {
                vault_id,
                slug: note.note.slug,
                queries: evaluated.queries,
                marker_problems: evaluated.marker_problems,
            }
        })))
    }

    /// One saved query in one Note, addressed by name and evaluated against
    /// that Note's own Vault at this moment (#277, ADR-21).
    ///
    /// `name` may be `None` only when the Note holds exactly one saved query.
    /// Every way a request can fail to reach an answer is an error with its
    /// own code, never an empty row set: a Note with no saved query, a missing
    /// name among several, a name matching none or more than one, a definition
    /// Hatchdoor refuses, and one stopped at the ceiling. Only the addressed
    /// saved query is evaluated, and like [`Self::saved_queries`] there is no
    /// scope argument, so the Vault is always the Note's own. `Ok(None)` is a
    /// Note this surface does not have.
    pub fn saved_query(
        &self,
        vault_id: VaultId,
        slug: &str,
        name: Option<&str>,
    ) -> Result<Option<VaultReadProjection<SavedQueryEvaluation>>, VaultReadError> {
        let Some(note) = self.exact_note(vault_id, slug)? else {
            return Ok(None);
        };
        let selected = saved_query::select_saved_query(
            saved_query::saved_query_blocks(&note.note.content),
            name,
        )
        .map_err(|refusal| saved_query_error(vault_id, refusal.code(), refusal.message()))?;
        let clock = saved_query::EvaluationClock::current();
        let projection = self.one_vault(vault_id, |vault_id, snapshot| {
            selected.evaluate(
                vault_id,
                &snapshot.notes,
                &clock,
                saved_query::SavedQueryCeiling::ENFORCED,
            )
        })?;
        projection
            .try_map(|outcome| {
                let rows = outcome.into_rows().map_err(|reason| {
                    saved_query_error(vault_id, reason.code(), reason.message())
                })?;
                Ok(SavedQueryEvaluation {
                    vault_id,
                    slug: note.note.slug,
                    name: selected.name,
                    rows,
                })
            })
            .map(Some)
    }

    /// The rich per-Vault statistics report, scoped to exactly one Vault —
    /// never `all`. This is an exact read, like `exact_note`, not a `{scope}`
    /// collection projection: it returns the report directly rather than a
    /// participants/partial envelope. It reuses `collection`'s
    /// `VaultScope::One` gating for the identical not-found/disabled/
    /// unavailable behavior the lean `statistics` (`{scope}/stats`) endpoint
    /// already has, computed from the same published snapshot `statistics`
    /// reads rather than the legacy single-Vault-shaped SQL cache tables the
    /// retired scope-less statistics query read.
    pub fn statistics_detail(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultQualifiedStats, VaultReadError> {
        // Read before the snapshot so a history walk this read starts runs
        // while the snapshot loads. A Vault the gate below refuses gets no
        // history read at all.
        let dating = self.note_dating(vault_id);
        // Counting words needs Markdown text, unlike structural statistics.
        // Load it from the same snapshot as the note identities.
        let projection = self.collection_with(
            VaultScope::One(vault_id),
            NoteBodies::Load,
            |_vault_id, _vault_name, snapshot| {
                detailed_stats_for(snapshot, &dating, chrono::Utc::now())
            },
        )?;
        let stats = projection
            .data
            .into_iter()
            .next()
            .expect("VaultScope::One yields exactly one participant on success");
        Ok(VaultQualifiedStats { vault_id, stats })
    }

    /// Where this Vault's notes get a created date when they state none
    /// (#300, ADR-29): its Git history for a Git-backed Vault, the files alone
    /// for a plain folder. A Vault the read gate would refuse answers `Files`
    /// and is refused by that gate instead.
    fn note_dating(&self, vault_id: VaultId) -> NoteDating {
        use crate::vault_runtime::HistoryLocation;

        let Ok(control) = self.control_block(vault_id) else {
            return NoteDating::Files;
        };
        match control.history_location() {
            HistoryLocation::None => NoteDating::Files,
            HistoryLocation::Unresolvable => NoteDating::Git {
                history: crate::git::HistoryRead::Unavailable,
                prefix: None,
            },
            HistoryLocation::Repository { root, prefix } => NoteDating::Git {
                history: control.note_history().read(&root, HISTORY_WAIT),
                prefix,
            },
        }
    }

    /// The requested Vault's resolved local Markdown directory, gated by the
    /// same not-found/disabled/unavailable checks as `catalog`,
    /// without paying the cost of parsing every note. For adapters (contained
    /// asset/attachment/download serving) that only need the directory.
    ///
    /// Explicitly confirms the directory currently exists on disk (a managed
    /// Git Vault can be enabled and accepting operations before its checkout
    /// has materialized) so a transient-unavailable Vault reports the same
    /// retryable `vault_read_unavailable` code an exact-note read would,
    /// rather than callers discovering a raw filesystem error later and
    /// reporting an unrelated, non-retryable status.
    pub fn vault_directory(&self, vault_id: VaultId) -> Result<std::path::PathBuf, VaultReadError> {
        let control = self.readable_control_block(vault_id)?;
        control
            .ensure_accepting_operations()
            .map_err(|error| runtime_error(vault_id, error))?;
        let path = control.vault_path();
        if std::fs::metadata(path).is_err() {
            return Err(unavailable(
                vault_id,
                "vault_read_unavailable",
                format!(
                    "Vault {vault_id}'s local Markdown directory is not currently available at \
                     '{}'",
                    path.display()
                ),
                true,
            ));
        }
        Ok(path.to_path_buf())
    }

    /// What this Vault's own source mode and lifecycle phase currently allow,
    /// under the same not-found/disabled/no-runtime gate every other read
    /// applies. For an adapter reporting a Vault's posture rather than
    /// exercising it (the MCP `get_attachment_import_config` tool).
    pub fn vault_capabilities(
        &self,
        vault_id: VaultId,
    ) -> Result<VaultCapabilities, VaultReadError> {
        Ok(self.control_block(vault_id)?.snapshot().capabilities)
    }

    /// One Note's frontmatter — tags, aliases, and properties — without its
    /// Markdown body, on this core's browse surface. `Ok(None)` is a Note this
    /// caller may not see, whether it is absent or withheld.
    ///
    /// Reading the note's bytes is the same read `exact_note` performs; the
    /// projection just never returns them, and the canonical cache-layer
    /// parser decides what counts as frontmatter.
    pub fn exact_note_frontmatter(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<VaultNoteFrontmatter>, VaultReadError> {
        let Some((entry, content)) = self.visible_note_file(vault_id, slug)? else {
            return Ok(None);
        };
        let has_frontmatter = crate::cache::parse::frontmatter_span(&content).is_some();
        let metadata = crate::cache::parse::parse_frontmatter_metadata(&content)
            .map_err(|message| unavailable(vault_id, "invalid_frontmatter", message, false))?;
        Ok(Some(VaultNoteFrontmatter {
            slug: entry.slug.clone(),
            relative_path: entry.relative_path.clone(),
            // The same canonical helper every write receipt and every
            // `expected_content_hash` comparison uses, over the content this
            // read already holds: no second filesystem read, and no second
            // hash implementation to drift out of step with the first.
            content_hash: crate::cache::parse::content_hash(&content),
            has_frontmatter,
            metadata,
        }))
    }

    /// One Note's outline (#502): its hash, its sizes and its headings, with
    /// no body text. `Ok(None)` is a Note this caller may not see. A Note
    /// with no headings answers with an empty list.
    pub fn note_outline(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<NoteOutline>, VaultReadError> {
        Ok(self
            .visible_note_file(vault_id, slug)?
            .map(|(entry, content)| sections::note_outline(vault_id, &entry, &content)))
    }

    /// Whole sections of one Note, picked by heading text or heading path
    /// (#502), from one read of its file. Each string that selects no single
    /// heading gets an error in its own entry and the rest still answer; only
    /// a malformed `headings` list refuses the call, before any Vault is
    /// resolved. `Ok(None)` is a Note this caller may not see.
    pub fn note_sections(
        &self,
        vault_id: VaultId,
        slug: &str,
        headings: &[String],
    ) -> Result<Option<NoteSectionsResponse>, VaultReadError> {
        sections::validate_headings(headings).map_err(|message| VaultReadError {
            code: "invalid_heading_selection".to_string(),
            message,
            vault_id: None,
            retryable: false,
        })?;
        Ok(self
            .visible_note_file(vault_id, slug)?
            .map(|(entry, content)| sections::note_sections(vault_id, &entry, &content, headings)))
    }

    /// The Note `slug` names on this surface and its file's text, read now.
    fn visible_note_file(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<(crate::vault::NoteEntry, String)>, VaultReadError> {
        let index = self.catalog(vault_id)?;
        let Some(entry) = self.visible_entry(&index, slug) else {
            return Ok(None);
        };
        let content = crate::vault::read_note_text(&entry.path)
            .map_err(|error| note_read_error(vault_id, slug, error, "note_unreadable", false))?;
        Ok(Some((entry, content)))
    }

    /// The existing attachments one Note references, on this core's browse
    /// surface. `Ok(None)` is a Note this caller may not see.
    pub fn note_attachments(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<Vec<crate::vault::AttachmentInfo>>, VaultReadError> {
        let (control, index) = self.control_and_catalog(vault_id)?;
        let Some(entry) = self.visible_entry(&index, slug) else {
            return Ok(None);
        };
        let content = crate::vault::read_note_text(&entry.path)
            .map_err(|error| note_read_error(vault_id, slug, error, "note_unreadable", false))?;
        crate::vault::list_note_attachments(control.vault_path(), &index, &entry, &content)
            .map(Some)
            .map_err(|error| {
                let error = crate::vault_mutation::write_operation_error(vault_id, error);
                VaultReadError {
                    code: error.code,
                    message: error.message,
                    vault_id: error.vault_id,
                    retryable: error.retryable,
                }
            })
    }

    /// The Note entry `slug` names, or nothing when this surface withholds it.
    /// Withheld and absent are deliberately the same answer: a demo visitor
    /// must not be able to infer a demoted Note's existence from a different
    /// outcome.
    fn visible_entry(
        &self,
        index: &crate::vault::VaultIndex,
        slug: &str,
    ) -> Option<crate::vault::NoteEntry> {
        index
            .find_by_slug(slug.trim())
            .filter(|entry| !self.surface.hides(entry.layer.as_deref()))
            .cloned()
    }

    /// One contained attachment or embedded asset, resolved against the
    /// requested Vault's gated Markdown directory and described without being
    /// read.
    ///
    /// This is the single home for the contained-resource policy both surfaces
    /// answer on (#188): the Vault gate, path containment against the canonical
    /// root, the servable-extension allow-list, the content-type table, and the
    /// browse surface. The outer error is the Vault's own; the inner one is the
    /// path's, which each adapter maps to its wire shape.
    pub(crate) fn contained_asset(
        &self,
        vault_id: VaultId,
        relative_path: &str,
    ) -> Result<Result<ResolvedAsset, AssetPathError>, VaultReadError> {
        let vault_root = self.vault_directory(vault_id)?;
        let asset = match assets::describe_asset(&vault_root, relative_path) {
            Ok(asset) => asset,
            Err(error) => return Ok(Err(error)),
        };
        if !self.asset_on_surface(vault_id, &asset.relative_path)? {
            return Ok(Err(AssetPathError::NotFound));
        }
        Ok(Ok(asset))
    }

    /// Whether a contained asset path belongs to this core's selected browse
    /// surface. An ordinary instance retains the legacy contained-asset
    /// behavior. A demo accepts only an asset present in the Vault's asset
    /// catalog, which has already applied the complete exclusion/noise
    /// policy, and then applies the layer map to that path. Assets do not
    /// carry a layer of their own, so this is the same path-to-surface
    /// decision the index uses for Notes.
    ///
    /// The catalog is the one the Vault's latest Index turn scanned, so a
    /// page of embeds does not walk the Vault once per image (#377); a file
    /// added, removed or moved under a layer marker changes the answer when
    /// the turn that follows it lands. Before the Vault's first turn has
    /// scanned it, a one-off catalog build answers instead.
    pub fn asset_on_surface(
        &self,
        vault_id: VaultId,
        relative_path: &str,
    ) -> Result<bool, VaultReadError> {
        if self.surface == BrowseSurface::Everything {
            return Ok(true);
        }
        let control = self.readable_control_block(vault_id)?;
        let surface = match control.indexed_assets() {
            Some(assets) => {
                control
                    .ensure_accepting_operations()
                    .map_err(|error| runtime_error(vault_id, error))?;
                AssetSurface::over(self.surface, assets)
            }
            None => AssetSurface::capture(self.surface, &self.catalog(vault_id)?),
        };
        Ok(surface.admits(relative_path))
    }

    /// The exact Note together with the local Markdown directory it was read
    /// from, both drawn from one Vault control-block fetch. A caller that
    /// needs both (e.g. to zip a note with its referenced assets) must not
    /// call `exact_note` and `vault_directory` separately: a concurrent Vault
    /// edit reconciles a *replacement* control block rather than mutating the
    /// current one in place, so two independent lookups could observe the
    /// note from one Vault path and resolve assets against another.
    ///
    /// The asset catalogue comes from the same index, so an export checks
    /// each embedded asset against the browse surface without rebuilding the
    /// index per asset (#342).
    pub fn exact_note_for_download(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<NoteDownload>, VaultReadError> {
        let (control, index) = self.control_and_catalog(vault_id)?;
        let note = index
            .read_note_by_slug(slug)
            .map_err(|error| {
                note_read_error(vault_id, slug, error, "vault_read_unavailable", true)
            })?
            .filter(|note| !self.surface.hides(note.layer.as_deref()));
        Ok(note.map(|note| NoteDownload {
            note: VaultQualifiedNote::new(vault_id, note),
            vault_root: control.vault_path().to_path_buf(),
            assets: AssetSurface::capture(self.surface, &index),
            index,
        }))
    }

    /// The gated Vault control block: not-found, disabled, and no-runtime all
    /// resolve here, and callers that go on to build an index or read the
    /// filesystem must also apply an accepting-operations/existence check of
    /// their own kind, since only `control_and_catalog` bundles the exact-read
    /// gate and `vault_directory` bundles the directory-existence gate.
    ///
    /// Widened to `pub(crate)` for `handlers/vault_write.rs` (#101), the first
    /// mutation adapter: mutations need the identical not-found/disabled/
    /// no-runtime gate exact reads already apply, rather than a duplicated
    /// copy of this match.
    pub(crate) fn control_block(
        &self,
        vault_id: VaultId,
    ) -> Result<crate::vault_runtime::VaultControlBlock, VaultReadError> {
        let snapshot = self.vaults.snapshot();
        let vault = snapshot
            .vaults
            .get(&vault_id)
            .filter(|_| self.access.reads(vault_id));
        let Some(vault) = vault else {
            return Err(vault_not_found(vault_id));
        };
        if !vault.enabled {
            return Err(unavailable(
                vault_id,
                "vault_disabled",
                "Vault is disabled and cannot serve reads".to_string(),
                false,
            ));
        }
        self.vaults.runtime(vault_id).ok_or_else(|| {
            unavailable(
                vault_id,
                "vault_unavailable",
                "Vault has no active runtime".to_string(),
                true,
            )
        })
    }

    /// [`Self::control_block`] for a read of the Vault's content: refused
    /// while the Vault reports itself unavailable, even when its folder has
    /// since come back and could be read (#641). The status is what callers
    /// were told, so content is served only once it says `active`.
    fn readable_control_block(
        &self,
        vault_id: VaultId,
    ) -> Result<crate::vault_runtime::VaultControlBlock, VaultReadError> {
        let control = self.control_block(vault_id)?;
        let snapshot = control.snapshot();
        if snapshot.activation != crate::vault_runtime::VaultActivationStatus::Active {
            return Err(unavailable(
                vault_id,
                "vault_read_unavailable",
                inactive_vault_message(snapshot.activation_error.as_ref()),
                true,
            ));
        }
        Ok(control)
    }

    /// The gated control block together with a freshly built catalog of its
    /// Vault, shared by every exact-read method that needs one (`catalog`
    /// discards the control block; `exact_note_for_download` keeps it for
    /// `vault_path()`).
    ///
    /// A catalog walks the Vault's paths and reads no note's content, so a
    /// read of one Note costs a directory walk and that Note's own file, never
    /// a pass over every other Note (#361). Only `exact_note_links` needs the
    /// link graph, and it asks the runtime for that by itself.
    fn control_and_catalog(
        &self,
        vault_id: VaultId,
    ) -> Result<
        (
            crate::vault_runtime::VaultControlBlock,
            crate::vault::VaultIndex,
        ),
        VaultReadError,
    > {
        let control = self.readable_control_block(vault_id)?;
        let index = control
            .authoritative_catalog()
            .map_err(|error| runtime_error(vault_id, error))?;
        Ok((control, index))
    }

    fn catalog(&self, vault_id: VaultId) -> Result<crate::vault::VaultIndex, VaultReadError> {
        self.control_and_catalog(vault_id).map(|(_, index)| index)
    }

    /// The shared one-or-all read: select the Vaults, project each one that has
    /// a readable snapshot, and report the rest as participants rather than as
    /// silently missing data.
    ///
    /// A projection that reads whatever snapshot it is handed wants this one.
    /// Only a projection that can refuse a readable Vault needs
    /// [`Self::try_collection`], and keeping that the narrower door is what
    /// stops one projection's refusal from becoming every projection's
    /// concern.
    /// [`Self::collection`] over exactly one Vault, whose one datum becomes
    /// the envelope's `data`. For the exact reads that still report their
    /// Vault's freshness, such as a Note's saved queries.
    fn one_vault<T>(
        &self,
        vault_id: VaultId,
        map: impl Fn(VaultId, &VaultSnapshotRead) -> T,
    ) -> Result<VaultReadProjection<T>, VaultReadError> {
        let projection = self.collection(VaultScope::One(vault_id), |vault_id, _, snapshot| {
            map(vault_id, snapshot)
        })?;
        Ok(projection.map(|data| {
            data.into_iter()
                .next()
                .expect("VaultScope::One yields exactly one participant on success")
        }))
    }

    fn collection<T>(
        &self,
        scope: VaultScope,
        map: impl Fn(VaultId, &str, &VaultSnapshotRead) -> T,
    ) -> Result<VaultReadProjection<Vec<T>>, VaultReadError> {
        self.collection_with(scope, NoteBodies::Omit, map)
    }

    /// [`Self::collection`] for a projection that reads Markdown text rather
    /// than structure. Detailed statistics and broken-link findings take the
    /// bodies from the same snapshot read as the note list so both describe
    /// one published generation.
    fn collection_with<T>(
        &self,
        scope: VaultScope,
        bodies: NoteBodies,
        map: impl Fn(VaultId, &str, &VaultSnapshotRead) -> T,
    ) -> Result<VaultReadProjection<Vec<T>>, VaultReadError> {
        self.try_collection(scope, bodies, |vault_id, vault_name, snapshot| {
            Ok(map(vault_id, vault_name, snapshot))
        })
    }

    /// [`Self::collection`] for the one projection whose `map` may refuse a
    /// Vault it could otherwise read: a tree read narrowed to a folder that
    /// Vault does not have.
    ///
    /// That refusal takes the same route as an unreadable snapshot — a
    /// participant carrying the reason under `all`, and the failure itself
    /// when exactly one Vault was asked for. Reach for this only when the
    /// projection itself can say no; everything else reads better, and stays
    /// out of the tree read's blast radius, through `collection`.
    fn try_collection<T>(
        &self,
        scope: VaultScope,
        bodies: NoteBodies,
        map: impl Fn(VaultId, &str, &VaultSnapshotRead) -> Result<T, VaultReadError>,
    ) -> Result<VaultReadProjection<Vec<T>>, VaultReadError> {
        let snapshot = self.vaults.snapshot();
        let selected = selected_vaults(&snapshot, scope, &self.access)?;
        let mut data = Vec::new();
        let mut participants = Vec::with_capacity(selected.len());
        for selected in selected {
            let published = match &selected.inactive {
                Some(message) => Err(message.clone()),
                None => self.cache.read_vault_snapshot(selected.vault_id, bodies),
            };
            let participant = match published {
                Ok(Some(published)) => {
                    let state = match published.status.freshness {
                        crate::cache::vault_snapshots::VaultSnapshotFreshness::Fresh => {
                            VaultParticipantState::Fresh
                        }
                        crate::cache::vault_snapshots::VaultSnapshotFreshness::Stale => {
                            VaultParticipantState::Stale
                        }
                    };
                    let read = self.surface.restrict(published.read);
                    match map(selected.vault_id, &selected.vault_name, &read) {
                        Ok(projected) => {
                            data.push(projected);
                            VaultParticipant {
                                vault_id: selected.vault_id,
                                vault_name: selected.vault_name,
                                state,
                                error: None,
                            }
                        }
                        Err(error) => VaultParticipant {
                            vault_id: selected.vault_id,
                            vault_name: selected.vault_name,
                            state: VaultParticipantState::Unavailable,
                            error: Some(error),
                        },
                    }
                }
                Ok(None) => unavailable_participant(
                    selected.vault_id,
                    selected.vault_name,
                    "Vault has no participating searchable snapshot".to_string(),
                ),
                Err(message) => {
                    unavailable_participant(selected.vault_id, selected.vault_name, message)
                }
            };
            if matches!(scope, VaultScope::One(_))
                && participant.state == VaultParticipantState::Unavailable
            {
                return Err(participant
                    .error
                    .expect("unavailable participant carries an error"));
            }
            participants.push(participant);
        }
        Ok(VaultReadProjection {
            scope,
            collection_revision: snapshot.collection_revision,
            partial: participants
                .iter()
                .any(|participant| participant.state != VaultParticipantState::Fresh),
            participants,
            data,
        })
    }
}

/// For a Vault that does not exist and one the reader does not reach alike.
fn vault_not_found(vault_id: VaultId) -> VaultReadError {
    unavailable(
        vault_id,
        "vault_not_found",
        "Vault definition was not found".to_string(),
        false,
    )
}

pub(crate) struct SelectedVault {
    pub(crate) vault_id: VaultId,
    pub(crate) vault_name: String,
    /// Why this enabled Vault serves nothing right now: it is not `active`,
    /// so even an index it built earlier is withheld (#641).
    pub(crate) inactive: Option<String>,
}

/// What a read of a Vault that is not `active` reports, carrying the
/// activation error's own words when there is one.
pub(crate) fn inactive_vault_message(
    error: Option<&crate::vault_runtime::VaultRuntimeError>,
) -> String {
    match error {
        Some(error) => format!("Vault is unavailable: {}", error.message),
        None => "Vault is unavailable and cannot serve reads".to_string(),
    }
}

/// The Vaults of a one-or-all read. Under `all` the ones the reader does not
/// reach are left out here, before anything is ranked, cut off or counted.
pub(crate) fn selected_vaults(
    snapshot: &crate::vault_runtime::VaultCollectionSnapshot,
    scope: VaultScope,
    access: &VaultAccess,
) -> Result<Vec<SelectedVault>, VaultReadError> {
    let selected = match scope {
        VaultScope::All => snapshot
            .vaults
            .values()
            .filter(|vault| vault.enabled && access.reads(vault.vault_id))
            .collect::<Vec<_>>(),
        VaultScope::One(vault_id) => {
            let vault = snapshot
                .vaults
                .get(&vault_id)
                .filter(|_| access.reads(vault_id));
            let Some(vault) = vault else {
                return Err(vault_not_found(vault_id));
            };
            if !vault.enabled {
                return Err(unavailable(
                    vault_id,
                    "vault_disabled",
                    "Vault is disabled and does not participate in collection reads".to_string(),
                    false,
                ));
            }
            vec![vault]
        }
    };

    Ok(selected
        .into_iter()
        .map(|vault| SelectedVault {
            vault_id: vault.vault_id,
            vault_name: vault.name.clone(),
            inactive: (vault.activation != crate::vault_runtime::VaultActivationStatus::Active)
                .then(|| inactive_vault_message(vault.activation_error.as_ref())),
        })
        .collect())
}

/// Refuse a text match naming a layer no participating Vault declares, the
/// way `search_notes` refuses one (`invalid_layer_selection`): each name is
/// checked on its own, a name one Vault declares and another lacks is fine,
/// and nothing is refused while a Vault that might declare it cannot be read.
fn validate_named_layers<'a>(
    selection: &LayerSelection,
    declared: impl Iterator<Item = &'a String>,
    some_participant_unavailable: bool,
) -> Result<(), VaultReadError> {
    let names = selection.named_layers();
    if names.is_empty() || some_participant_unavailable {
        return Ok(());
    }
    let declared: BTreeSet<&str> = declared.map(String::as_str).collect();
    let missing: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !declared.contains(name))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(VaultReadError {
        code: "invalid_layer_selection".to_string(),
        message: format!(
            "the requested named layer(s) are absent from every usable Vault: {}",
            missing.join(", ")
        ),
        vault_id: None,
        retryable: false,
    })
}

fn unavailable_participant(
    vault_id: VaultId,
    vault_name: String,
    message: String,
) -> VaultParticipant {
    VaultParticipant {
        vault_id,
        vault_name,
        state: VaultParticipantState::Unavailable,
        error: Some(unavailable(vault_id, "vault_unavailable", message, true)),
    }
}

/// A request for one saved query that reached no answer. Retrying the same
/// request against the same Note gives the same refusal.
fn saved_query_error(vault_id: VaultId, code: &str, message: String) -> VaultReadError {
    VaultReadError {
        code: code.to_string(),
        message,
        vault_id: Some(vault_id),
        retryable: false,
    }
}

/// A Note's file that could not be read (#636). A file over the size bound
/// or not a regular file is refused for good; any other failure is reported
/// under `io_code` and `io_retryable`.
fn note_read_error(
    vault_id: VaultId,
    slug: &str,
    error: crate::vault::BoundedReadError,
    io_code: &str,
    io_retryable: bool,
) -> VaultReadError {
    use crate::vault::BoundedReadError;
    match error {
        BoundedReadError::TooLarge { limit } => unavailable(
            vault_id,
            "note_too_large",
            format!(
                "note '{slug}' is larger than {} MiB, the most Hatchdoor reads",
                limit / (1024 * 1024)
            ),
            false,
        ),
        BoundedReadError::NotRegular => unavailable(
            vault_id,
            "note_unreadable",
            format!("note '{slug}' is not a regular file"),
            false,
        ),
        // Retrying cannot help, so every exact read reports it the same way
        // (#637); `find_text` still matches the note's text lossily.
        BoundedReadError::NotUtf8 => unavailable(
            vault_id,
            "note_unreadable",
            format!("note '{slug}' is not valid UTF-8"),
            false,
        ),
        BoundedReadError::Io(error) => unavailable(
            vault_id,
            io_code,
            format!("failed to read note '{slug}': {error}"),
            io_retryable,
        ),
    }
}

fn unavailable(vault_id: VaultId, code: &str, message: String, retryable: bool) -> VaultReadError {
    VaultReadError {
        code: code.to_string(),
        message,
        vault_id: Some(vault_id),
        retryable,
    }
}

/// Widened to `pub(crate)` for `handlers/vault_write.rs` (#101): mutations
/// surface the same `VaultControlBlock` runtime errors (e.g. from
/// `acquire_mutation`) that exact reads do, through the same `VaultReadError`
/// shape and `vault_read_error_response` mapping.
pub(crate) fn runtime_error(
    vault_id: VaultId,
    error: crate::vault_runtime::VaultRuntimeError,
) -> VaultReadError {
    VaultReadError {
        code: error.code,
        message: error.message,
        vault_id: Some(vault_id),
        retryable: error.retryable,
    }
}

fn qualify_links(vault_id: VaultId, links: NoteLinks) -> VaultQualifiedLinks {
    VaultQualifiedLinks {
        vault_id,
        outgoing: links
            .outgoing
            .into_iter()
            .map(|link| VaultQualifiedLink { vault_id, link })
            .collect(),
        backlinks: links
            .backlinks
            .into_iter()
            .map(|link| VaultQualifiedLink { vault_id, link })
            .collect(),
    }
}

/// The name a whole-Vault tree's root carries, and the fallback name when a
/// caller narrows to the Vault root by naming it with slashes alone.
const TREE_ROOT_NAME: &str = "Vault";

/// The refusal a tree read narrowed to an absent folder carries, named once so
/// the projection can recognise its own refusal on the way back out.
const FOLDER_NOT_FOUND: &str = "folder_not_found";

/// One Vault's explorer tree, narrowed to `tree_scope`.
///
/// The whole tree is assembled first and narrowed afterwards. The cost being
/// paid down here is the payload, not the walk: this snapshot is already in
/// memory and grouping it is what the unnarrowed read has always done.
fn tree_for(
    vault_id: VaultId,
    snapshot: &VaultSnapshotRead,
    tree_scope: &TreeScope,
    files: &[String],
) -> Result<VaultExplorerFolder, VaultReadError> {
    let mut root = FolderBuilder::default();
    for relative_path in files {
        let segments = relative_path.split('/').collect::<Vec<_>>();
        let Some((name, folders)) = segments.split_last() else {
            continue;
        };
        root.folder_at(folders).files.push(VaultExplorerFile {
            name: (*name).to_string(),
            relative_path: relative_path.clone(),
        });
    }
    for note in &snapshot.notes {
        let segments = note.relative_path.split('/').collect::<Vec<_>>();
        root.insert(
            &segments[..segments.len().saturating_sub(1)],
            VaultExplorerNote {
                title: note.title.clone(),
                slug: note.slug.clone(),
            },
        );
    }

    let (name, folder) = match tree_scope.folder.as_deref() {
        None => (TREE_ROOT_NAME, &root),
        Some(requested) => root
            .descend(requested)
            .ok_or_else(|| folder_not_found(vault_id, requested))?,
    };
    Ok(folder.project(name, tree_scope.max_depth, tree_scope.include_notes))
}

/// Whether a catalogued asset is one a tree lists: an Obsidian canvas
/// (ADR-53). Images and PDFs are reached through the notes that embed them.
fn is_listed_file(relative_path: &str) -> bool {
    std::path::Path::new(relative_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("canvas"))
}

/// A tree read narrowed to a folder this Vault does not have.
///
/// Not the same answer as an empty folder, which is a successful read. Telling
/// a caller that a mistyped folder is empty would be a plausible-looking lie,
/// so the two stay distinguishable. Never retryable — no amount of reindexing
/// creates the folder — and the message echoes only the Vault-relative path
/// that was asked for, never a location on disk.
fn folder_not_found(vault_id: VaultId, requested: &str) -> VaultReadError {
    VaultReadError {
        code: FOLDER_NOT_FOUND.to_string(),
        message: format!("Vault has no folder '{requested}'"),
        vault_id: Some(vault_id),
        retryable: false,
    }
}

/// The same refusal raised for the call as a whole, when `all` was asked for a
/// folder and no participating Vault had it.
///
/// Deliberately built rather than re-raised from one participant: every Vault
/// refused equally, so there is no culprit to name, and carrying an arbitrary
/// participant's `vault_id` out of a collection-wide failure would point the
/// caller at a Vault no more at fault than the rest. The per-Vault refusals
/// stay on `participants`, where each one does name its own Vault.
fn no_vault_has_folder(requested: &str) -> VaultReadError {
    VaultReadError {
        code: FOLDER_NOT_FOUND.to_string(),
        message: format!("No participating Vault has folder '{requested}'"),
        vault_id: None,
        retryable: false,
    }
}

fn graph_nodes(vault_id: VaultId, snapshot: &VaultSnapshotRead) -> Vec<VaultGraphNode> {
    let mut backlinks = BTreeMap::<&str, usize>::new();
    for link in &snapshot.links {
        *backlinks.entry(&link.target_slug).or_default() += 1;
    }
    let mut nodes = snapshot
        .notes
        .iter()
        .map(|note| VaultGraphNode {
            vault_id,
            slug: note.slug.clone(),
            title: note.title.clone(),
            primary_tag: snapshot
                .tags_by_note
                .get(&note.slug)
                .and_then(|tags| tags.first().cloned()),
            backlink_count: backlinks
                .get(note.slug.as_str())
                .copied()
                .unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    nodes.sort_by(|left, right| {
        left.title
            .cmp(&right.title)
            .then(left.slug.cmp(&right.slug))
    });
    nodes
}

#[derive(Default)]
struct FolderBuilder {
    folders: BTreeMap<String, FolderBuilder>,
    notes: Vec<VaultExplorerNote>,
    files: Vec<VaultExplorerFile>,
}

impl FolderBuilder {
    fn insert(&mut self, segments: &[&str], note: VaultExplorerNote) {
        self.folder_at(segments).notes.push(note);
    }

    /// The folder `segments` below this one, made on the way down.
    fn folder_at(&mut self, segments: &[&str]) -> &mut FolderBuilder {
        let mut folder = self;
        for segment in segments {
            folder = folder.folders.entry((*segment).to_string()).or_default();
        }
        folder
    }

    /// The folder at a Vault-relative path, with the name the Vault spells it
    /// with rather than the one the caller typed.
    ///
    /// Matched case-insensitively and tolerant of surrounding slashes. Segments
    /// are matched against folder names assembled from Note paths, so `..` names
    /// no folder and a traversal attempt refuses here instead of climbing
    /// anywhere.
    fn descend(&self, path: &str) -> Option<(&str, &FolderBuilder)> {
        let mut name = TREE_ROOT_NAME;
        let mut folder = self;
        for segment in path
            .trim()
            .trim_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
        {
            let wanted = segment.to_lowercase();
            let (child_name, child) = folder
                .folders
                .iter()
                .find(|(candidate, _)| candidate.to_lowercase() == wanted)?;
            name = child_name.as_str();
            folder = child;
        }
        Some((name, folder))
    }

    /// This folder as one response node: expanded `max_depth` levels below
    /// itself, carrying Notes only when they were asked for.
    fn project(
        &self,
        name: &str,
        max_depth: Option<u32>,
        include_notes: bool,
    ) -> VaultExplorerFolder {
        let note_count = self.notes.len();
        if max_depth == Some(0) {
            // The depth limit lands here: listed, not expanded. `truncated`
            // is what separates this from a leaf that is genuinely empty, so
            // it marks only what the *depth* withheld. Notes a caller excluded
            // everywhere are not a surprise waiting below, and `note_count`
            // reports them anyway.
            return VaultExplorerFolder {
                name: name.to_string(),
                note_count,
                truncated: !self.folders.is_empty() || (include_notes && note_count > 0),
                folders: Vec::new(),
                notes: Vec::new(),
                files: Vec::new(),
            };
        }
        let mut notes = if include_notes {
            self.notes.clone()
        } else {
            Vec::new()
        };
        notes.sort_by(|left, right| left.title.cmp(&right.title));
        let child_depth = max_depth.map(|depth| depth - 1);
        VaultExplorerFolder {
            name: name.to_string(),
            note_count,
            truncated: false,
            folders: self
                .folders
                .iter()
                .map(|(child_name, child)| child.project(child_name, child_depth, include_notes))
                .collect(),
            notes,
            // Already in path order, which within one folder is name order.
            files: self.files.clone(),
        }
    }
}

/// Computes every `VaultStatsResponse` field from one Vault's published
/// snapshot. A Rust port of the retired scope-less statistics query's SQL,
/// rewritten against `VaultSnapshotRead` because the multi-Vault architecture
/// publishes Vault-attributed data there rather than through that legacy
/// single-Vault-shaped cache schema. Unlike the legacy function, this applies no
/// `LayerSelection` filter, matching `VaultReadCore::statistics`'s existing
/// lean projection: every note in the published snapshot counts, consistent
/// with what that already-shipped collection endpoint reports for the same
/// Vault.
/// Counts words and images in `snapshot.note_bodies`, which the same read that
/// produced `snapshot.notes` supplied, so both describe one published
/// generation. A withheld note has neither a row nor a body here, because
/// `restrict` drops both together.
fn detailed_stats_for(
    snapshot: &VaultSnapshotRead,
    dating: &NoteDating,
    now: chrono::DateTime<chrono::Utc>,
) -> crate::api_types::VaultStatsResponse {
    use crate::api_types::{
        FolderStat, LinkedNoteRef, NoteList, NoteRef, NoteWordRef, TagStat, VaultStatsResponse,
    };

    let note_count = snapshot.notes.len() as i64;
    let vault_size_bytes: i64 = snapshot.notes.iter().map(|note| note.size_bytes).sum();

    let mut total_word_count = 0usize;
    let mut total_image_count = 0usize;
    let mut word_counts: Vec<(&str, &str, usize)> = Vec::with_capacity(snapshot.notes.len());
    for note in &snapshot.notes {
        let content = snapshot
            .note_bodies
            .get(&note.slug)
            .map(String::as_str)
            .unwrap_or("");
        let word_count = word_count_for_content(content);
        total_word_count += word_count;
        total_image_count += content.matches("![").count();
        word_counts.push((note.slug.as_str(), note.title.as_str(), word_count));
    }
    let avg_word_count = if note_count > 0 {
        total_word_count / note_count as usize
    } else {
        0
    };

    word_counts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
    let longest_notes: Vec<NoteWordRef> = word_counts
        .iter()
        .take(5)
        .map(|(slug, title, word_count)| NoteWordRef {
            title: (*title).to_string(),
            slug: (*slug).to_string(),
            word_count: *word_count,
        })
        .collect();

    word_counts.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(b.0)));
    let shortest_notes: Vec<NoteWordRef> = word_counts
        .iter()
        .filter(|(_, _, word_count)| *word_count > 0)
        .take(5)
        .map(|(slug, title, word_count)| NoteWordRef {
            title: (*title).to_string(),
            slug: (*slug).to_string(),
            word_count: *word_count,
        })
        .collect();

    let mut tag_counts: BTreeMap<&str, i64> = BTreeMap::new();
    for note in &snapshot.notes {
        for tag in snapshot.tags_by_note.get(&note.slug).into_iter().flatten() {
            *tag_counts.entry(tag.as_str()).or_insert(0) += 1;
        }
    }
    let tag_count = tag_counts.len() as i64;
    let mut top_tags: Vec<TagStat> = tag_counts
        .into_iter()
        .map(|(tag, note_count)| TagStat {
            tag: tag.to_string(),
            note_count,
        })
        .collect();
    top_tags.sort_by(|a, b| {
        b.note_count
            .cmp(&a.note_count)
            .then_with(|| a.tag.cmp(&b.tag))
    });
    top_tags.truncate(20);

    let link_count = snapshot.links.len() as i64;

    let mut backlinks_by_target: BTreeMap<&str, i64> = BTreeMap::new();
    for link in &snapshot.links {
        *backlinks_by_target
            .entry(link.target_slug.as_str())
            .or_insert(0) += 1;
    }
    let mut most_linked: Vec<LinkedNoteRef> = snapshot
        .notes
        .iter()
        .filter_map(|note| {
            let backlink_count = *backlinks_by_target.get(note.slug.as_str())?;
            (backlink_count > 0).then(|| LinkedNoteRef {
                title: note.title.clone(),
                slug: note.slug.clone(),
                backlink_count,
            })
        })
        .collect();
    most_linked.sort_by(|a, b| {
        b.backlink_count
            .cmp(&a.backlink_count)
            .then_with(|| a.title.cmp(&b.title))
    });
    most_linked.truncate(20);

    let mut created_date_status = crate::api_types::CreatedDateStatus::Complete;
    let created_dates: Vec<i64> = snapshot
        .notes
        .iter()
        .map(|note| {
            let (created, shortfall) = created_date(note, dating);
            if let Some(shortfall) = shortfall {
                // A walk still running outranks a gap it cannot fill: the
                // first is worth asking again about, the second is not.
                if created_date_status != crate::api_types::CreatedDateStatus::Reading {
                    created_date_status = shortfall;
                }
            }
            created
        })
        .collect();
    let activity_by_month = activity_window(created_dates.into_iter(), now);

    let mut folder_counts: BTreeMap<String, i64> = BTreeMap::new();
    for note in &snapshot.notes {
        *folder_counts
            .entry(top_folder(&note.relative_path))
            .or_insert(0) += 1;
    }
    let mut notes_per_folder: Vec<FolderStat> = folder_counts
        .into_iter()
        .map(|(folder, note_count)| FolderStat { folder, note_count })
        .collect();
    notes_per_folder.sort_by(|a, b| {
        b.note_count
            .cmp(&a.note_count)
            .then_with(|| a.folder.cmp(&b.folder))
    });

    let orphan_notes = link_findings::orphan_notes(snapshot);

    let mut no_tag_notes: Vec<NoteRef> = snapshot
        .notes
        .iter()
        .filter(|note| {
            snapshot
                .tags_by_note
                .get(&note.slug)
                .is_none_or(|tags| tags.is_empty())
        })
        .map(|note| NoteRef {
            title: note.title.clone(),
            slug: note.slug.clone(),
        })
        .collect();
    no_tag_notes.sort_by(|a, b| a.title.cmp(&b.title));

    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    let week_threshold = now_ns.saturating_sub(7 * 86_400 * 1_000_000_000);
    let month_threshold = now_ns.saturating_sub(30 * 86_400 * 1_000_000_000);

    let mut week_notes: Vec<&crate::cache::vault_snapshots::VaultSnapshotNote> = snapshot
        .notes
        .iter()
        .filter(|note| note.mtime_ns >= week_threshold)
        .collect();
    week_notes.sort_by_key(|note| std::cmp::Reverse(note.mtime_ns));
    let week_total = week_notes.len() as i64;
    let week_notes: Vec<NoteRef> = week_notes
        .into_iter()
        .take(20)
        .map(|note| NoteRef {
            title: note.title.clone(),
            slug: note.slug.clone(),
        })
        .collect();

    let mut month_notes: Vec<&crate::cache::vault_snapshots::VaultSnapshotNote> = snapshot
        .notes
        .iter()
        .filter(|note| note.mtime_ns >= month_threshold)
        .collect();
    month_notes.sort_by_key(|note| std::cmp::Reverse(note.mtime_ns));
    let month_total = month_notes.len() as i64;
    let month_notes: Vec<NoteRef> = month_notes
        .into_iter()
        .take(20)
        .map(|note| NoteRef {
            title: note.title.clone(),
            slug: note.slug.clone(),
        })
        .collect();

    VaultStatsResponse {
        note_count,
        word_count: total_word_count,
        tag_count,
        link_count,
        image_count: total_image_count,
        avg_word_count,
        vault_size_bytes,
        total_outgoing_links: link_count,
        total_backlinks: link_count,
        top_tags,
        most_linked,
        activity_by_month,
        created_date_status,
        notes_per_folder,
        longest_notes,
        shortest_notes,
        orphan_notes,
        no_tag_notes,
        modified_this_week: NoteList {
            count: week_total,
            notes: week_notes,
        },
        modified_this_month: NoteList {
            count: month_total,
            notes: month_notes,
        },
    }
}

/// How many calendar months the "Notes created" window spans, counting the
/// month it ends in. The Stats page names this number in its heading.
const ACTIVITY_WINDOW_MONTHS: i32 = 6;

/// The `ACTIVITY_WINDOW_MONTHS` UTC calendar months ending at the month `now`
/// falls in, oldest first, each carrying how many of `created_ns` land in it.
///
/// The window is generated from the calendar rather than harvested from the
/// data, which is what makes the chart a timeline: a month nobody wrote in
/// keeps its column with a count of zero instead of disappearing, and a Note
/// older than the window is counted nowhere rather than folding into the
/// oldest column. The result is always exactly `ACTIVITY_WINDOW_MONTHS`
/// entries long, including for a Vault with no Notes at all, so a reader can
/// divide by the window rather than by however many bars arrived.
///
/// Months are stepped through as `year * 12 + month`, which cannot fail the
/// way subtracting months from a date near the proleptic year zero can, and
/// the `YYYY-MM` keys sort chronologically, so collecting them into a
/// `BTreeMap` puts the window in time order for free.
fn activity_window(
    created_ns: impl Iterator<Item = i64>,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<crate::api_types::MonthActivity> {
    use chrono::Datelike;

    let last = now.year() * 12 + now.month0() as i32;
    let mut counts: BTreeMap<String, i64> = (0..ACTIVITY_WINDOW_MONTHS)
        .map(|months_back| {
            let month = last - months_back;
            let key = format!(
                "{:04}-{:02}",
                month.div_euclid(12),
                month.rem_euclid(12) + 1
            );
            (key, 0)
        })
        .collect();
    for created in created_ns {
        if let Some(count) = counts.get_mut(&month_key(created)) {
            *count += 1;
        }
    }
    counts
        .into_iter()
        .map(|(month, created_count)| crate::api_types::MonthActivity {
            month,
            created_count,
        })
        .collect()
}

/// How long a stats read waits for a Vault's history walk before answering
/// with modification times and [`CreatedDateStatus::Reading`]. Long enough
/// that an ordinary Vault's first read after a restart is exact, short enough
/// that a very long history does not hold the page.
///
/// [`CreatedDateStatus::Reading`]: crate::api_types::CreatedDateStatus::Reading
const HISTORY_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Where one Vault's notes get a created date when they do not state one.
enum NoteDating {
    /// A plain folder: modification time is all there is.
    Files,
    /// A Git-backed Vault. `prefix` is the Vault's subdirectory inside the
    /// repository, `/`-separated, which turns a note's Vault path into the
    /// repository path its history is kept under.
    Git {
        history: crate::git::HistoryRead,
        prefix: Option<String>,
    },
}

/// A note's created date in nanoseconds since the Unix epoch (#300, ADR-29),
/// and why it is only an estimate when it is one.
///
/// A `created` property that reads as a date wins, then the commit that first
/// added the note, then its modification time. The shortfall is reported only
/// when history should have dated the note and could not; a plain folder
/// falling back to modification time, or a note nobody has committed yet, is
/// the normal answer rather than a gap.
fn created_date(
    note: &crate::cache::vault_snapshots::VaultSnapshotNote,
    dating: &NoteDating,
) -> (i64, Option<crate::api_types::CreatedDateStatus>) {
    use crate::api_types::CreatedDateStatus;
    use crate::git::{FirstAdd, HistoryRead};

    if let Some(stated) = note
        .metadata
        .properties
        .get("created")
        .and_then(serde_json::Value::as_str)
        .and_then(stated_date)
    {
        return (stated, None);
    }
    let NoteDating::Git { history, prefix } = dating else {
        return (note.mtime_ns, None);
    };
    match history {
        HistoryRead::Ready(first_adds) => {
            // History knows the note by its file's name, extension spelled
            // as on disk (#675), under the Vault's folder in the repository.
            let path = match prefix {
                Some(prefix) => format!("{prefix}/{}", note.file_path()),
                None => note.file_path(),
            };
            match first_adds.lookup(&path) {
                FirstAdd::Known(created) => (created, None),
                FirstAdd::Uncommitted => (note.mtime_ns, None),
                FirstAdd::Unknown => (note.mtime_ns, Some(CreatedDateStatus::Estimated)),
            }
        }
        HistoryRead::Reading => (note.mtime_ns, Some(CreatedDateStatus::Reading)),
        HistoryRead::Unavailable => (note.mtime_ns, Some(CreatedDateStatus::Estimated)),
    }
}

/// A `created` property's date as nanoseconds since the Unix epoch, or `None`
/// for text that is not a date.
///
/// The calendar day is kept as written, whatever zone the value names:
/// `2026-03-01T00:30:00+01:00` is a note started on the first of March, which
/// is what its author meant, even though it is still February in UTC.
fn stated_date(text: &str) -> Option<i64> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime};

    let text = text.trim();
    let written = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .or_else(|| {
            [
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%dT%H:%M",
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%d %H:%M",
            ]
            .into_iter()
            .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
        })
        .or_else(|| {
            DateTime::parse_from_rfc3339(text)
                .ok()
                .map(|instant| instant.naive_local())
        })?;
    written.and_utc().timestamp_nanos_opt()
}

/// The zero-padded `YYYY-MM` UTC month a nanosecond Unix timestamp falls in,
/// matching `strftime('%Y-%m', mtime_ns / 1e9, 'unixepoch')`'s UTC bucketing.
fn month_key(mtime_ns: i64) -> String {
    let seconds = mtime_ns.div_euclid(1_000_000_000);
    let nanos = mtime_ns.rem_euclid(1_000_000_000) as u32;
    chrono::DateTime::from_timestamp(seconds, nanos)
        .map(|datetime| datetime.format("%Y-%m").to_string())
        .unwrap_or_default()
}

/// The first path segment of a note's Vault-relative path, or `""` for a
/// Vault-root note — matching the legacy SQL's
/// `instr(relative_path, '/')`-based top-level folder split.
fn top_folder(relative_path: &str) -> String {
    relative_path
        .split_once('/')
        .map_or(String::new(), |(folder, _rest)| folder.to_string())
}

fn word_count_for_content(content: &str) -> usize {
    strip_frontmatter(content).split_whitespace().count()
}

fn strip_frontmatter(content: &str) -> &str {
    let stripped = content.trim_start_matches('\n');
    let Some(body) = stripped.strip_prefix("---\n") else {
        return content;
    };
    if let Some(pos) = body.find("\n---\n") {
        return &body[pos + 5..];
    }
    if body.strip_suffix("\n---").is_some() {
        return "";
    }
    content
}

#[cfg(test)]
mod parsing_tests {
    use super::*;

    #[test]
    fn vault_scope_parses_all_and_canonical_ids_and_rejects_everything_else() {
        assert_eq!(
            VaultScope::parse("all").expect("all parses"),
            VaultScope::All
        );

        let vault_id = VaultId::generate().expect("generate Vault id");
        assert_eq!(
            VaultScope::parse(&vault_id.to_string()).expect("uuid parses"),
            VaultScope::One(vault_id)
        );

        let error = VaultScope::parse("not-a-scope").expect_err("malformed scope rejected");
        assert_eq!(error.code, "invalid_scope");
        assert!(!error.retryable);
        assert_eq!(error.vault_id, None);

        let error = VaultScope::parse("All").expect_err("case-sensitive literal only");
        assert_eq!(error.code, "invalid_scope");
    }

    #[test]
    fn layer_selection_matches_default_all_and_named_token_semantics() {
        let surface = BrowseSurface::Everything;
        assert_eq!(
            surface.layer_selection(None),
            LayerSelection::default_surface()
        );
        assert_eq!(
            surface.layer_selection(Some("")),
            LayerSelection::default_surface()
        );
        assert_eq!(surface.layer_selection(Some("all")), LayerSelection::All);
        assert_eq!(surface.layer_selection(Some("ALL")), LayerSelection::All);

        assert_eq!(
            surface.layer_selection(Some("sources")),
            LayerSelection::Set {
                include_default: false,
                layers: ["sources".to_string()].into_iter().collect(),
            }
        );
        assert_eq!(
            surface.layer_selection(Some("default, sources")),
            LayerSelection::Set {
                include_default: true,
                layers: ["sources".to_string()].into_iter().collect(),
            }
        );
    }

    /// #109: on a restricted surface the selector is not an escape hatch, and
    /// it is clamped rather than rejected, so a `layers=` link keeps working
    /// and returns what an unadorned read would.
    #[test]
    fn a_restricted_surface_clamps_every_selector_to_the_default_surface() {
        for raw in [None, Some("all"), Some("sources"), Some("default,sources")] {
            assert_eq!(
                BrowseSurface::DefaultOnly.layer_selection(raw),
                LayerSelection::default_surface(),
                "{raw:?}"
            );
        }
    }

    /// #109: a withheld Note's Markdown text must go the way its row does. The
    /// detailed stats report is the one projection that reads bodies, and it
    /// looks them up by slug, so a body left behind here would be text from a
    /// demoted Note sitting in a snapshot the restricted surface produced.
    #[test]
    fn a_restricted_surface_withholds_a_demoted_notes_body_with_its_row() {
        let read = VaultSnapshotRead {
            notes: vec![
                snapshot_note("wiki", None),
                snapshot_note("clip", Some("sources")),
            ],
            links: Vec::new(),
            tags_by_note: BTreeMap::new(),
            note_bodies: [
                ("wiki".to_string(), "public text".to_string()),
                ("clip".to_string(), "demoted text".to_string()),
            ]
            .into_iter()
            .collect(),
            layer_catalog: Vec::new(),
        };

        let restricted = BrowseSurface::DefaultOnly.restrict(read);

        assert_eq!(
            restricted
                .notes
                .iter()
                .map(|note| &note.slug)
                .collect::<Vec<_>>(),
            vec!["wiki"]
        );
        assert_eq!(
            restricted.note_bodies.keys().collect::<Vec<_>>(),
            vec!["wiki"],
            "a demoted Note's text must not survive the row it belongs to"
        );
    }

    fn snapshot_note(
        slug: &str,
        layer: Option<&str>,
    ) -> crate::cache::vault_snapshots::VaultSnapshotNote {
        crate::cache::vault_snapshots::VaultSnapshotNote {
            title: slug.to_string(),
            slug: slug.to_string(),
            relative_path: slug.to_string(),
            extension: "md".to_string(),
            size_bytes: 0,
            mtime_ns: 0,
            layer: layer.map(str::to_string),
            metadata: crate::vault::NoteMetadata::default(),
        }
    }

    /// A code neither surface knows must not leak as a novel one, and the
    /// core's internal spelling for a missing runtime must not either.
    #[test]
    fn public_read_error_codes_collapse_unknown_and_internal_spellings() {
        let vault_id = VaultId::generate().expect("generate Vault id");
        let error = unavailable(
            vault_id,
            "vault_runtime_not_active",
            "no runtime".to_string(),
            true,
        );
        assert_eq!(error.public_code(), "vault_unavailable");

        let error = unavailable(vault_id, "something_new", "?".to_string(), false);
        let operation = error.into_operation_error();
        assert_eq!(operation.code, "vault_unavailable");
        assert_eq!(operation.vault_id, Some(vault_id));

        let error = unavailable(vault_id, "vault_disabled", "off".to_string(), false);
        assert_eq!(error.into_operation_error().code, "vault_disabled");
    }

    /// Noon UTC on a date, as the `DateTime` the activity window reads its
    /// calendar from.
    fn utc(year: i32, month: u32, day: u32) -> chrono::DateTime<chrono::Utc> {
        chrono::NaiveDate::from_ymd_opt(year, month, day)
            .and_then(|date| date.and_hms_opt(12, 0, 0))
            .expect("valid test date")
            .and_utc()
    }

    /// Noon UTC on a date, as a Note's nanosecond modification time.
    fn mtime(year: i32, month: u32, day: u32) -> i64 {
        utc(year, month, day)
            .timestamp_nanos_opt()
            .expect("test date inside the nanosecond range")
    }

    fn months(window: &[crate::api_types::MonthActivity]) -> Vec<(&str, i64)> {
        window
            .iter()
            .map(|entry| (entry.month.as_str(), entry.created_count))
            .collect()
    }

    /// The window is generated from the calendar, not harvested from the data
    /// (#298). A month nobody wrote in keeps its column with a zero, and a Note
    /// older than the window is counted nowhere rather than folding into the
    /// oldest bar.
    #[test]
    fn activity_window_spans_six_calendar_months_oldest_first_with_zero_gaps() {
        let mtimes = [
            mtime(2026, 9, 18),
            mtime(2026, 9, 1),
            mtime(2026, 7, 30),
            mtime(2026, 4, 1),
            // Eighteen months before the window, which used to earn a bar of
            // its own under a "last 6 months" heading.
            mtime(2025, 2, 14),
            mtime(2025, 2, 15),
            // The day before the window opens.
            mtime(2026, 3, 31),
        ];

        let window = activity_window(mtimes.into_iter(), utc(2026, 9, 18));

        assert_eq!(
            months(&window),
            vec![
                ("2026-04", 1),
                ("2026-05", 0),
                ("2026-06", 0),
                ("2026-07", 1),
                ("2026-08", 0),
                ("2026-09", 2),
            ]
        );
    }

    /// The six keys walk backwards through the calendar, so the window's first
    /// month is five months before its last across a year boundary too, and a
    /// Vault untouched since before it renders six honest zeroes rather than
    /// six old months wearing the heading.
    #[test]
    fn activity_window_crosses_a_year_boundary_and_zero_fills_an_untouched_vault() {
        let mtimes = [mtime(2024, 11, 2), mtime(2025, 7, 31)];

        let window = activity_window(mtimes.into_iter(), utc(2026, 1, 5));

        assert_eq!(
            months(&window),
            vec![
                ("2025-08", 0),
                ("2025-09", 0),
                ("2025-10", 0),
                ("2025-11", 0),
                ("2025-12", 0),
                ("2026-01", 0),
            ]
        );
    }

    /// A snapshot note at `relative_path`, which like every snapshot path
    /// leaves off the `.md`.
    fn dated_note(
        relative_path: &str,
        mtime_ns: i64,
        created: Option<&str>,
    ) -> crate::cache::vault_snapshots::VaultSnapshotNote {
        let mut note = snapshot_note(relative_path, None);
        note.relative_path = relative_path.to_string();
        note.mtime_ns = mtime_ns;
        if let Some(created) = created {
            note.metadata.properties = serde_json::json!({ "created": created });
        }
        note
    }

    fn git_dating(history: crate::git::HistoryRead, prefix: Option<&str>) -> NoteDating {
        NoteDating::Git {
            history,
            prefix: prefix.map(str::to_string),
        }
    }

    fn ready(dates: &[(&str, Option<i64>)]) -> crate::git::HistoryRead {
        crate::git::HistoryRead::Ready(Arc::new(crate::git::FirstAdds::from_dates(
            dates.iter().copied(),
        )))
    }

    /// A `created` property the author wrote beats the history and the file,
    /// in a plain folder and a Git-backed Vault alike (ADR-29).
    #[test]
    fn a_stated_created_date_wins_over_history_and_the_file() {
        let note = dated_note("Idea", mtime(2026, 9, 18), Some("2024-05-03"));
        let expected = mtime(2024, 5, 3) - 12 * 3_600 * 1_000_000_000;

        assert_eq!(created_date(&note, &NoteDating::Files), (expected, None));
        let git = git_dating(ready(&[("Idea.md", Some(mtime(2026, 2, 1)))]), None);
        assert_eq!(created_date(&note, &git), (expected, None));
    }

    /// Text that is not a date is passed over rather than failing the note.
    #[test]
    fn an_unreadable_created_date_falls_through_to_the_next_source() {
        let note = dated_note("Idea", mtime(2026, 9, 18), Some("not-a-date"));

        assert_eq!(
            created_date(&note, &NoteDating::Files),
            (mtime(2026, 9, 18), None)
        );
        let git = git_dating(ready(&[("Idea.md", Some(mtime(2026, 2, 1)))]), None);
        assert_eq!(created_date(&note, &git), (mtime(2026, 2, 1), None));
    }

    /// A Vault that is one folder of a bigger repository looks its notes up
    /// under that folder.
    #[test]
    fn a_git_vault_dates_notes_from_history_under_its_subdirectory() {
        let note = dated_note("ideas/Idea", mtime(2026, 9, 18), None);
        let git = git_dating(
            ready(&[("notes/ideas/Idea.md", Some(mtime(2026, 4, 2)))]),
            Some("notes"),
        );

        assert_eq!(created_date(&note, &git), (mtime(2026, 4, 2), None));
    }

    /// History knows a `.MD` note by its own file name (#675).
    #[test]
    fn a_git_vault_dates_a_note_by_the_case_its_extension_is_written_in() {
        let mut note = dated_note("ideas/Upper", mtime(2026, 9, 18), None);
        note.extension = "MD".to_string();
        let git = git_dating(
            ready(&[("notes/ideas/Upper.MD", Some(mtime(2026, 4, 2)))]),
            Some("notes"),
        );

        assert_eq!(created_date(&note, &git), (mtime(2026, 4, 2), None));
    }

    /// Falling back to the file is only a shortfall when history should have
    /// had the answer: never for a plain folder or a note not committed yet.
    #[test]
    fn only_missing_history_marks_a_fallback_as_an_estimate() {
        use crate::api_types::CreatedDateStatus;
        let note = dated_note("Idea", mtime(2026, 9, 18), None);
        let file = mtime(2026, 9, 18);

        assert_eq!(created_date(&note, &NoteDating::Files), (file, None));
        assert_eq!(
            created_date(&note, &git_dating(ready(&[]), None)),
            (file, None),
            "an uncommitted note is simply new"
        );
        assert_eq!(
            created_date(&note, &git_dating(ready(&[("Idea.md", None)]), None)),
            (file, Some(CreatedDateStatus::Estimated)),
            "a note from a shallow clone's graft point"
        );
        assert_eq!(
            created_date(
                &note,
                &git_dating(crate::git::HistoryRead::Unavailable, None)
            ),
            (file, Some(CreatedDateStatus::Estimated))
        );
        assert_eq!(
            created_date(&note, &git_dating(crate::git::HistoryRead::Reading, None)),
            (file, Some(CreatedDateStatus::Reading))
        );
    }

    /// The report charts created dates, and says when some were estimated. A
    /// walk still running outranks a gap, because asking again helps.
    #[test]
    fn the_report_charts_created_dates_and_reports_the_weakest_source() {
        use crate::api_types::CreatedDateStatus;
        let read =
            |notes: Vec<crate::cache::vault_snapshots::VaultSnapshotNote>| VaultSnapshotRead {
                notes,
                links: Vec::new(),
                tags_by_note: BTreeMap::new(),
                note_bodies: BTreeMap::new(),
                layer_catalog: Vec::new(),
            };
        let now = utc(2026, 9, 18);
        // Every file was touched in September, the way a fresh clone leaves it.
        let snapshot = read(vec![
            dated_note("a", mtime(2026, 9, 10), None),
            dated_note("b", mtime(2026, 9, 10), None),
            dated_note("c", mtime(2026, 9, 10), Some("2026-06-15")),
        ]);
        let history = ready(&[
            ("a.md", Some(mtime(2026, 4, 1))),
            ("b.md", Some(mtime(2026, 4, 20))),
        ]);

        let stats = detailed_stats_for(&snapshot, &git_dating(history, None), now);

        assert_eq!(
            months(&stats.activity_by_month),
            vec![
                ("2026-04", 2),
                ("2026-05", 0),
                ("2026-06", 1),
                ("2026-07", 0),
                ("2026-08", 0),
                ("2026-09", 0),
            ]
        );
        assert_eq!(stats.created_date_status, CreatedDateStatus::Complete);
        assert_eq!(
            stats.modified_this_week.count, 0,
            "the recent lists still follow modification time"
        );

        let estimated =
            detailed_stats_for(&snapshot, &git_dating(ready(&[("a.md", None)]), None), now);
        assert_eq!(estimated.created_date_status, CreatedDateStatus::Estimated);

        let reading = detailed_stats_for(
            &snapshot,
            &git_dating(crate::git::HistoryRead::Reading, None),
            now,
        );
        assert_eq!(reading.created_date_status, CreatedDateStatus::Reading);

        let plain = detailed_stats_for(&snapshot, &NoteDating::Files, now);
        assert_eq!(plain.created_date_status, CreatedDateStatus::Complete);
    }

    /// A stated date keeps the calendar day its author wrote, whatever zone it
    /// names, in every shape the query language already accepts.
    #[test]
    fn a_stated_created_date_keeps_the_day_as_written() {
        let midnight = |year, month, day| mtime(year, month, day) - 12 * 3_600 * 1_000_000_000;

        assert_eq!(stated_date("2026-03-01"), Some(midnight(2026, 3, 1)));
        assert_eq!(stated_date(" 2026-03-01 "), Some(midnight(2026, 3, 1)));
        assert_eq!(stated_date("2026-03-01T12:00"), Some(mtime(2026, 3, 1)));
        assert_eq!(stated_date("2026-03-01 12:00:00"), Some(mtime(2026, 3, 1)));
        assert_eq!(
            stated_date("2026-03-01T00:30:00+01:00").map(month_key),
            Some("2026-03".to_string()),
            "still February in UTC, but the author wrote March"
        );
        assert_eq!(stated_date("yesterday"), None);
        assert_eq!(stated_date("2026-13-01"), None);
    }

    /// A Vault with nothing in it still has a calendar, so the chart still has
    /// six columns to draw.
    #[test]
    fn activity_window_is_six_zero_entries_for_a_vault_with_no_notes() {
        let window = activity_window(std::iter::empty(), utc(2026, 9, 18));

        assert_eq!(window.len(), 6);
        assert!(window.iter().all(|entry| entry.created_count == 0));
        assert_eq!(window.last().expect("six entries").month, "2026-09");
    }
}

#[cfg(test)]
mod tests {
    use crate::people::VaultAccess;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use tempfile::TempDir;

    use super::{
        BrowseSurface, NoteDownload, NoteQuery, NoteQueryCondition, PropertyOperator,
        TextMatchPlace, TextMatchPlaces, TextMatchRequest, TextMatchResponse, TextMatchSnippet,
        TextMatchUnread, TextMatchUnreadReason, TreeScope, VaultExplorerFolder,
        VaultParticipantState, VaultReadCore, VaultScope, clamp_tree_max_depth,
    };
    use crate::cache::SqliteCache;
    use crate::embed::StubEmbedder;
    use crate::vault::VaultIndex;
    use crate::vault_registry::{NewVaultDefinition, VaultId, VaultRegistryStore, VaultSource};
    use crate::vault_runtime::VaultCollectionRuntime;

    struct Workspace {
        _directory: TempDir,
        cache: SqliteCache,
        vaults: VaultCollectionRuntime,
        vault_ids: Vec<VaultId>,
        vault_paths: Vec<std::path::PathBuf>,
    }

    fn workspace(vaults: &[(&str, &[(&str, &str)])]) -> Workspace {
        let directory = tempfile::tempdir().expect("tempdir");
        let store = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let cache = SqliteCache::in_memory(384).expect("cache");
        let runtime = VaultCollectionRuntime::new();
        let mut revision = 0;
        let mut snapshot = None;
        let mut vault_ids = Vec::new();
        let mut vault_paths = Vec::new();
        for (number, (name, files)) in vaults.iter().enumerate() {
            let path = directory.path().join(format!("vault-{number}"));
            write_files(&path, files);
            let next = store
                .add(
                    revision,
                    NewVaultDefinition {
                        name: (*name).to_string(),
                        enabled: true,
                        source: VaultSource::Local { path: path.clone() },
                        exclude_patterns: Vec::new(),
                        https_credentials: None,
                        archive_folder: None,
                        commit_identity: None,
                    },
                )
                .expect("add Vault");
            revision = next.revision();
            let vault_id = next
                .definitions()
                .find(|definition| definition.name() == *name)
                .expect("new definition")
                .vault_id();
            vault_ids.push(vault_id);
            vault_paths.push(path);
            snapshot = Some(next);
        }
        let snapshot =
            snapshot.unwrap_or_else(|| match store.load().expect("load empty registry") {
                crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
                crate::vault_registry::VaultRegistryState::Recovery(_) => {
                    panic!("unexpected recovery")
                }
            });
        runtime.reconcile(&store, &snapshot);
        let embedder = StubEmbedder::new(384);
        for (vault_id, path) in vault_ids.iter().zip(&vault_paths) {
            let index = VaultIndex::build(path).expect("index");
            cache
                .replace_vault_snapshot(*vault_id, &index, &embedder)
                .expect("publish snapshot");
        }
        Workspace {
            _directory: directory,
            cache,
            vaults: runtime,
            vault_ids,
            vault_paths,
        }
    }

    fn write_files(root: &Path, files: &[(&str, &str)]) {
        for (path, contents) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
            std::fs::write(path, contents).expect("write note");
        }
    }

    // -----------------------------------------------------------------------
    // Text match: every Note containing one literal string (#500, ADR-46)
    // -----------------------------------------------------------------------

    #[test]
    fn link_findings_reports_missing_targets_outside_code() {
        let workspace = workspace(&[(
            "Notes",
            &[(
                "Home.md",
                "[[Absent]] [missing](Gone.md) `[[Inline]]`\n```md\n[[Fenced]]\n```\n![[missing.png]]",
            )],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let result = reads
            .find_link_problems(
                workspace.vault_ids[0],
                super::LinkFindingKind::BrokenLinks,
                None,
                None,
            )
            .expect("findings");
        assert_eq!(result.data.total, 2);
        assert_eq!(
            serde_json::to_value(&result.data.findings).unwrap(),
            serde_json::json!([
                {"target": "Absent", "notes": [{"title": "Home", "slug": "home"}]},
                {"target": "Gone.md", "notes": [{"title": "Home", "slug": "home"}]}
            ])
        );
    }

    #[test]
    fn link_findings_name_an_embed_of_a_missing_note_and_no_attachment() {
        let workspace = workspace(&[(
            "Notes",
            &[
                (
                    "Home.md",
                    "![[Deleted#Part|200]] ![[Old/Gone.md]] ![[There]] ![[#Here]]\n\
                     ![[missing.png]] ![[missing.pdf#page=2]] `![[Inline]]`",
                ),
                ("There.md", "# There"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let result = reads
            .find_link_problems(
                workspace.vault_ids[0],
                super::LinkFindingKind::BrokenLinks,
                None,
                None,
            )
            .expect("findings");
        assert_eq!(
            serde_json::to_value(&result.data.findings).unwrap(),
            serde_json::json!([
                {"target": "Deleted", "notes": [{"title": "Home", "slug": "home"}]},
                {"target": "Old/Gone.md", "notes": [{"title": "Home", "slug": "home"}]}
            ])
        );
    }

    #[test]
    fn link_findings_orphans_agree_with_stats_and_dead_ends_are_paged() {
        use super::LinkFindingKind::{DeadEnds, Orphans};
        let workspace = workspace(&[(
            "Notes",
            &[
                ("Home.md", "[[Plan]]"),
                ("Plan.md", "A linked destination."),
                ("Alone.md", "An isolated note."),
                ("Broken.md", "[[Missing]]"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let id = workspace.vault_ids[0];
        let orphans = reads
            .find_link_problems(id, Orphans, None, None)
            .expect("orphans")
            .data;
        let stats = reads.statistics_detail(id).expect("stats").stats;
        assert_eq!(
            serde_json::to_value(&orphans.findings).unwrap(),
            serde_json::to_value(stats.orphan_notes).unwrap()
        );
        assert_eq!(orphans.total, 2);
        let page = reads
            .find_link_problems(id, DeadEnds, Some(2), None)
            .expect("first page")
            .data;
        assert_eq!(page.total, 3);
        assert_eq!(
            serde_json::to_value(&page.findings).unwrap(),
            serde_json::json!([
                {"title":"Alone", "slug":"alone"}, {"title":"Broken", "slug":"broken"}
            ])
        );
        let last = reads
            .find_link_problems(id, DeadEnds, Some(2), page.next_cursor.as_deref())
            .expect("last page")
            .data;
        assert_eq!(last.total, 3);
        assert_eq!(
            serde_json::to_value(&last.findings).unwrap(),
            serde_json::json!([{"title":"Plan", "slug":"plan"}])
        );
        assert!(last.next_cursor.is_none());
        assert!(
            reads
                .find_link_problems(id, DeadEnds, None, Some("999"))
                .unwrap()
                .data
                .findings
                .is_empty()
        );
        let error = reads
            .find_link_problems(id, DeadEnds, None, Some("bad"))
            .unwrap_err();
        assert_eq!(error.public_code(), "invalid_link_findings_cursor");
        assert!(!error.retryable);
    }

    #[test]
    fn link_findings_keep_source_context_ambiguity_and_one_generation() {
        use super::LinkFindingKind::BrokenLinks;
        let workspace = workspace(&[(
            "Notes",
            &[
                (
                    "Root.md",
                    "[[Duplicate]] [path](../Target.md) [[Shared missing]] [[Shared missing]]",
                ),
                (
                    "a/Source.md",
                    "[[Duplicate]] [path](../Target.md) [[Shared missing]]",
                ),
                ("a/Duplicate.md", "First copy."),
                ("b/Duplicate.md", "Second copy."),
                ("Target.md", "A real destination."),
                ("archive/.hatchdoor-layer", "archive"),
                ("archive/Old.md", "[[Hidden missing]]"),
                (".trash/Trashed.md", "[[Trash missing]]"),
            ],
        )]);
        let id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        // A note added after publication must not change this generation's resolution.
        std::fs::write(
            workspace.vault_paths[0].join("Shared missing.md"),
            "New destination.",
        )
        .unwrap();
        let result = reads
            .find_link_problems(id, BrokenLinks, Some(2), None)
            .unwrap()
            .data;
        assert_eq!(result.total, 4);
        assert_eq!(
            serde_json::to_value(&result.findings).unwrap(),
            serde_json::json!([
                {"target":"../Target.md", "notes":[{"title":"Root", "slug":"root"}]},
                {"target":"Duplicate", "notes":[{"title":"Root", "slug":"root"}]}
            ])
        );
        let last = reads
            .find_link_problems(id, BrokenLinks, Some(2), result.next_cursor.as_deref())
            .unwrap()
            .data;
        assert_eq!(last.total, 4);
        assert_eq!(
            serde_json::to_value(&last.findings).unwrap(),
            serde_json::json!([
                {"target":"Hidden missing", "notes":[{"title":"Old", "slug":"old"}]},
                {"target":"Shared missing", "notes":[{"title":"Root", "slug":"root"}, {"title":"Source", "slug":"source"}]}
            ])
        );
        assert!(last.next_cursor.is_none());
        let restricted = reads
            .on_surface(BrowseSurface::DefaultOnly)
            .find_link_problems(id, BrokenLinks, None, None)
            .unwrap();
        assert_eq!(restricted.data.total, 3);
    }

    fn text(needle: &str) -> TextMatchRequest {
        TextMatchRequest {
            text: needle.to_string(),
            ..TextMatchRequest::default()
        }
    }

    fn found(
        reads: &VaultReadCore<'_>,
        scope: VaultScope,
        request: &TextMatchRequest,
    ) -> TextMatchResponse {
        reads.find_text(scope, request).expect("text match").data
    }

    fn found_paths(response: &TextMatchResponse) -> Vec<&str> {
        response
            .notes
            .iter()
            .map(|note| note.relative_path.as_str())
            .collect()
    }

    #[test]
    fn a_text_match_returns_only_the_notes_that_contain_the_whole_string() {
        let workspace = workspace(&[(
            "Notes",
            &[
                ("Rename.md", "# Rename\n\nSee old-name.md for the plan."),
                (
                    "Other.md",
                    "# Other\n\nThis mentions new-name.md and old habits.",
                ),
                ("Plain.md", "# Plain\n\nNothing relevant."),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let projection = reads
            .find_text(VaultScope::All, &text("old-name.md"))
            .expect("text match");

        assert!(!projection.partial);
        let response = projection.data;
        assert_eq!(found_paths(&response), ["Rename"]);
        assert_eq!(response.total_notes, 1);
        assert_eq!(response.total_occurrences, 1);
        assert!(!response.truncated);
        let note = &response.notes[0];
        assert_eq!(note.vault_id, workspace.vault_ids[0]);
        assert_eq!(
            (note.title.as_str(), note.slug.as_str()),
            ("Rename", "rename")
        );
        assert_eq!(note.layer, None);
        assert_eq!(
            note.snippets,
            [TextMatchSnippet {
                place: TextMatchPlace::Body,
                line: Some(3),
                text: "See old-name.md for the plan.".to_string(),
            }]
        );
    }

    #[test]
    fn a_text_match_counts_every_occurrence_and_keeps_true_totals_past_the_limit() {
        let workspace = workspace(&[
            (
                "First",
                &[
                    ("a/Five.md", "kiwi kiwi\nkiwi\n\nkiwi and kiwi"),
                    ("c/One.md", "one kiwi"),
                ],
            ),
            ("Second", &[("b/Two.md", "kiwi\nkiwi")]),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let all = found(&reads, VaultScope::All, &text("kiwi"));
        // Path first, across Vaults, so the second Vault's Note sits between
        // the first Vault's two.
        assert_eq!(found_paths(&all), ["a/Five", "b/Two", "c/One"]);
        assert_eq!(all.notes[0].occurrences, 5);
        assert_eq!((all.total_notes, all.total_occurrences), (3, 8));
        assert!(!all.truncated);

        let cut = found(
            &reads,
            VaultScope::All,
            &TextMatchRequest {
                limit: Some(2),
                ..text("kiwi")
            },
        );
        assert_eq!(found_paths(&cut), ["a/Five", "b/Two"]);
        assert_eq!((cut.total_notes, cut.total_occurrences), (3, 8));
        assert!(cut.truncated);

        assert_eq!(all, found(&reads, VaultScope::All, &text("kiwi")));
    }

    #[test]
    fn a_text_match_labels_frontmatter_and_path_matches_with_their_place() {
        let workspace = workspace(&[(
            "Notes",
            &[
                (
                    "Aliased.md",
                    "---\naliases: [Zebra crossing]\nowner: quokka\n---\n# Aliased\n\nbody",
                ),
                ("zebra-notes/Plan.md", "# Plan\n\nnothing here"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let response = found(&reads, VaultScope::All, &text("zebra"));
        assert_eq!(found_paths(&response), ["Aliased", "zebra-notes/Plan"]);
        let aliased = &response.notes[0];
        assert_eq!(
            aliased.places,
            TextMatchPlaces {
                body: 0,
                frontmatter: 1,
                path: 0
            }
        );
        assert_eq!(aliased.snippets[0].place, TextMatchPlace::Frontmatter);
        assert_eq!(aliased.snippets[0].line, Some(2));
        let plan = &response.notes[1];
        assert_eq!(plan.places.path, 1);
        assert_eq!(
            plan.snippets,
            [TextMatchSnippet {
                place: TextMatchPlace::Path,
                line: None,
                text: "zebra-notes/Plan.md".to_string(),
            }]
        );

        // The property value is frontmatter too, and the body's line numbers
        // count from the top of the file.
        let property = found(&reads, VaultScope::All, &text("quokka"));
        assert_eq!(property.notes[0].places.frontmatter, 1);
        let body = found(&reads, VaultScope::All, &text("body"));
        assert_eq!(body.notes[0].snippets[0].line, Some(7));
        assert_eq!(body.notes[0].snippets[0].place, TextMatchPlace::Body);
    }

    #[test]
    fn a_text_match_ignores_case_unless_asked_and_always_counts_accents() {
        let workspace = workspace(&[(
            "Notes",
            &[
                ("Upper.md", "The Résumé is ready"),
                ("Lower.md", "the resume is not"),
                // The decomposed form: `e` followed by a combining acute.
                ("Decomposed.md", "cafe\u{301} menu"),
                ("Composed.md", "caf\u{e9} list"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let paths = |request: &TextMatchRequest| {
            found(&reads, VaultScope::All, request)
                .notes
                .into_iter()
                .map(|note| note.relative_path)
                .collect::<Vec<_>>()
        };

        assert_eq!(paths(&text("résumé")), ["Upper"]);
        assert_eq!(paths(&text("resume")), ["Lower"]);
        let strict = TextMatchRequest {
            case_sensitive: true,
            ..text("résumé")
        };
        assert!(paths(&strict).is_empty());
        let strict = TextMatchRequest {
            case_sensitive: true,
            ..text("Résumé")
        };
        assert_eq!(paths(&strict), ["Upper"]);

        // Either form of the query finds both forms of the text, strict or not.
        for needle in ["caf\u{e9}", "cafe\u{301}"] {
            assert_eq!(
                paths(&text(needle)),
                ["Composed", "Decomposed"],
                "{needle:?}"
            );
            let strict = TextMatchRequest {
                case_sensitive: true,
                ..text(needle)
            };
            assert_eq!(paths(&strict), ["Composed", "Decomposed"], "{needle:?}");
        }
        assert!(paths(&text("cafe m")).is_empty());
    }

    #[test]
    fn a_text_match_covers_every_layer_unless_layers_are_named() {
        let workspace = workspace(&[(
            "Layered",
            &[
                ("sources/.hatchdoor-layer", "sources"),
                ("sources/Clipping.md", "needle in a clipping"),
                ("Home.md", "needle at home"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let layers = |names: &[&str]| TextMatchRequest {
            layers: names.iter().map(|name| name.to_string()).collect(),
            ..text("needle")
        };

        let everything = found(&reads, VaultScope::All, &text("needle"));
        assert_eq!(found_paths(&everything), ["Home", "sources/Clipping"]);
        assert_eq!(everything.notes[0].layer, None);
        assert_eq!(everything.notes[1].layer.as_deref(), Some("sources"));

        let sources = found(&reads, VaultScope::All, &layers(&["sources"]));
        assert_eq!(found_paths(&sources), ["sources/Clipping"]);
        let default = found(&reads, VaultScope::All, &layers(&["default"]));
        assert_eq!(found_paths(&default), ["Home"]);

        let error = reads
            .find_text(VaultScope::All, &layers(&["sources", "ghost"]))
            .expect_err("a layer no Vault declares is refused");
        assert_eq!(error.code, "invalid_layer_selection");

        // #109: a demo cannot reach a demoted Note by any selector.
        let demo = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        )
        .on_surface(BrowseSurface::DefaultOnly);
        for request in [text("needle"), layers(&["sources"]), layers(&["all"])] {
            assert_eq!(
                found_paths(&found(&demo, VaultScope::All, &request)),
                ["Home"]
            );
        }
    }

    #[test]
    fn a_text_match_narrows_by_folder_the_way_a_query_does() {
        let workspace = workspace(&[(
            "Notes",
            &[
                ("notes/A.md", "needle"),
                ("notes-archive/B.md", "needle"),
                ("Top.md", "needle"),
                // A root Note named after the folder is beside it, not in it.
                ("Notes.md", "needle"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let narrowed = found(
            &reads,
            VaultScope::All,
            &TextMatchRequest {
                path_prefix: Some("/Notes/".to_string()),
                ..text("needle")
            },
        );
        assert_eq!(found_paths(&narrowed), ["notes/A"]);
        assert_eq!(narrowed.total_notes, 1);
    }

    #[test]
    fn a_text_match_reads_the_file_on_disk_not_the_indexed_copy() {
        let workspace = workspace(&[(
            "Notes",
            &[("Edited.md", "before the edit"), ("Gone.md", "before too")],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let root = &workspace.vault_paths[0];
        std::fs::write(root.join("Edited.md"), "after the edit").expect("edit");
        std::fs::remove_file(root.join("Gone.md")).expect("delete");

        let response = found(&reads, VaultScope::All, &text("after the edit"));
        assert_eq!(found_paths(&response), ["Edited"]);

        // The deleted Note is reported, not passed off as a clean one.
        let response = found(&reads, VaultScope::All, &text("before"));
        assert!(response.notes.is_empty());
        assert_eq!(response.total_unread, 1);
        assert_eq!(
            response.unread,
            [TextMatchUnread {
                vault_id: workspace.vault_ids[0],
                slug: "gone".to_string(),
                relative_path: "Gone".to_string(),
                reason: TextMatchUnreadReason::Missing,
            }]
        );
    }

    #[test]
    fn a_text_match_reads_a_file_with_invalid_utf8() {
        let workspace = workspace(&[("Notes", &[("Binary.md", "placeholder")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        std::fs::write(
            workspace.vault_paths[0].join("Binary.md"),
            b"valid start \xff\xfe then needle here",
        )
        .expect("write bytes");

        let response = found(&reads, VaultScope::All, &text("needle"));
        assert_eq!(found_paths(&response), ["Binary"]);
        assert_eq!(response.total_unread, 0);
    }

    #[test]
    fn a_text_match_takes_every_character_literally() {
        let workspace = workspace(&[(
            "Notes",
            &[
                ("Literal.md", "see [[a.b]] and 2 * (3) and a\\d+"),
                ("Decoy.md", "see [[axb]] and 2  3 and a11"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        for needle in ["[[a.b]]", "*", "(", "a\\d+", "] and 2 * ("] {
            let response = found(&reads, VaultScope::All, &text(needle));
            assert_eq!(found_paths(&response), ["Literal"], "{needle:?}");
        }
    }

    #[test]
    fn a_text_match_shows_as_many_snippets_as_asked_for_and_trims_long_lines() {
        let long_line = format!("{}needle{}", "a".repeat(400), "b".repeat(400));
        let content =
            format!("needle one\nneedle two needle\nneedle three\nneedle four\n{long_line}");
        let workspace = workspace(&[("Notes", &[("Many.md", content.as_str())])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let with = |snippets: Option<usize>, needle: &str| {
            found(
                &reads,
                VaultScope::All,
                &TextMatchRequest {
                    snippets_per_note: snippets,
                    ..text(needle)
                },
            )
            .notes
            .remove(0)
        };

        let default = with(None, "needle");
        assert_eq!(default.occurrences, 6);
        // One snippet per matched line, so the second line's two matches
        // take one of the three.
        assert_eq!(
            default
                .snippets
                .iter()
                .map(|snippet| (snippet.line, snippet.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (Some(1), "needle one"),
                (Some(2), "needle two needle"),
                (Some(3), "needle three"),
            ]
        );

        let none = with(Some(0), "needle");
        assert_eq!(none.occurrences, 6);
        assert!(none.snippets.is_empty());
        assert_eq!(with(Some(1), "needle").snippets.len(), 1);
        assert_eq!(with(Some(9), "needle").snippets.len(), 3);

        let long = with(None, "aneedleb");
        let snippet = &long.snippets[0];
        assert_eq!(snippet.line, Some(5));
        assert!(snippet.text.contains("aneedleb"), "{}", snippet.text);
        assert!(snippet.text.starts_with('…') && snippet.text.ends_with('…'));
        assert!(snippet.text.chars().count() <= 202, "{}", snippet.text);
    }

    /// The list of Notes is the published one, so a Note too new for the
    /// index is absent, and the envelope says the Vault's part may be behind.
    #[test]
    fn a_text_match_reports_a_vault_whose_note_list_may_be_behind_as_stale() {
        let workspace = workspace(&[("Notes", &[("Old.md", "needle")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        std::fs::write(workspace.vault_paths[0].join("New.md"), "needle").expect("new note");
        workspace
            .cache
            .mark_vault_snapshot_stale(workspace.vault_ids[0])
            .expect("mark stale");

        let projection = reads
            .find_text(VaultScope::All, &text("needle"))
            .expect("text match");

        assert!(projection.partial);
        assert_eq!(
            projection.participants[0].state,
            VaultParticipantState::Stale
        );
        assert_eq!(found_paths(&projection.data), ["Old"]);
    }

    #[test]
    fn a_text_match_ignores_case_inside_a_longer_greek_word() {
        // A capital sigma lowercases differently at the end of a word, which
        // must not stop a string matching inside a longer one.
        let workspace = workspace(&[("Notes", &[("Greek.md", "ΦΟΣΦΟΡΟΣ και φως")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        assert_eq!(
            found(&reads, VaultScope::All, &text("ΦΟΣ")).total_occurrences,
            1
        );
        assert_eq!(
            found(&reads, VaultScope::All, &text("φοσφ")).total_occurrences,
            1
        );
    }

    #[test]
    fn a_text_match_counts_a_string_that_runs_from_the_frontmatter_into_the_body() {
        let workspace = workspace(&[(
            "Notes",
            &[("Spanning.md", "---\nstatus: done\n---\n# Spanning\n")],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let response = found(&reads, VaultScope::All, &text("done\n---\n# Spanning"));
        let note = &response.notes[0];
        assert_eq!(
            note.places,
            TextMatchPlaces {
                body: 0,
                frontmatter: 1,
                path: 0
            }
        );
        assert_eq!(note.snippets[0].line, Some(2));
        assert_eq!(note.snippets[0].text, "status: done");
    }

    #[test]
    fn a_text_match_snippet_holds_the_match_on_a_long_line_of_decomposed_text() {
        // 300 decomposed letters fold to 300 characters but are written as
        // 600, so the match's column as written is not its folded column.
        let line = format!("{}needle{}", "e\u{301}".repeat(300), "x".repeat(300));
        let workspace = workspace(&[("Notes", &[("Long.md", line.as_str())])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let response = found(&reads, VaultScope::All, &text("needle"));
        let snippet = &response.notes[0].snippets[0].text;
        assert!(snippet.contains("needle"), "{snippet}");
    }

    #[test]
    fn a_text_match_treats_blank_layer_names_as_no_layer_names() {
        let workspace = workspace(&[(
            "Layered",
            &[
                ("sources/.hatchdoor-layer", "sources"),
                ("sources/Clipping.md", "needle"),
                ("Home.md", "needle"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let response = found(
            &reads,
            VaultScope::All,
            &TextMatchRequest {
                layers: vec![String::new(), " ".to_string()],
                ..text("needle")
            },
        );
        assert_eq!(response.total_notes, 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_text_match_does_not_follow_a_link_that_replaced_an_indexed_folder() {
        let workspace = workspace(&[("Notes", &[("inside/Note.md", "harmless")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let root = &workspace.vault_paths[0];
        let outside = root.parent().expect("parent").join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("Note.md"), "secret outside the Vault").expect("outside note");
        std::fs::remove_dir_all(root.join("inside")).expect("remove folder");
        std::os::unix::fs::symlink(&outside, root.join("inside")).expect("link");

        let response = found(&reads, VaultScope::All, &text("secret"));
        assert!(response.notes.is_empty());
        assert_eq!(response.total_unread, 1);
        assert_eq!(response.unread[0].reason, TextMatchUnreadReason::Unreadable);
    }

    /// A FIFO never written to would block a plain `open` for ever (#636).
    #[cfg(unix)]
    #[test]
    fn a_text_match_reports_a_note_replaced_by_a_fifo_as_unread_without_blocking() {
        let workspace = workspace(&[("Notes", &[("Other.md", "zzz"), ("Kept.md", "zzz")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let path = workspace.vault_paths[0].join("Other.md");
        std::fs::remove_file(&path).expect("remove note");
        crate::vault::make_fifo(&path);

        let response = found(&reads, VaultScope::All, &text("zzz"));
        assert_eq!(found_paths(&response), ["Kept"]);
        assert_eq!(response.total_unread, 1);
        assert_eq!(response.unread[0].relative_path, "Other");
        assert_eq!(response.unread[0].reason, TextMatchUnreadReason::Unreadable);
    }

    #[test]
    fn a_text_match_reports_a_note_over_the_size_limit_as_unread() {
        let workspace = workspace(&[("Notes", &[("Big.md", "zzz"), ("Kept.md", "zzz")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(workspace.vault_paths[0].join("Big.md"))
            .expect("open note");
        file.set_len(200 * 1024 * 1024).expect("sparse note");

        let response = found(&reads, VaultScope::All, &text("zzz"));
        assert_eq!(found_paths(&response), ["Kept"]);
        assert_eq!(response.total_unread, 1);
        assert_eq!(response.unread[0].reason, TextMatchUnreadReason::Unreadable);
    }

    #[test]
    fn an_exact_read_refuses_a_note_over_the_size_limit() {
        let workspace = workspace(&[("Notes", &[("Big.md", "# Big")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault = workspace.vault_ids[0];
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(workspace.vault_paths[0].join("Big.md"))
            .expect("open note");
        file.set_len(200 * 1024 * 1024).expect("sparse note");

        let error = reads.exact_note(vault, "big").expect_err("too large");
        assert_eq!(error.public_code(), "note_too_large");
        assert!(!error.retryable);
        let Err(error) = reads.exact_note_for_download(vault, "big") else {
            panic!("a download read the note");
        };
        assert_eq!(error.public_code(), "note_too_large");
        let error = reads.note_outline(vault, "big").expect_err("too large");
        assert_eq!(error.public_code(), "note_too_large");
        let error = reads.note_attachments(vault, "big").expect_err("too large");
        assert_eq!(error.public_code(), "note_too_large");
    }

    /// Opening such a note answered a retryable `vault_read_unavailable`
    /// while the outline and frontmatter reads answered `note_unreadable`;
    /// retrying never helps, so every exact read now says the latter (#637).
    #[test]
    fn every_exact_read_refuses_a_note_that_is_not_utf8_the_same_way() {
        let workspace = workspace(&[("Notes", &[("Odd.md", "# Odd")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault = workspace.vault_ids[0];
        std::fs::write(
            workspace.vault_paths[0].join("Odd.md"),
            b"# Odd\n\nlone continuation byte \x80\n",
        )
        .expect("write bytes");

        let mut codes = Vec::new();
        let error = reads.exact_note(vault, "odd").expect_err("not UTF-8");
        codes.push((error.public_code().to_string(), error.retryable));
        let Err(error) = reads.exact_note_for_download(vault, "odd") else {
            panic!("a download read the note");
        };
        codes.push((error.public_code().to_string(), error.retryable));
        let error = reads.note_outline(vault, "odd").expect_err("not UTF-8");
        codes.push((error.public_code().to_string(), error.retryable));
        let error = reads
            .exact_note_frontmatter(vault, "odd")
            .expect_err("not UTF-8");
        codes.push((error.public_code().to_string(), error.retryable));
        let error = reads.note_attachments(vault, "odd").expect_err("not UTF-8");
        codes.push((error.public_code().to_string(), error.retryable));
        for (code, retryable) in codes {
            assert_eq!(code, "note_unreadable");
            assert!(!retryable);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_exact_read_of_a_note_replaced_by_a_fifo_finds_no_note_without_blocking() {
        let workspace = workspace(&[("Notes", &[("Odd.md", "# Odd")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault = workspace.vault_ids[0];
        let path = workspace.vault_paths[0].join("Odd.md");
        std::fs::remove_file(&path).expect("remove note");
        crate::vault::make_fifo(&path);

        // The catalogue an exact read builds skips what is not a regular
        // file, so the FIFO is no note at all; `read_bounded` refuses one
        // that appears between that walk and the read.
        assert!(reads.exact_note(vault, "odd").expect("read").is_none());
        assert!(reads.note_outline(vault, "odd").expect("read").is_none());
    }

    /// A note with an upper-case extension and one whose bytes are not UTF-8
    /// are listed, counted and matched like any other (#637).
    #[test]
    fn a_text_match_reads_odd_notes_the_index_lists() {
        let workspace = workspace(&[(
            "Notes",
            &[("Upper.MD", "upper unique-token"), ("Home.md", "home")],
        )]);
        let vault = workspace.vault_ids[0];
        let root = &workspace.vault_paths[0];
        std::fs::create_dir_all(root.join("encoding")).expect("folder");
        std::fs::write(
            root.join("encoding/invalid-utf8-bytes.md"),
            b"lone continuation byte \x80 here",
        )
        .expect("write bytes");
        workspace
            .cache
            .replace_vault_snapshot(
                vault,
                &VaultIndex::build(root).expect("index"),
                &StubEmbedder::new(384),
            )
            .expect("publish snapshot");
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let response = found(&reads, VaultScope::One(vault), &text("unique-token"));
        assert_eq!(found_paths(&response), ["Upper"]);
        assert_eq!(response.total_unread, 0);
        let response = found(
            &reads,
            VaultScope::One(vault),
            &text("lone continuation byte"),
        );
        assert_eq!(found_paths(&response), ["encoding/invalid-utf8-bytes"]);
        assert_eq!(response.total_unread, 0);

        let statistics = reads
            .statistics(VaultScope::One(vault))
            .expect("statistics")
            .data;
        assert_eq!(statistics[0].note_count, 3, "every file on disk is counted");
        let note = reads
            .exact_note(vault, "upper")
            .expect("read")
            .expect("Upper.MD is a note");
        assert_eq!(note.note.content, "upper unique-token");
    }

    #[test]
    fn a_text_match_refuses_an_empty_string_and_an_empty_folder() {
        let workspace = workspace(&[("Notes", &[("Home.md", "home")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        for request in [
            text(""),
            TextMatchRequest {
                path_prefix: Some(" / ".to_string()),
                ..text("home")
            },
        ] {
            let error = reads
                .find_text(VaultScope::One(workspace.vault_ids[0]), &request)
                .expect_err("refused");
            assert_eq!(error.code, "invalid_text_match");
            assert!(!error.retryable);
        }
        // Whitespace is a string like any other.
        assert_eq!(
            found(&reads, VaultScope::All, &text(" ")).total_notes,
            0,
            "a one-word note holds no space"
        );
    }

    // -----------------------------------------------------------------------
    // Selecting Notes by tag, path and frontmatter property (#274)
    // -----------------------------------------------------------------------

    /// The Vault #19's four queries were written against: two device notes, a
    /// hobby note, a reference clipping, and one Note with no frontmatter at
    /// all, so "the property is absent" has something to select.
    const PROPERTY_VAULT: &[(&str, &str)] = &[
        (
            "hobbies/Selfhosting.md",
            "---\ntags: [space/hobby/selfhosting]\nstatus: active\n---\n# Selfhosting",
        ),
        (
            "devices/Router.md",
            "---\ntags: [type/device-note, space/hobby/selfhosting/network, action/review]\nfor: [reference, archive]\nreview-date: 2026-08-01\nport-count: 8\n---\n# Router",
        ),
        (
            "devices/Switch.md",
            "---\ntags: [type/device-note, action/review]\nreview-date: 2026-12-01\nport-count: 24.0\nstatus: \"\"\n---\n# Switch",
        ),
        (
            "devices-archive/Hub.md",
            "---\ntags: [type/device-note]\nstatus: retired\n---\n# Hub",
        ),
        (
            "inbox/Clip.md",
            "---\ntags: [for/reference]\naliases: [Clipping]\nstatus:\n---\n# Clip",
        ),
        ("inbox/Plain.md", "# Plain\n\nno frontmatter at all"),
    ];

    fn tag_condition(tag: &str) -> NoteQueryCondition {
        NoteQueryCondition::Tag {
            tag: tag.to_string(),
        }
    }

    fn property_condition(
        name: &str,
        operator: PropertyOperator,
        value: Option<serde_json::Value>,
    ) -> NoteQueryCondition {
        NoteQueryCondition::Property {
            name: name.to_string(),
            operator,
            value,
        }
    }

    fn query(conditions: Vec<NoteQueryCondition>) -> NoteQuery {
        NoteQuery {
            conditions,
            properties: Vec::new(),
            limit: None,
        }
    }

    /// The selected Notes' paths, which are also their identity in every
    /// assertion below: the fixture gives each Note a distinct path.
    fn selected(reads: &VaultReadCore<'_>, scope: VaultScope, request: &NoteQuery) -> Vec<String> {
        reads
            .query_notes(scope, request)
            .expect("query")
            .data
            .notes
            .into_iter()
            .map(|note| note.relative_path)
            .collect()
    }

    #[test]
    fn every_query_named_in_issue_19_answers_against_a_fixture_vault() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let scope = VaultScope::One(workspace.vault_ids[0]);

        // "Find all notes tagged space/hobby/selfhosting" — including the Note
        // that only carries a tag nested under it.
        assert_eq!(
            selected(
                &reads,
                scope,
                &query(vec![tag_condition("space/hobby/selfhosting")])
            ),
            vec!["devices/Router", "hobbies/Selfhosting"]
        );

        // "List all type/device-note notes".
        assert_eq!(
            selected(
                &reads,
                scope,
                &query(vec![tag_condition("type/device-note")])
            ),
            vec!["devices-archive/Hub", "devices/Router", "devices/Switch"]
        );

        // "Show notes with action/review and review-date before today".
        assert_eq!(
            selected(
                &reads,
                scope,
                &query(vec![
                    tag_condition("action/review"),
                    property_condition(
                        "review-date",
                        PropertyOperator::Lt,
                        Some(serde_json::json!("2026-09-06")),
                    ),
                ]),
            ),
            vec!["devices/Router"]
        );

        // "Search only within notes where for/reference is present".
        assert_eq!(
            selected(&reads, scope, &query(vec![tag_condition("for/reference")])),
            vec!["inbox/Clip"]
        );
    }

    #[test]
    fn a_path_prefix_selects_a_folder_and_never_its_namesake() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let scope = VaultScope::One(workspace.vault_ids[0]);

        assert_eq!(
            selected(
                &reads,
                scope,
                &query(vec![NoteQueryCondition::PathPrefix {
                    prefix: "devices".to_string(),
                }]),
            ),
            vec!["devices/Router", "devices/Switch"]
        );
        // Case and surrounding slashes are noise, but `devices-archive` is a
        // different folder and stays out.
        assert_eq!(
            selected(
                &reads,
                scope,
                &query(vec![NoteQueryCondition::PathPrefix {
                    prefix: "/DEVICES/".to_string(),
                }]),
            ),
            vec!["devices/Router", "devices/Switch"]
        );
    }

    #[test]
    fn property_conditions_cover_equality_ordering_existence_and_emptiness() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let scope = VaultScope::One(workspace.vault_ids[0]);
        let select = |condition| selected(&reads, scope, &query(vec![condition]));

        assert_eq!(
            select(property_condition(
                "status",
                PropertyOperator::Eq,
                Some(serde_json::json!("active")),
            )),
            vec!["hobbies/Selfhosting"]
        );
        // A multi-value property is equal to a value the list contains.
        assert_eq!(
            select(property_condition(
                "for",
                PropertyOperator::Eq,
                Some(serde_json::json!("reference")),
            )),
            vec!["devices/Router"]
        );
        // 24.0 and 24 are the same number however the author spelled it.
        assert_eq!(
            select(property_condition(
                "port-count",
                PropertyOperator::Gte,
                Some(serde_json::json!(24)),
            )),
            vec!["devices/Switch"]
        );
        assert_eq!(
            select(property_condition(
                "review-date",
                PropertyOperator::Exists,
                None
            )),
            vec!["devices/Router", "devices/Switch"]
        );
        // Blank and bare `status:` are empty; `retired` and `active` are not.
        assert_eq!(
            select(property_condition("status", PropertyOperator::Empty, None)),
            vec!["devices/Switch", "inbox/Clip"]
        );
        assert_eq!(
            select(property_condition(
                "status",
                PropertyOperator::NotEmpty,
                None
            )),
            vec!["devices-archive/Hub", "hobbies/Selfhosting"]
        );
        // Only `missing` selects a Note that never mentions the property, and
        // it selects every such Note including the one with no frontmatter.
        assert_eq!(
            select(property_condition(
                "status",
                PropertyOperator::Missing,
                None
            )),
            vec!["devices/Router", "inbox/Plain"]
        );
        assert_eq!(
            select(property_condition(
                "status",
                PropertyOperator::Ne,
                Some(serde_json::json!("active")),
            )),
            vec!["devices-archive/Hub", "devices/Switch", "inbox/Clip"]
        );
    }

    #[test]
    fn a_query_projects_only_the_properties_it_asked_for() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let scope = VaultScope::One(workspace.vault_ids[0]);

        let rows = reads
            .query_notes(
                scope,
                &NoteQuery {
                    conditions: vec![tag_condition("for/reference")],
                    properties: vec![
                        "status".to_string(),
                        "review-date".to_string(),
                        "tags".to_string(),
                        "aliases".to_string(),
                    ],
                    limit: None,
                },
            )
            .expect("query")
            .data
            .notes;

        assert_eq!(rows.len(), 1);
        let projected = &rows[0].properties;
        // `status:` is present and null, so it is projected as null; the
        // property this Note does not carry is simply absent, so the two stay
        // distinguishable.
        assert_eq!(projected.get("status"), Some(&serde_json::Value::Null));
        assert!(!projected.contains_key("review-date"));
        // The parser lifts tags and aliases out of the property map, so both
        // are projected from their parsed lists rather than silently missing.
        assert_eq!(
            projected.get("tags"),
            Some(&serde_json::json!(["for/reference"]))
        );
        assert_eq!(
            projected.get("aliases"),
            Some(&serde_json::json!(["Clipping"]))
        );
    }

    #[test]
    fn an_all_scope_query_is_vault_qualified_stably_ordered_and_reports_truncation() {
        let workspace = workspace(&[
            (
                "First",
                &[("shared/Note.md", "---\ntags: [topic]\n---\n# A")],
            ),
            (
                "Second",
                &[
                    ("shared/Note.md", "---\ntags: [topic]\n---\n# B"),
                    ("zeta/Later.md", "---\ntags: [topic]\n---\n# C"),
                ],
            ),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let request = query(vec![tag_condition("topic")]);

        let projection = reads
            .query_notes(VaultScope::All, &request)
            .expect("all-scope query");
        assert!(!projection.partial);
        assert_eq!(projection.participants.len(), 2);
        assert!(!projection.data.truncated);

        // Equal paths in different Vaults are separate rows, each carrying its
        // own Vault, ordered by path then Vault. Two identical calls agree.
        let rows: Vec<(String, VaultId)> = projection
            .data
            .notes
            .iter()
            .map(|note| (note.relative_path.clone(), note.vault_id))
            .collect();
        let mut expected = [
            ("shared/Note".to_string(), workspace.vault_ids[0]),
            ("shared/Note".to_string(), workspace.vault_ids[1]),
        ];
        expected.sort_by_key(|entry| entry.1);
        assert_eq!(&rows[..2], &expected[..]);
        assert_eq!(rows[2].0, "zeta/Later");
        assert_eq!(
            reads
                .query_notes(VaultScope::All, &request)
                .expect("repeat")
                .data
                .notes,
            projection.data.notes
        );

        // The limit is applied once across the collection, after ordering, and
        // says so rather than letting a full page read as a complete answer.
        let capped = reads
            .query_notes(
                VaultScope::All,
                &NoteQuery {
                    limit: Some(2),
                    ..request.clone()
                },
            )
            .expect("capped query");
        assert!(capped.data.truncated);
        assert_eq!(capped.data.notes.len(), 2);
        assert_eq!(
            capped.data.notes,
            projection.data.notes[..2].to_vec(),
            "a limit keeps the first rows of the same order"
        );
    }

    #[test]
    fn one_unavailable_vault_leaves_the_rest_answering_inside_the_shared_envelope() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "---\ntags: [topic]\n---\n# Home")]),
            ("Second", &[("Home.md", "---\ntags: [topic]\n---\n# Home")]),
        ]);
        let second = workspace.vault_ids[1];
        workspace
            .cache
            .disconnect_vault_snapshot(second)
            .expect("remove second snapshot");
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let projection = reads
            .query_notes(VaultScope::All, &query(vec![tag_condition("topic")]))
            .expect("partial aggregate");
        assert!(projection.partial);
        assert_eq!(projection.data.notes.len(), 1);
        assert_eq!(projection.data.notes[0].vault_id, workspace.vault_ids[0]);
        assert!(projection.participants.iter().any(|participant| {
            participant.vault_id == second
                && participant.state == VaultParticipantState::Unavailable
        }));

        // Asked for that one Vault alone, the same non-participation is the
        // failure itself rather than an empty selection.
        let refused = reads
            .query_notes(
                VaultScope::One(second),
                &query(vec![tag_condition("topic")]),
            )
            .expect_err("unavailable Vault");
        assert_eq!(refused.code, "vault_unavailable");
    }

    #[test]
    fn a_vault_with_no_vectors_answers_a_query_in_full() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let vault_id = workspace.vault_ids[0];
        // Drop the searchable generation, then republish structure only — the
        // state a Vault sits in between the two passes of an Index turn.
        workspace
            .cache
            .disconnect_vault_snapshot(vault_id)
            .expect("remove snapshot");
        let index = VaultIndex::build(&workspace.vault_paths[0]).expect("index");
        let published = workspace
            .cache
            .publish_vault_structure_snapshot(vault_id, &index, &StubEmbedder::new(384), true)
            .expect("structure-only publish");
        assert!(published, "the structure pass must have run");

        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let projection = reads
            .query_notes(
                VaultScope::One(vault_id),
                &query(vec![tag_condition("type/device-note")]),
            )
            .expect("vectorless query");
        // No embedding is involved, so the Vault is a full, fresh participant
        // rather than a degraded one.
        assert!(!projection.partial);
        assert_eq!(
            projection.participants[0].state,
            VaultParticipantState::Fresh
        );
        assert_eq!(projection.data.notes.len(), 3);
    }

    #[test]
    fn a_malformed_query_is_refused_before_any_vault_is_resolved() {
        let workspace = workspace(&[("Reference", PROPERTY_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let missing_vault = VaultId::generate().expect("generate Vault id");

        // The same refusal at every scope, including a Vault that does not
        // exist: compiling the query happens first, so a caller debugging a
        // malformed query is not sent chasing a Vault error instead.
        for scope in [
            VaultScope::All,
            VaultScope::One(workspace.vault_ids[0]),
            VaultScope::One(missing_vault),
        ] {
            let error = reads
                .query_notes(scope, &query(Vec::new()))
                .expect_err("refused");
            assert_eq!(error.code, "invalid_query");
            assert_eq!(error.vault_id, None);
            assert!(!error.retryable);
        }
    }

    #[test]
    fn vault_scope_serializes_as_the_flat_scalar_the_wire_contract_documents() {
        let vault_id = VaultId::generate().expect("generate Vault id");
        assert_eq!(
            serde_json::to_string(&VaultScope::One(vault_id)).expect("serialize one"),
            format!("\"{vault_id}\"")
        );
        assert_eq!(
            serde_json::to_string(&VaultScope::All).expect("serialize all"),
            "\"all\""
        );
    }

    #[test]
    fn all_scope_keeps_equal_slugs_grouped_by_vault() {
        let workspace = workspace(&[
            (
                "First",
                &[
                    ("Home.md", "# Home\n\nfirst\n\n[[Shared]]"),
                    ("Shared.md", "# Shared"),
                ],
            ),
            (
                "Second",
                &[
                    ("Home.md", "# Home\n\nsecond\n\n[[Shared]]"),
                    ("Shared.md", "# Shared"),
                ],
            ),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let trees = reads
            .trees(VaultScope::All, TreeScope::default())
            .expect("trees");
        assert_eq!(trees.data.len(), 2);
        // Equal slugs stay in separate, Vault-qualified trees rather than
        // colliding in one list. Since #192 the qualification lives on the
        // tree, not repeated on every Note inside it.
        assert_eq!(
            trees
                .data
                .iter()
                .map(|tree| tree.vault_id)
                .collect::<BTreeSet<_>>(),
            workspace.vault_ids.iter().copied().collect::<BTreeSet<_>>()
        );
        assert!(trees.data.iter().all(|tree| {
            tree.tree
                .notes
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>()
                == ["home", "shared"]
        }));

        let statistics = reads.statistics(VaultScope::All).expect("statistics");
        assert_eq!(statistics.data.len(), 2);
        assert!(statistics.data.iter().all(|stats| stats.note_count == 2));

        let graphs = reads.graphs(VaultScope::All).expect("graphs");
        assert_eq!(graphs.data.len(), 2);
        assert!(graphs.data.iter().all(|graph| {
            graph
                .edges
                .iter()
                .all(|edge| edge.vault_id == graph.vault_id)
        }));
        assert_eq!(
            graphs
                .data
                .iter()
                .map(|graph| graph.edges.len())
                .sum::<usize>(),
            2
        );

        let recent = reads
            .recently_modified(VaultScope::All, 10)
            .expect("recent");
        assert_eq!(recent.data.len(), 4);
        assert!(
            recent
                .data
                .iter()
                .any(|note| note.vault_id == workspace.vault_ids[0] && note.slug == "home")
        );
        assert!(
            recent
                .data
                .iter()
                .any(|note| note.vault_id == workspace.vault_ids[1] && note.slug == "home")
        );
    }

    #[test]
    fn zero_enabled_vaults_is_a_complete_empty_projection() {
        let workspace = workspace(&[]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let projection = reads
            .trees(VaultScope::All, TreeScope::default())
            .expect("zero Vault projection");
        assert!(projection.data.is_empty());
        assert!(projection.participants.is_empty());
        assert!(!projection.partial);
    }

    #[test]
    fn one_vault_stale_snapshot_is_explicit_but_missing_snapshot_is_unavailable() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "# Home\n\nfirst")]),
            ("Second", &[("Home.md", "# Home\n\nsecond")]),
        ]);
        let first = workspace.vault_ids[0];
        let second = workspace.vault_ids[1];
        let pending = VaultIndex::build(&workspace.vault_paths[0]).expect("pending index");
        std::fs::remove_file(workspace.vault_paths[0].join("Home.md"))
            .expect("break pending index");
        let failed =
            workspace
                .cache
                .replace_vault_snapshot(first, &pending, &StubEmbedder::new(384));
        assert!(
            failed.is_err(),
            "failed reindex must keep the prior snapshot stale"
        );
        workspace
            .cache
            .disconnect_vault_snapshot(second)
            .expect("remove second snapshot");

        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let stale = reads
            .trees(VaultScope::One(first), TreeScope::default())
            .expect("stale projection");
        assert!(stale.partial);
        assert_eq!(stale.participants[0].state, VaultParticipantState::Stale);
        assert_eq!(stale.data[0].tree.notes[0].slug, "home");

        let aggregate = reads
            .trees(VaultScope::All, TreeScope::default())
            .expect("partial aggregate");
        assert!(aggregate.partial);
        assert_eq!(aggregate.data.len(), 1);
        assert_eq!(aggregate.participants.len(), 2);
        assert!(
            aggregate
                .participants
                .iter()
                .any(|participant| participant.vault_id == second
                    && participant.state == VaultParticipantState::Unavailable)
        );

        let unavailable = reads
            .trees(VaultScope::One(second), TreeScope::default())
            .expect_err("missing snapshot");
        assert_eq!(unavailable.code, "vault_unavailable");
        assert_eq!(unavailable.vault_id, Some(second));
    }

    #[test]
    fn exact_note_reads_stay_within_the_requested_vault() {
        let workspace = workspace(&[
            (
                "First",
                &[
                    ("Home.md", "# Home\n\nfirst\n\n[[Shared]]"),
                    ("Shared.md", "# Shared"),
                ],
            ),
            (
                "Second",
                &[
                    ("Home.md", "# Home\n\nsecond\n\n[[Shared]]"),
                    ("Shared.md", "# Shared"),
                ],
            ),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];
        let second = workspace.vault_ids[1];

        let first_note = reads
            .exact_note(first, "home")
            .expect("first read")
            .expect("home");
        let second_note = reads
            .exact_note(second, "home")
            .expect("second read")
            .expect("home");
        assert_eq!(first_note.vault_id, first);
        assert_eq!(second_note.vault_id, second);
        assert!(first_note.note.content.contains("first"));
        assert!(second_note.note.content.contains("second"));

        let links = reads
            .exact_note_links(first, "home")
            .expect("links")
            .expect("home links");
        assert!(links.outgoing.iter().all(|link| link.vault_id == first));
        let resolved = reads
            .resolve_wikilink(second, "Shared")
            .expect("resolve")
            .expect("shared");
        assert_eq!(resolved.vault_id, second);
    }

    #[test]
    fn resolve_batch_resolves_asset_targets_by_name_alongside_note_targets() {
        let workspace = workspace(&[(
            "First",
            &[
                ("97_Notes/Some note.md", "![[Some document.pdf]] [[Shared]]"),
                ("Shared.md", "# Shared"),
                ("98_Attachments/Some document.pdf", "pdf"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];

        let (notes, assets, _) = reads
            .resolve_batch(
                first,
                &["Shared".to_string()],
                &["Some document.pdf".to_string(), "Absent.png".to_string()],
                &[],
                "97_Notes",
            )
            .expect("resolve batch");

        assert_eq!(notes[0].as_ref().expect("shared resolved").slug, "shared");
        assert_eq!(
            assets[0].as_deref(),
            Some("98_Attachments/Some document.pdf")
        );
        assert_eq!(assets[1], None);
    }

    #[test]
    fn resolve_wikilinks_batch_resolves_every_target_and_matches_the_single_call() {
        let workspace = workspace(&[(
            "First",
            &[
                ("Home.md", "# Home\n\n[[Shared]]"),
                ("Shared.md", "# Shared"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];

        let targets = vec!["Shared".to_string(), "Missing".to_string()];
        let batch = reads
            .resolve_wikilinks(first, &targets)
            .expect("batch resolve");
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].as_ref().expect("shared resolved").slug, "shared");
        assert!(batch[1].is_none());

        let single = reads
            .resolve_wikilink(first, "Shared")
            .expect("single resolve")
            .expect("shared");
        assert_eq!(batch[0].as_ref().unwrap().slug, single.slug);
    }

    #[test]
    fn vault_directory_resolves_the_enabled_vaults_own_path_and_gates_like_exact_reads() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "# Home")]),
            ("Second", &[("Home.md", "# Home")]),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];

        let directory = reads.vault_directory(first).expect("first Vault directory");
        assert_eq!(
            std::fs::canonicalize(&directory).expect("canonical directory"),
            std::fs::canonicalize(&workspace.vault_paths[0]).expect("canonical vault root")
        );

        let missing_id = crate::vault_registry::VaultId::generate().expect("generate Vault id");
        let missing = reads
            .vault_directory(missing_id)
            .expect_err("unknown Vault id");
        assert_eq!(missing.code, "vault_not_found");
    }

    #[test]
    fn vault_directory_reports_a_retryable_error_when_the_local_directory_is_missing() {
        // A managed-Git Vault can be enabled and accepting operations before
        // its checkout has materialized on disk; the directory check must
        // report the same retryable code an exact-note read's index build
        // would, not an unrelated non-retryable filesystem error surfaced
        // later by a caller that only checked existence indirectly.
        let workspace = workspace(&[("First", &[("Home.md", "# Home")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];
        std::fs::remove_dir_all(&workspace.vault_paths[0]).expect("remove vault directory");

        let error = reads
            .vault_directory(first)
            .expect_err("missing local directory");
        assert_eq!(error.code, "vault_read_unavailable");
        assert!(error.retryable);
    }

    #[test]
    fn exact_note_for_download_returns_the_note_and_directory_from_one_control_block_fetch() {
        let workspace = workspace(&[("First", &[("Home.md", "# Home\n\nfirst")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];

        let NoteDownload {
            note, vault_root, ..
        } = reads
            .exact_note_for_download(first, "home")
            .expect("lookup")
            .expect("home found");
        assert_eq!(note.vault_id, first);
        assert!(note.note.content.contains("first"));
        assert_eq!(
            std::fs::canonicalize(&vault_root).expect("canonical directory"),
            std::fs::canonicalize(&workspace.vault_paths[0]).expect("canonical vault root")
        );

        let missing = reads
            .exact_note_for_download(first, "does-not-exist")
            .expect("lookup succeeds");
        assert!(missing.is_none());
    }

    #[test]
    fn an_exact_note_read_carries_the_frontmatter_the_frontmatter_read_reports() {
        let broken = "---\ntags: [unclosed\n---\n# Broken\n";
        let workspace = workspace(&[(
            "First",
            &[
                (
                    "Tagged.md",
                    "---\ntags: [Project/Active, status/on-track]\naliases: [Base]\ndue: 2026-09-01\n---\n# Tagged\n\n#inline",
                ),
                ("Plain.md", "# Plain"),
                ("Broken.md", broken),
                ("Scalar.md", "---\njust a string\n---\n# Scalar"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];
        let metadata = |slug: &str| {
            reads
                .exact_note(first, slug)
                .expect("note read")
                .expect("note")
                .note
                .metadata
        };

        let tagged = metadata("tagged").expect("frontmatter that parses");
        assert_eq!(tagged.tags, ["project/active", "status/on-track"]);
        assert_eq!(tagged.aliases, ["Base"]);
        assert_eq!(tagged.properties, serde_json::json!({"due": "2026-09-01"}));
        let frontmatter = reads
            .exact_note_frontmatter(first, "tagged")
            .expect("frontmatter read")
            .expect("tagged")
            .metadata;
        assert_eq!(tagged.tags, frontmatter.tags);
        assert_eq!(tagged.aliases, frontmatter.aliases);
        assert_eq!(
            tagged.properties,
            serde_json::Value::Object(frontmatter.properties)
        );

        let plain = metadata("plain").expect("no frontmatter is not a parse failure");
        assert!(plain.tags.is_empty());
        assert!(plain.aliases.is_empty());
        assert_eq!(plain.properties, serde_json::json!({}));

        // Bad frontmatter never fails the read: reading the note is how an
        // agent repairs it. `None` says "could not parse", not "no tags".
        let note = reads
            .exact_note(first, "broken")
            .expect("note read")
            .expect("broken")
            .note;
        assert_eq!(note.metadata, None);
        assert_eq!(note.content, broken);
        assert_eq!(note.content_hash, crate::cache::parse::content_hash(broken));
        assert_eq!(
            metadata("scalar"),
            None,
            "frontmatter that is not a mapping"
        );
        assert_eq!(
            reads
                .exact_note_frontmatter(first, "broken")
                .expect_err("the frontmatter read still refuses")
                .code,
            "invalid_frontmatter"
        );
    }

    /// Reading one Note must not read every other one (#361). The counter is
    /// on the full build itself, so a read that went back to scanning the
    /// Vault's content fails here however it got there.
    #[test]
    fn single_note_reads_never_read_the_content_of_other_notes() {
        use std::os::unix::fs::PermissionsExt;

        let workspace = workspace(&[(
            "First",
            &[
                (
                    "Home.md",
                    "---\ntags: [alpha]\n---\n# Home\n\n[[Other]] ![[pic.png]]",
                ),
                ("Other.md", "# Other"),
                ("pic.png", "png"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];
        let other = workspace.vault_paths[0].join("Other.md");
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o000))
            .expect("make the unrelated note unreadable");

        let note = reads.exact_note(first, "home").expect("note read");
        let frontmatter = reads
            .exact_note_frontmatter(first, "home")
            .expect("frontmatter read");
        let resolved = reads.resolve_wikilink(first, "Other").expect("resolve");
        let (notes, assets, _) = reads
            .resolve_batch(
                first,
                &["Other".to_string()],
                &["pic.png".to_string()],
                &[],
                "",
            )
            .expect("resolve batch");
        let attachments = reads.note_attachments(first, "home").expect("attachments");
        let download = reads
            .exact_note_for_download(first, "home")
            .expect("download");
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o644))
            .expect("restore the unrelated note");

        assert!(note.expect("home").note.content.contains("[[Other]]"));
        assert_eq!(frontmatter.expect("home").metadata.tags, ["alpha"]);
        assert_eq!(resolved.expect("other").slug, "other");
        assert_eq!(notes[0].as_ref().expect("other").slug, "other");
        assert_eq!(assets[0].as_deref(), Some("pic.png"));
        assert!(attachments.is_some());
        assert!(download.is_some());
        let control = reads.control_block(first).expect("control block");
        assert_eq!(
            control.full_index_builds(),
            0,
            "no single-note read may build the link graph"
        );

        reads
            .exact_note_links(first, "home")
            .expect("links")
            .expect("home links");
        assert_eq!(
            control.full_index_builds(),
            1,
            "a links read needs the graph"
        );
    }

    /// No note content is cached: what an outside process wrote a moment ago
    /// is what the next read returns, hash included.
    #[test]
    fn a_note_read_returns_what_an_outside_process_just_wrote() {
        let workspace = workspace(&[("First", &[("Home.md", "# Home\n\nbefore")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];
        let before = reads
            .exact_note(first, "home")
            .expect("first read")
            .expect("home");

        std::fs::write(workspace.vault_paths[0].join("Home.md"), "# Home\n\nafter")
            .expect("outside write");
        let after = reads
            .exact_note(first, "home")
            .expect("second read")
            .expect("home");

        assert!(after.note.content.ends_with("after"));
        assert_eq!(
            after.note.content_hash,
            crate::cache::parse::content_hash("# Home\n\nafter")
        );
        assert_ne!(after.note.content_hash, before.note.content_hash);
    }

    #[test]
    fn statistics_detail_computes_the_rich_report_from_one_vaults_snapshot() {
        let workspace = workspace(&[(
            "First",
            &[
                (
                    "Home.md",
                    "---\ntags: [alpha]\n---\n# Home\n\nfirst second third\n\n[[Second]]",
                ),
                (
                    "Second.md",
                    "---\ntags: [alpha, beta]\n---\n# Second\n\nfourth fifth",
                ),
                ("Folder/Orphan.md", "# Orphan\n\nlonely"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let first = workspace.vault_ids[0];

        let result = reads
            .statistics_detail(first)
            .expect("statistics detail succeeds");
        assert_eq!(result.vault_id, first);
        let stats = result.stats;

        assert_eq!(stats.note_count, 3);
        assert_eq!(stats.tag_count, 2);
        assert_eq!(stats.link_count, 1);
        assert_eq!(stats.total_outgoing_links, 1);
        assert_eq!(stats.total_backlinks, 1);
        assert_eq!(
            stats
                .top_tags
                .iter()
                .map(|tag| (tag.tag.as_str(), tag.note_count))
                .collect::<Vec<_>>(),
            vec![("alpha", 2), ("beta", 1)]
        );
        assert_eq!(
            stats
                .most_linked
                .iter()
                .map(|note| (note.slug.as_str(), note.backlink_count))
                .collect::<Vec<_>>(),
            vec![("second", 1)]
        );
        assert_eq!(
            stats
                .orphan_notes
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["orphan"]
        );
        assert_eq!(
            stats
                .no_tag_notes
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["orphan"]
        );
        let folder_counts: BTreeMap<&str, i64> = stats
            .notes_per_folder
            .iter()
            .map(|folder| (folder.folder.as_str(), folder.note_count))
            .collect();
        assert_eq!(folder_counts.get(""), Some(&2));
        assert_eq!(folder_counts.get("Folder"), Some(&1));
    }

    /// Word and image counts are the one thing in the whole read surface that
    /// looks at Markdown text rather than structure, and bodies reach the
    /// report through their own read now that the published snapshot carries
    /// structure alone. Counting from an empty body would silently report
    /// zeroes rather than fail, so assert the numbers themselves.
    #[test]
    fn statistics_detail_counts_words_and_images_from_the_published_bodies() {
        let workspace = workspace(&[(
            "First",
            &[
                (
                    "Long.md",
                    "---\ntags: [alpha]\n---\none two three four five\n\n![](a.png)\n",
                ),
                ("Short.md", "one two\n\n![](b.png)\n![](c.png)\n"),
            ],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let stats = reads
            .statistics_detail(workspace.vault_ids[0])
            .expect("statistics detail succeeds")
            .stats;

        // "one two three four five" plus its image, and "one two" plus two.
        assert_eq!(stats.word_count, 5 + 1 + 2 + 2);
        assert_eq!(stats.image_count, 3);
        assert_eq!(
            stats
                .longest_notes
                .iter()
                .map(|note| (note.slug.as_str(), note.word_count))
                .collect::<Vec<_>>(),
            vec![("long", 6), ("short", 4)]
        );
    }

    /// The report's activity window is generated from the calendar, not
    /// harvested from the Vault, so a freshly written Vault reports six
    /// ascending months ending at the current UTC one with every Note in that
    /// last bucket (#298).
    #[test]
    fn statistics_detail_reports_six_ascending_calendar_months_of_activity() {
        let workspace = workspace(&[(
            "First",
            &[("Home.md", "# Home\n"), ("Second.md", "# Second\n")],
        )]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        // The report reads the clock itself, so bracket the call rather than
        // comparing against a second reading that a month rollover could have
        // moved past.
        let before = chrono::Utc::now().format("%Y-%m").to_string();
        let stats = reads
            .statistics_detail(workspace.vault_ids[0])
            .expect("statistics detail succeeds");
        let after = chrono::Utc::now().format("%Y-%m").to_string();
        let stats = stats.stats;

        let window: Vec<(&str, i64)> = stats
            .activity_by_month
            .iter()
            .map(|entry| (entry.month.as_str(), entry.created_count))
            .collect();
        assert_eq!(window.len(), 6);
        let mut ascending: Vec<&str> = window.iter().map(|(month, _)| *month).collect();
        ascending.sort_unstable();
        assert_eq!(
            ascending,
            window.iter().map(|(month, _)| *month).collect::<Vec<_>>(),
            "the chart reads left to right as time"
        );
        let last = window.last().expect("six entries").0;
        assert!(
            last == before || last == after,
            "the window ends at the current month, got {last}"
        );
        // Both Notes were written moments ago, so they all land in that month
        // and the five earlier columns are honest zeroes.
        assert_eq!(window.last().expect("six entries").1, 2);
        assert_eq!(window.iter().map(|(_, count)| count).sum::<i64>(), 2);
    }

    /// A Git-backed Vault charts its notes by the commit that first added
    /// them, through a rename into the Vault's subdirectory, while a stated
    /// `created` date still wins and an uncommitted note is dated by its file
    /// (#300, ADR-29).
    #[test]
    fn statistics_detail_charts_a_git_vault_by_first_commit() {
        let directory = tempfile::tempdir().expect("tempdir");
        let root = directory.path().join("repository");
        std::fs::create_dir_all(&root).expect("repository directory");
        let root = std::fs::canonicalize(&root).expect("canonical repository");
        let repository = git2::Repository::init(&root).expect("init");

        let now = chrono::Utc::now();
        let started = now - chrono::Duration::days(95);
        let stated = (now - chrono::Duration::days(40)).date_naive();
        let commit = |when: chrono::DateTime<chrono::Utc>| {
            let mut index = repository.index().expect("index");
            index
                .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
                .expect("add");
            index.update_all(["*"], None).expect("stage removals");
            index.write().expect("write index");
            let tree = repository
                .find_tree(index.write_tree().expect("tree"))
                .expect("find tree");
            let signature =
                git2::Signature::new("A", "a@example.com", &git2::Time::new(when.timestamp(), 0))
                    .expect("signature");
            let parent = repository
                .head()
                .ok()
                .and_then(|head| head.peel_to_commit().ok());
            let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
            repository
                .commit(
                    Some("HEAD"),
                    &signature,
                    &signature,
                    "change",
                    &tree,
                    &parents,
                )
                .expect("commit");
        };

        write_files(
            &root,
            &[(
                "inbox/Idea.md",
                "# Idea\n\nA thought worth keeping, written down in full.\n",
            )],
        );
        commit(started);
        std::fs::create_dir_all(root.join("vault")).expect("vault directory");
        std::fs::rename(root.join("inbox/Idea.md"), root.join("vault/Idea.md")).expect("move");
        write_files(
            &root,
            &[(
                "vault/Stated.md",
                &format!("---\ncreated: {stated}\n---\n# Stated\n"),
            )],
        );
        commit(now);
        write_files(&root, &[("vault/Draft.md", "# Draft\n")]);

        let store = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let snapshot = store
            .add(
                0,
                NewVaultDefinition {
                    name: "Git".to_string(),
                    enabled: true,
                    source: VaultSource::ExistingGit {
                        repository_path: root.clone(),
                        repository_url: None,
                        branch: None,
                        vault_subdirectory: Some("vault".into()),
                        mode: crate::vault_registry::VaultGitMode::LocalHistory,
                        poll_interval_secs: 60,
                    },
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add Vault");
        let vault_id = snapshot
            .definitions()
            .next()
            .expect("definition")
            .vault_id();
        let vaults = VaultCollectionRuntime::new();
        vaults.reconcile(&store, &snapshot);
        let cache = SqliteCache::in_memory(384).expect("cache");
        let index = VaultIndex::build(root.join("vault")).expect("index");
        cache
            .replace_vault_snapshot(vault_id, &index, &StubEmbedder::new(384))
            .expect("publish snapshot");

        let stats = VaultReadCore::new(&cache, &vaults, VaultAccess::to_everything())
            .statistics_detail(vault_id)
            .expect("statistics detail succeeds")
            .stats;

        let counts: BTreeMap<String, i64> = stats
            .activity_by_month
            .iter()
            .map(|entry| (entry.month.clone(), entry.created_count))
            .collect();
        let month = |instant: chrono::DateTime<chrono::Utc>| instant.format("%Y-%m").to_string();
        let mut expected: BTreeMap<String, i64> = BTreeMap::new();
        *expected.entry(month(started)).or_default() += 1;
        *expected
            .entry(stated.format("%Y-%m").to_string())
            .or_default() += 1;
        *expected.entry(month(chrono::Utc::now())).or_default() += 1;
        for (month, count) in &expected {
            assert_eq!(
                counts.get(month),
                Some(count),
                "month {month} in {counts:?}"
            );
        }
        assert_eq!(counts.values().sum::<i64>(), 3);
        assert_eq!(
            stats.created_date_status,
            crate::api_types::CreatedDateStatus::Complete
        );
    }

    #[test]
    fn statistics_detail_reports_vault_not_found_for_an_unregistered_vault() {
        let workspace = workspace(&[("First", &[("Home.md", "# Home\n")])]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let missing = VaultId::generate().expect("generate Vault id");
        let error = reads
            .statistics_detail(missing)
            .expect_err("unregistered Vault errs");
        assert_eq!(error.code, "vault_not_found");
        assert!(!error.retryable);
    }

    // -----------------------------------------------------------------------
    // Tree scope (#192)
    // -----------------------------------------------------------------------

    /// One Vault shaped to exercise every tree-scope case at once: notes at the
    /// root, a nested folder three levels deep, and `archive`, which holds no
    /// Note of its own but is a real folder because something lives below it.
    fn tree_workspace() -> Workspace {
        workspace(&[(
            "Reference",
            &[
                ("Home.md", "# Home"),
                ("40-reference/Ref.md", "# Ref"),
                ("40-reference/Parenting/Kid.md", "# Kid"),
                ("40-reference/Parenting/Kid Two.md", "# Kid Two"),
                ("archive/2024/Old.md", "# Old"),
            ],
        )])
    }

    /// #579, ADR-53: the web explorer's tree lists each folder's canvases,
    /// a tree that did not ask lists none, and a demo withholds one under a
    /// demoted layer.
    #[test]
    fn a_tree_lists_canvases_only_when_asked_and_only_on_its_surface() {
        let workspace = workspace(&[(
            "Boards",
            &[
                ("Home.md", "# Home"),
                ("Top.canvas", "{}"),
                ("Top.png", "not listed"),
                ("plans/Roadmap.CANVAS", "{}"),
                ("plans/Alpha.canvas", "{}"),
                ("only-boards/Lone.canvas", "{}"),
                ("sources/.hatchdoor-layer", "name: sources\n"),
                ("sources/Hidden.canvas", "{}"),
                (".obsidian/Noise.canvas", "{}"),
            ],
        )]);
        let vault_id = workspace.vault_ids[0];
        let index = VaultIndex::build(&workspace.vault_paths[0]).expect("index");
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let with_files = TreeScope {
            include_files: true,
            ..TreeScope::default()
        };
        let tree = |reads: &VaultReadCore, scope: &TreeScope| {
            reads
                .trees(VaultScope::One(vault_id), scope.clone())
                .expect("tree")
                .data
                .remove(0)
                .tree
        };
        fn listed(folder: &VaultExplorerFolder) -> Vec<String> {
            let mut paths = folder
                .files
                .iter()
                .map(|file| file.relative_path.clone())
                .collect::<Vec<_>>();
            for child in &folder.folders {
                paths.extend(listed(child));
            }
            paths
        }

        // Before an Index turn has scanned the Vault there is nothing to list.
        assert!(listed(&tree(&reads, &with_files)).is_empty());

        reads
            .control_block(vault_id)
            .expect("control block")
            .retain_indexed_assets(&index);

        let full = tree(&reads, &with_files);
        assert_eq!(
            listed(&full),
            vec![
                "Top.canvas",
                "only-boards/Lone.canvas",
                "plans/Alpha.canvas",
                "plans/Roadmap.CANVAS",
                "sources/Hidden.canvas",
            ]
        );
        assert_eq!(full.files[0].name, "Top.canvas");
        // A folder holding only a canvas is a folder of the tree.
        assert_eq!(child(&full, "only-boards").note_count, 0);

        assert!(listed(&tree(&reads, &TreeScope::default())).is_empty());
        let unasked = serde_json::to_value(tree(&reads, &TreeScope::default())).expect("json");
        assert!(unasked.get("files").is_none(), "{unasked}");

        let demo = reads.on_surface(BrowseSurface::DefaultOnly);
        assert_eq!(
            listed(&tree(&demo, &with_files)),
            vec![
                "Top.canvas",
                "only-boards/Lone.canvas",
                "plans/Alpha.canvas",
                "plans/Roadmap.CANVAS",
            ]
        );
    }

    fn read_tree(workspace: &Workspace, tree_scope: TreeScope) -> VaultExplorerFolder {
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        reads
            .trees(VaultScope::One(workspace.vault_ids[0]), tree_scope)
            .expect("tree")
            .data
            .remove(0)
            .tree
    }

    fn child<'a>(parent: &'a VaultExplorerFolder, name: &str) -> &'a VaultExplorerFolder {
        parent
            .folders
            .iter()
            .find(|folder| folder.name == name)
            .unwrap_or_else(|| panic!("{name} is a child of {}", parent.name))
    }

    fn folder_names(root: &VaultExplorerFolder) -> Vec<String> {
        let mut names = vec![root.name.clone()];
        for folder in &root.folders {
            names.extend(folder_names(folder));
        }
        names
    }

    fn note_titles(root: &VaultExplorerFolder) -> Vec<String> {
        let mut titles = root
            .notes
            .iter()
            .map(|note| note.title.clone())
            .collect::<Vec<_>>();
        for folder in &root.folders {
            titles.extend(note_titles(folder));
        }
        titles
    }

    #[test]
    fn every_folder_counts_the_notes_directly_inside_it() {
        let workspace = tree_workspace();
        let tree = read_tree(&workspace, TreeScope::default());

        assert_eq!(tree.name, "Vault");
        assert_eq!(tree.note_count, 1);
        assert!(!tree.truncated);
        assert_eq!(child(&tree, "40-reference").note_count, 1);
        assert_eq!(
            child(child(&tree, "40-reference"), "Parenting").note_count,
            2
        );
        // Direct, not cumulative: `archive` holds a Note somewhere below it,
        // but none of its own.
        assert_eq!(child(&tree, "archive").note_count, 0);
        assert_eq!(child(child(&tree, "archive"), "2024").note_count, 1);
    }

    #[test]
    fn folder_returns_that_subtree_case_insensitively_with_slashes_tolerated() {
        let workspace = tree_workspace();

        for requested in [
            "40-reference/Parenting",
            "/40-REFERENCE/parenting/",
            "  40-Reference/Parenting  ",
        ] {
            let tree = read_tree(
                &workspace,
                TreeScope {
                    folder: Some(requested.to_string()),
                    ..TreeScope::default()
                },
            );
            // Named the way the Vault spells it, not the way it was asked for.
            assert_eq!(tree.name, "Parenting", "requested {requested:?}");
            assert_eq!(tree.note_count, 2, "requested {requested:?}");
            assert_eq!(
                note_titles(&tree),
                ["Kid", "Kid Two"],
                "requested {requested:?}"
            );
        }
    }

    #[test]
    fn a_missing_folder_refuses_while_a_real_folder_without_notes_reads_empty() {
        let workspace = tree_workspace();
        let vault_id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        // A real folder that holds no Note of its own is a successful read.
        let archive = read_tree(
            &workspace,
            TreeScope {
                folder: Some("archive".to_string()),
                ..TreeScope::default()
            },
        );
        assert_eq!(archive.name, "archive");
        assert_eq!(archive.note_count, 0);
        assert!(archive.notes.is_empty());
        assert_eq!(archive.folders.len(), 1);

        // A folder that does not exist is not that. Traversal attempts land
        // here too: `..` names no folder, so nothing climbs anywhere.
        for requested in [
            "40-refrence",
            "archive/2023",
            "40-reference/../archive",
            "..",
            "../../etc",
        ] {
            let error = reads
                .trees(
                    VaultScope::One(vault_id),
                    TreeScope {
                        folder: Some(requested.to_string()),
                        ..TreeScope::default()
                    },
                )
                .expect_err("missing folder refuses");
            assert_eq!(error.code, "folder_not_found", "requested {requested:?}");
            assert_eq!(error.public_code(), "folder_not_found");
            assert!(!error.retryable, "requested {requested:?}");
            assert_eq!(error.vault_id, Some(vault_id));
            assert!(
                !error
                    .message
                    .contains(workspace.vault_paths[0].to_str().expect("fixture path")),
                "the refusal must not name a location on disk: {}",
                error.message
            );
        }
    }

    #[test]
    fn max_depth_lists_the_boundary_folder_without_expanding_it() {
        let workspace = tree_workspace();

        let shallow = read_tree(
            &workspace,
            TreeScope {
                max_depth: Some(1),
                ..TreeScope::default()
            },
        );
        // The starting folder is depth 0, so it is expanded.
        assert_eq!(note_titles(&shallow), ["Home"]);
        let reference = child(&shallow, "40-reference");
        assert_eq!(reference.note_count, 1);
        assert!(reference.truncated);
        assert!(reference.notes.is_empty());
        assert!(reference.folders.is_empty());
        // A folder with no Notes of its own still says it was cut short, or a
        // caller would read it as an empty leaf.
        let archive = child(&shallow, "archive");
        assert_eq!(archive.note_count, 0);
        assert!(archive.truncated);

        let deeper = read_tree(
            &workspace,
            TreeScope {
                max_depth: Some(2),
                ..TreeScope::default()
            },
        );
        let reference = child(&deeper, "40-reference");
        assert!(!reference.truncated);
        assert_eq!(note_titles(reference), ["Ref"]);
        let parenting = child(reference, "Parenting");
        assert_eq!(parenting.note_count, 2);
        assert!(parenting.truncated);
        assert!(parenting.notes.is_empty());
    }

    #[test]
    fn folder_and_max_depth_measure_depth_from_the_starting_folder() {
        let workspace = tree_workspace();
        let tree = read_tree(
            &workspace,
            TreeScope {
                folder: Some("40-reference".to_string()),
                max_depth: Some(1),
                ..TreeScope::default()
            },
        );

        assert_eq!(tree.name, "40-reference");
        assert_eq!(note_titles(&tree), ["Ref"]);
        assert!(child(&tree, "Parenting").truncated);
    }

    #[test]
    fn include_notes_false_keeps_every_folder_and_its_count() {
        let workspace = tree_workspace();
        let full = read_tree(&workspace, TreeScope::default());
        let shape = read_tree(
            &workspace,
            TreeScope {
                include_notes: false,
                ..TreeScope::default()
            },
        );

        assert_eq!(folder_names(&shape), folder_names(&full));
        assert!(note_titles(&shape).is_empty());
        assert_eq!(shape.note_count, 1);
        assert_eq!(child(&shape, "40-reference").note_count, 1);
        assert_eq!(
            child(child(&shape, "40-reference"), "Parenting").note_count,
            2
        );
        // Every folder is still there, at every level — this is the cheap
        // orientation read, not a shallow one.
        assert_eq!(folder_names(&shape).len(), 5);
        // Withholding Notes is not truncation: nothing about the folder
        // structure was cut short, and the counts still report the Notes.
        assert!(!child(child(&shape, "40-reference"), "Parenting").truncated);
    }

    #[test]
    fn the_shape_of_a_vault_costs_an_order_of_magnitude_less_than_its_notes() {
        // Roughly the reference vault from #192: a few hundred Notes spread
        // over two dozen folders.
        let notes = (0..24)
            .flat_map(|folder| {
                (0..20).map(move |note| {
                    (
                        format!("{folder:02}-folder/Note {note:02}.md"),
                        format!("# Note {folder:02} {note:02}\n"),
                    )
                })
            })
            .collect::<Vec<_>>();
        let files = notes
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect::<Vec<_>>();
        let workspace = workspace(&[("Big", &files)]);

        let full = read_tree(&workspace, TreeScope::default());
        let shape = read_tree(
            &workspace,
            TreeScope {
                include_notes: false,
                ..TreeScope::default()
            },
        );

        assert_eq!(note_titles(&full).len(), 480);
        assert!(note_titles(&shape).is_empty());
        assert_eq!(folder_names(&shape).len(), 25);
        assert_eq!(
            shape
                .folders
                .iter()
                .map(|folder| folder.note_count)
                .sum::<usize>(),
            480
        );

        let full_bytes = serde_json::to_vec(&full).expect("serialize full").len();
        let shape_bytes = serde_json::to_vec(&shape).expect("serialize shape").len();
        assert!(
            shape_bytes * 10 < full_bytes,
            "the shape-only read must cost an order of magnitude less: {shape_bytes} against {full_bytes}"
        );
    }

    #[test]
    fn a_vault_without_the_folder_does_not_withhold_the_vaults_that_have_it() {
        let workspace = workspace(&[
            ("First", &[("archive/2024/Old.md", "# Old")]),
            ("Second", &[("Home.md", "# Home")]),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let second = workspace.vault_ids[1];

        let projection = reads
            .trees(
                VaultScope::All,
                TreeScope {
                    folder: Some("archive".to_string()),
                    ..TreeScope::default()
                },
            )
            .expect("the Vault that has the folder still answers");

        assert_eq!(projection.data.len(), 1);
        assert_eq!(projection.data[0].vault_id, workspace.vault_ids[0]);
        assert!(projection.partial);
        let missing = projection
            .participants
            .iter()
            .find(|participant| participant.vault_id == second)
            .expect("the Vault without the folder is still a participant");
        assert_eq!(missing.state, VaultParticipantState::Unavailable);
        assert_eq!(
            missing.error.as_ref().map(|error| error.code.as_str()),
            Some("folder_not_found")
        );
    }

    #[test]
    fn no_vault_having_the_folder_refuses_rather_than_answering_an_empty_collection() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "# Home")]),
            ("Second", &[("Home.md", "# Home")]),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let error = reads
            .trees(
                VaultScope::All,
                TreeScope {
                    folder: Some("archive".to_string()),
                    ..TreeScope::default()
                },
            )
            .expect_err("no Vault has the folder");

        assert_eq!(error.code, "folder_not_found");
        assert!(!error.retryable);
        // Every Vault refused equally, so the collection-wide refusal names
        // none of them. Re-raising one participant's error would have carried
        // an arbitrary `vault_id` out and pointed the caller at a Vault no
        // more at fault than the other.
        assert_eq!(error.vault_id, None);
        assert!(
            !error.message.contains("First") && !error.message.contains("Second"),
            "the whole-call refusal must not single out a Vault: {}",
            error.message
        );
    }

    #[test]
    fn zero_enabled_vaults_stays_an_empty_projection_even_when_a_folder_was_named() {
        // Nothing refused the folder here — there was nothing to ask. That is
        // a different fact from every Vault lacking it, and reads differently.
        let workspace = workspace(&[]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let projection = reads
            .trees(
                VaultScope::All,
                TreeScope {
                    folder: Some("archive".to_string()),
                    ..TreeScope::default()
                },
            )
            .expect("zero Vault projection");

        assert!(projection.data.is_empty());
        assert!(projection.participants.is_empty());
        assert!(!projection.partial);
    }

    #[test]
    fn withholding_notes_everywhere_does_not_read_as_depth_truncation() {
        let workspace = tree_workspace();
        let shape = read_tree(
            &workspace,
            TreeScope {
                max_depth: Some(1),
                include_notes: false,
                ..TreeScope::default()
            },
        );

        // `40-reference` holds a Note and a subfolder. Only the subfolder is a
        // surprise: the Notes were excluded everywhere and counted anyway.
        let reference = child(&shape, "40-reference");
        assert_eq!(reference.note_count, 1);
        assert!(reference.truncated);

        // Nothing below `2024` but Notes, and those were never coming.
        let deeper = read_tree(
            &workspace,
            TreeScope {
                folder: Some("archive".to_string()),
                max_depth: Some(1),
                include_notes: false,
                include_files: false,
            },
        );
        let year = child(&deeper, "2024");
        assert_eq!(year.note_count, 1);
        assert!(
            !year.truncated,
            "a folder holding only excluded Notes withheld nothing the caller did not ask to withhold"
        );

        // With Notes included, that same folder is genuinely cut short.
        let with_notes = read_tree(
            &workspace,
            TreeScope {
                folder: Some("archive".to_string()),
                max_depth: Some(1),
                ..TreeScope::default()
            },
        );
        assert!(child(&with_notes, "2024").truncated);
    }

    #[test]
    fn max_depth_below_the_advertised_minimum_clamps_to_the_shallowest_real_tree() {
        assert_eq!(clamp_tree_max_depth(None), None);
        assert_eq!(clamp_tree_max_depth(Some(0)), Some(1));
        assert_eq!(clamp_tree_max_depth(Some(3)), Some(3));

        let workspace = tree_workspace();
        let clamped = read_tree(
            &workspace,
            TreeScope {
                max_depth: clamp_tree_max_depth(Some(0)),
                ..TreeScope::default()
            },
        );

        // Depth 0 would have named the root and stopped. The clamp gives the
        // root expanded and its children listed instead.
        assert_eq!(note_titles(&clamped), ["Home"]);
        assert!(child(&clamped, "40-reference").truncated);
    }

    // -----------------------------------------------------------------------
    // Saved queries (#275)
    // -----------------------------------------------------------------------

    const SUBSCRIPTION_VAULT: &[(&str, &str)] = &[
        (
            "subscriptions/Netflix.md",
            "---\ntags: [type/entity/subscription]\nprice: 13.99\nbilling_period: monthly\nnext_payment: 2026-10-01\n---\n# Netflix",
        ),
        (
            "subscriptions/Gym.md",
            "---\ntags: [type/entity/subscription]\nprice: 30\nbilling_period: zebraquarterly\nfinished: 2020-06-30\n---\n# Gym\n\nBilled zebraquarterly.",
        ),
        (
            "subscriptions/Newspaper.md",
            "---\ntags: [type/entity/subscription]\nprice: 8\nbilling_period: monthly\nfinished: 2999-01-01\n---\n# Newspaper",
        ),
        (
            "Active subscriptions.md",
            "---\ntags: [type/aggregator]\n---\n# Active subscriptions\n\nWhat I pay for now.\n\n<!-- hatchdoor-query: active-subscriptions -->\n```base\nfilters:\n  and:\n    - file.hasTag(\"type/entity/subscription\")\n    - 'finished == null || finished > now()'\nviews:\n  - type: table\n    name: Active subscriptions\n    order:\n      - file.name\n      - price\n      - billing_period\n      - next_payment\n      - finished\n```\n\nAnd the finished ones:\n\n```base\nfilters: 'finished < now()'\n```\n",
        ),
    ];

    fn saved(reads: &VaultReadCore<'_>, vault_id: VaultId) -> super::SavedQueriesResponse {
        reads
            .saved_queries(vault_id, "active-subscriptions")
            .expect("saved queries")
            .expect("the aggregator note exists")
            .data
    }

    fn table_titles(result: &super::SavedQueryResult) -> Vec<String> {
        match &result.outcome {
            super::SavedQueryOutcome::Populated(table) => {
                table.rows.iter().map(|row| row.title.clone()).collect()
            }
            other => panic!("expected a table, got {other:?}"),
        }
    }

    #[test]
    fn a_notes_saved_queries_evaluate_against_its_own_vault_in_document_order() {
        let workspace = workspace(&[
            ("Home", SUBSCRIPTION_VAULT),
            // A second Vault holding a namesake subscription the saved query
            // must never see: it is fixed to the Vault its note lives in.
            (
                "Elsewhere",
                &[(
                    "Spotify.md",
                    "---\ntags: [type/entity/subscription]\nprice: 11\n---\n# Spotify",
                )],
            ),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault_id = workspace.vault_ids[0];

        let response = saved(&reads, vault_id);
        assert_eq!(response.vault_id, vault_id);
        assert_eq!(response.queries.len(), 2);

        let active = &response.queries[0];
        assert_eq!(active.name.as_deref(), Some("active-subscriptions"));
        assert!(active.source.starts_with("filters:\n  and:"));
        assert_eq!(table_titles(active), ["Netflix", "Newspaper"]);
        let super::SavedQueryOutcome::Populated(table) = &active.outcome else {
            unreachable!()
        };
        assert!(table.rows.iter().all(|row| row.vault_id == vault_id));
        assert_eq!(table.rows[0].slug, "netflix");
        assert_eq!(
            table.rows[0].cells,
            vec![
                serde_json::json!("Netflix.md"),
                serde_json::json!(13.99),
                serde_json::json!("monthly"),
                serde_json::json!("2026-10-01"),
                serde_json::Value::Null,
            ]
        );

        let finished = &response.queries[1];
        assert_eq!(finished.name, None);
        assert_eq!(table_titles(finished), ["Gym"]);
    }

    #[test]
    fn evaluating_saved_queries_never_changes_the_note_or_what_the_index_holds() {
        let workspace = workspace(&[("Home", SUBSCRIPTION_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault_id = workspace.vault_ids[0];
        let path = workspace.vault_paths[0].join("Active subscriptions.md");
        let before = std::fs::read(&path).expect("read note");

        let first = saved(&reads, vault_id);
        for _ in 0..5 {
            assert_eq!(
                saved(&reads, vault_id),
                first,
                "identical state, identical answer"
            );
        }
        assert_eq!(std::fs::read(&path).expect("read note"), before);

        // The note read itself stays the authoritative Markdown.
        let note = reads
            .exact_note(vault_id, "active-subscriptions")
            .expect("read")
            .expect("note");
        assert_eq!(note.note.content.as_bytes(), before.as_slice());

        // "zebraquarterly" is Gym's billing period, and it reaches the
        // aggregator only as a computed row. Search finds Gym, where the word
        // is written, and never the note displaying it.
        let embedder = StubEmbedder::new(384);
        let search = crate::search::vault_scoped::VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let hits = search
            .search(crate::search::vault_scoped::VaultSearchRequest {
                scope: VaultScope::One(vault_id),
                query: "zebraquarterly".to_string(),
                mode: crate::search::SearchMode::Keyword,
                limit: 10,
                per_note_cap: 2,
                layers: crate::search::LayerSelection::All,
            })
            .expect("search")
            .data
            .results;
        let slugs: BTreeSet<_> = hits.iter().map(|hit| hit.note_slug.as_str()).collect();
        assert!(slugs.contains("gym"), "{slugs:?}");
        assert!(!slugs.contains("active-subscriptions"), "{slugs:?}");

        // The rows link to their notes on the page, but they are not links the
        // index knows about: no backlink, no graph edge.
        let links = reads
            .exact_note_links(vault_id, "active-subscriptions")
            .expect("links")
            .expect("note");
        assert!(links.outgoing.is_empty(), "{:?}", links.outgoing);
        let netflix = reads
            .exact_note_links(vault_id, "netflix")
            .expect("links")
            .expect("note");
        assert!(netflix.backlinks.is_empty(), "{:?}", netflix.backlinks);
        let graph = reads.graphs(VaultScope::One(vault_id)).expect("graph");
        assert!(graph.data[0].edges.is_empty(), "{:?}", graph.data[0].edges);
    }

    #[test]
    fn a_note_without_saved_queries_answers_an_empty_list_and_a_missing_note_answers_none() {
        let workspace = workspace(&[("Home", SUBSCRIPTION_VAULT)]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault_id = workspace.vault_ids[0];
        let plain = reads
            .saved_queries(vault_id, "netflix")
            .expect("read")
            .expect("note");
        assert!(plain.data.queries.is_empty());
        assert!(
            reads
                .saved_queries(vault_id, "no-such-note")
                .expect("read")
                .is_none()
        );
    }

    #[test]
    fn a_demoted_note_withholds_its_saved_queries_and_its_rows_on_the_demo_surface() {
        let workspace = workspace(&[(
            "Home",
            &[
                (
                    "Dashboard.md",
                    "# Dashboard\n\n```base\nfilters: 'file.hasTag(\"topic\")'\n```\n",
                ),
                ("Visible.md", "---\ntags: [topic]\n---\n# Visible"),
                ("private/Hidden.md", "---\ntags: [topic]\n---\n# Hidden"),
                ("private/.hatchdoor-layer", "private"),
            ],
        )]);
        let vault_id = workspace.vault_ids[0];
        let everything = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let demo = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        )
        .on_surface(super::BrowseSurface::DefaultOnly);

        let rows = |reads: &VaultReadCore<'_>| {
            let response = reads
                .saved_queries(vault_id, "dashboard")
                .expect("read")
                .expect("note")
                .data;
            table_titles(&response.queries[0])
        };
        assert_eq!(rows(&everything), ["Hidden", "Visible"]);
        assert_eq!(rows(&demo), ["Visible"]);
    }

    #[test]
    fn one_named_saved_query_evaluates_against_its_own_vault_alone() {
        let workspace = workspace(&[
            ("Home", SUBSCRIPTION_VAULT),
            (
                "Elsewhere",
                &[(
                    "Spotify.md",
                    "---\ntags: [type/entity/subscription]\nprice: 11\n---\n# Spotify",
                )],
            ),
        ]);
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let vault_id = workspace.vault_ids[0];

        let evaluation = reads
            .saved_query(
                vault_id,
                "active-subscriptions",
                Some("active-subscriptions"),
            )
            .expect("evaluated")
            .expect("the aggregator note exists");
        assert_eq!(evaluation.scope, VaultScope::One(vault_id));
        assert_eq!(evaluation.data.vault_id, vault_id);
        assert_eq!(evaluation.data.slug, "active-subscriptions");
        assert_eq!(
            evaluation.data.name.as_deref(),
            Some("active-subscriptions")
        );
        let super::SavedQueryRows::Populated(table) = &evaluation.data.rows else {
            panic!("expected rows, got {:?}", evaluation.data.rows);
        };
        let titles: Vec<_> = table.rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["Netflix", "Newspaper"]);
        assert!(table.rows.iter().all(|row| row.vault_id == vault_id));

        // The note holds two saved queries, so leaving the name out is refused
        // rather than resolved to the first.
        let error = reads
            .saved_query(vault_id, "active-subscriptions", None)
            .expect_err("two saved queries and no name");
        assert_eq!(error.public_code(), "saved_query_name_required");
        assert_eq!(error.vault_id, Some(vault_id));
        assert!(!error.retryable);

        let error = reads
            .saved_query(vault_id, "netflix", None)
            .expect_err("no saved query");
        assert_eq!(error.public_code(), "no_saved_queries");

        assert!(
            reads
                .saved_query(vault_id, "no-such-note", None)
                .expect("read")
                .is_none()
        );
    }
    #[test]
    fn the_outline_and_a_section_read_report_the_hash_an_exact_read_does() {
        let content = "---\ntitle: Home\n---\nintro\n# A\na\n## B\nb\n";
        let workspace = workspace(&[("Notes", &[("Home.md", content)])]);
        let vault_id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );

        let note = reads.exact_note(vault_id, "home").unwrap().unwrap();
        let outline = reads.note_outline(vault_id, "home").unwrap().unwrap();
        let sections = reads
            .note_sections(vault_id, "home", &["B".to_string()])
            .unwrap()
            .unwrap();
        assert_eq!(outline.content_hash, note.note.content_hash);
        assert_eq!(sections.content_hash, note.note.content_hash);
        assert_eq!(outline.vault_id, vault_id);
        assert_eq!(sections.slug, "home");
        assert_eq!(outline.size_bytes, content.len());

        // Both read the file as it is now, not as it was indexed.
        std::fs::write(workspace.vault_paths[0].join("Home.md"), "# A\nnew\n").unwrap();
        let after = reads.note_outline(vault_id, "home").unwrap().unwrap();
        assert_eq!(after.size_bytes, "# A\nnew\n".len());
        assert_eq!(
            after.content_hash,
            crate::cache::parse::content_hash("# A\nnew\n")
        );
    }

    #[test]
    fn an_outline_or_section_read_of_a_missing_or_withheld_note_is_none() {
        let workspace = workspace(&[(
            "Notes",
            &[
                ("Home.md", "# A\n"),
                ("sources/.hatchdoor-layer", "sources"),
                ("sources/Clip.md", "# A\n"),
            ],
        )]);
        let vault_id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let headings = ["A".to_string()];
        assert!(reads.note_outline(vault_id, "ghost").unwrap().is_none());
        assert!(
            reads
                .note_sections(vault_id, "ghost", &headings)
                .unwrap()
                .is_none()
        );
        let clip = VaultIndex::build(&workspace.vault_paths[0])
            .unwrap()
            .ordered_entries()
            .into_iter()
            .find(|note| note.relative_path == "sources/Clip")
            .expect("the demoted note")
            .slug;
        assert!(reads.note_outline(vault_id, &clip).unwrap().is_some());

        // #109: a demo is told a demoted Note is absent.
        let demo = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        )
        .on_surface(BrowseSurface::DefaultOnly);
        assert!(demo.note_outline(vault_id, &clip).unwrap().is_none());
        assert!(
            demo.note_sections(vault_id, &clip, &headings)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_malformed_heading_list_is_refused_before_the_note_is_looked_up() {
        let workspace = workspace(&[("Notes", &[("Home.md", "# A\n")])]);
        let vault_id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        for headings in [Vec::new(), vec![String::new()], vec!["A".to_string(); 11]] {
            // Refused for a Note that does not exist too: the list is checked
            // first.
            for slug in ["home", "ghost"] {
                let error = reads
                    .note_sections(vault_id, slug, &headings)
                    .expect_err("malformed list");
                assert_eq!(error.public_code(), "invalid_heading_selection");
                assert!(!error.retryable);
            }
        }
    }

    #[test]
    fn a_section_read_is_the_span_replace_section_overwrites() {
        let content = "---\nk: v\n---\nintro\n# A\na\n## B\nb\n```\n# fenced\n```\n### C\nc\n## D\r\nd\r\n# E\ne";
        let workspace = workspace(&[("Notes", &[("Home.md", content)])]);
        let vault_id = workspace.vault_ids[0];
        let reads = VaultReadCore::new(
            &workspace.cache,
            &workspace.vaults,
            VaultAccess::to_everything(),
        );
        let path = workspace.vault_paths[0].join("Home.md");
        let outline = reads.note_outline(vault_id, "home").unwrap().unwrap();
        assert_eq!(outline.headings.len(), 5);

        for heading in &outline.headings {
            std::fs::write(&path, content).unwrap();
            let read = reads
                .note_sections(
                    vault_id,
                    "home",
                    std::slice::from_ref(&heading.heading_path),
                )
                .unwrap()
                .unwrap();
            let super::NoteSectionEntry::Found(section) = &read.sections[0] else {
                panic!("no section for {}", heading.heading_path);
            };
            let entry = VaultIndex::build(&workspace.vault_paths[0])
                .unwrap()
                .find_by_slug("home")
                .cloned()
                .unwrap();
            // Replacing a section with nothing removes exactly the bytes
            // `replace_section` takes the section to be.
            crate::vault::replace_section(
                &entry,
                &format!("{} {}", "#".repeat(heading.level.into()), heading.text),
                crate::vault::SectionMode::Replace,
                "",
                &read.content_hash,
            )
            .expect("replace");
            let remaining = std::fs::read_to_string(&path).unwrap();
            let start = content.find(section.section.as_str()).unwrap();
            assert_eq!(
                remaining,
                format!(
                    "{}{}",
                    &content[..start],
                    &content[start + section.section.len()..]
                ),
                "{}",
                heading.heading_path
            );
        }
    }
}
