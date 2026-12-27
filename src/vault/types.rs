use schemars::JsonSchema;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteEntry {
    pub title: String,
    pub slug: String,
    pub path: PathBuf,
    pub relative_path: String,
    /// `None` is the default surface.
    pub layer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct Note {
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    pub content: String,
    pub content_hash: String,
    /// The note's layer (`None` = default surface). Reachable by slug or path
    /// regardless of layer; the field tells the caller which surface it is on.
    pub layer: Option<String>,
    /// The note's frontmatter: its tags, aliases and remaining properties, as
    /// the frontmatter read reports them. `null` is frontmatter that does not
    /// parse, which stays distinct from a note that has no tags (#521).
    pub metadata: Option<NoteMetadata>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct NoteMetadata {
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub properties: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteSummary {
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    /// The note's layer (`None` = default surface).
    pub layer: Option<String>,
    pub metadata: NoteMetadata,
}

#[derive(Debug, Clone)]
pub struct VaultIndex {
    pub by_slug: HashMap<String, NoteEntry>,
    /// Case-folded, NFC-normalised title to the slugs of every note carrying
    /// it, in the order notes claim slugs (default surface first, then path).
    /// Wikilink resolution ranks among these; a path-qualified target is a
    /// suffix of one of their paths, so they hold its candidates too (#626).
    pub by_title: HashMap<String, Vec<String>>,
    /// The slug each note's name folds to before any collision suffix
    /// (`note_slug_base`) to the slugs of every note sharing it, in the same
    /// order. The last wikilink tier reads this, so a link by slug reaches a
    /// note by its name and never by a `-2` counter (#626).
    pub by_name_slug: HashMap<String, Vec<String>>,
    pub ordered_slugs: Vec<String>,
    /// Every servable non-Markdown file in the Vault, as a `/`-joined
    /// Vault-relative path. Notes are addressed by slug; assets have no slug
    /// and are addressed by path, so the index keeps the paths themselves.
    pub asset_paths: BTreeSet<String>,
    /// Lowercased filename to the Vault-relative paths carrying it, sorted.
    /// This is what makes Obsidian's bare-filename embeds resolvable: they name
    /// a file, not a location.
    pub assets_by_name: HashMap<String, Vec<String>>,
    /// Notes by path and by filename, for Markdown note links (ADR-28), which
    /// name a note by path rather than by title.
    pub(crate) note_paths: super::markdown_links::NotePaths,
    pub outgoing_by_slug: HashMap<String, Vec<String>>,
    pub backlinks_by_slug: HashMap<String, Vec<String>>,
    pub layers: super::layers::LayerMap,
}

/// One file an operation is about to put elsewhere, for asking how references
/// will resolve afterwards. Both paths are `/`-joined and Vault-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetRelocation {
    pub(crate) from: String,
    pub(crate) to: String,
    /// Whether the index will list the file at `to`.
    pub(crate) listed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExplorerFolder {
    pub name: String,
    pub folders: Vec<ExplorerFolder>,
    pub notes: Vec<ExplorerNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExplorerNote {
    pub title: String,
    pub slug: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModifiedNote {
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    pub mtime_ns: i64,
    /// The note's layer (`None` = default surface).
    pub layer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    pub match_kind: String,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct NoteLink {
    pub title: String,
    pub slug: String,
    pub relative_path: String,
    /// The linked note's layer (`None` = default surface). An agent needs to
    /// know whether a link points at compiled synthesis or ground truth.
    pub layer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, Deserialize)]
pub struct NoteLinks {
    pub outgoing: Vec<NoteLink>,
    pub backlinks: Vec<NoteLink>,
}

/// Deployment-side scan configuration. Layer classification comes from the
/// vault itself and is not represented here.
#[derive(Debug, Default)]
pub struct VaultScanConfig {
    pub exclude: super::exclude::ExcludeMatcher,
}
