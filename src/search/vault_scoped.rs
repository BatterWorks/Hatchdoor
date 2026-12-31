//! Vault-qualified search over the published disposable cache snapshots.

use schemars::JsonSchema;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

#[cfg(test)]
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cache::{
    SqliteCache,
    vault_snapshots::{NoteBodies, NoteProperties, VaultSnapshotNote, VaultSnapshotRead},
};
use crate::embed::Embedder;
use crate::people::VaultAccess;
use crate::vault::NoteMetadata;
use crate::vault_read::{
    BrowseSurface, VaultParticipant, VaultParticipantState, VaultReadError, VaultReadProjection,
    VaultScope, selected_vaults,
};
use crate::vault_registry::VaultId;
use crate::vault_runtime::VaultCollectionRuntime;

use super::close_match::Probes;
use super::{LayerSelection, OutboundLink, SearchMode, SearchResponseMode, tag_prefix_query};

/// First KNN candidate window per requested result. The per-note cap is
/// applied after ranking, so a small cap must not shrink the first window to
/// the point where repeated chunks from one note crowd out eligible notes.
const INITIAL_DIVERSITY_OVERFETCH: usize = 4;

/// Search does not make unbounded KNN or FTS requests while backfilling after
/// the per-note cap. If this candidate ceiling is all from capped notes,
/// callers receive the best available cap-compliant partial result set.
///
/// Keyword search gained this ceiling in #328; before, it ranked every FTS
/// hit. ADR-15 justification, recorded since the eval harness covers only
/// semantic search: the ceiling never changes which hits come back or their
/// order, because the window is the top of the same BM25 ranking. It can only
/// return fewer than `limit` results, and only when the 200 best-ranked
/// chunks all belong to notes already at the per-note cap, which with the
/// default cap of two means fewer than `limit` notes own the whole top 200.
/// The unbounded query it replaced let one common word pull every matching
/// chunk out of SQLite per request, on the unauthenticated demo too.
const MAX_RANKED_CANDIDATES: usize = 200;

#[cfg(test)]
type SnapshotReadHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone)]
pub struct VaultSearchRequest {
    pub scope: VaultScope,
    pub query: String,
    pub mode: SearchMode,
    pub limit: usize,
    pub per_note_cap: usize,
    pub layers: LayerSelection,
}

#[derive(Debug, Clone, Serialize, JsonSchema, Deserialize)]
pub struct VaultSearchResult {
    pub vault_id: VaultId,
    pub chunk_id: i64,
    pub note_slug: String,
    pub note_title: String,
    pub note_path: String,
    pub heading_path: Option<String>,
    pub content: String,
    pub score: f32,
    pub layer: Option<String>,
    pub outbound_links: Vec<OutboundLink>,
    pub metadata: crate::vault::NoteMetadata,
}

#[derive(Debug, Clone, Serialize, JsonSchema, Deserialize)]
pub struct VaultSearchResponse {
    pub mode: SearchResponseMode,
    pub results: Vec<VaultSearchResult>,
}

/// A search answer, plus which Vaults hold a close match for it. The answer
/// is exactly what [`VaultSearchCore::search`] returns.
#[derive(Debug, Clone, Serialize)]
pub struct JudgedSearchResponse {
    #[serde(flatten)]
    pub response: VaultSearchResponse,
    /// One entry per Vault compared: `false` when nothing in it is nearer
    /// than meaningless text gets. A Vault with no result in the answer is
    /// compared only when no Vault in the answer has a close match. Empty,
    /// and left out of the JSON, for a keyword or tag answer, a model the rule
    /// was not measured with or that has only just loaded, and layers beyond
    /// the default surface (#846).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub close_match: BTreeMap<VaultId, bool>,
}

/// Search shared-core over published #91 snapshots. It deliberately contains
/// no handler, protocol, selected-Vault, or Markdown exact-read behavior.
pub struct VaultSearchCore<'a> {
    cache: &'a SqliteCache,
    vaults: &'a VaultCollectionRuntime,
    embedder: &'a dyn Embedder,
    access: VaultAccess,
    surface: BrowseSurface,
    #[cfg(test)]
    after_snapshot_read_hook: Option<SnapshotReadHook>,
}

impl<'a> VaultSearchCore<'a> {
    pub fn new(
        cache: &'a SqliteCache,
        vaults: &'a VaultCollectionRuntime,
        embedder: &'a dyn Embedder,
        access: VaultAccess,
    ) -> Self {
        Self {
            cache,
            vaults,
            embedder,
            access,
            surface: BrowseSurface::Everything,
            #[cfg(test)]
            after_snapshot_read_hook: None,
        }
    }

    /// Restrict this search to the default surface. The caller also clamps the
    /// request's own [`LayerSelection`], which keeps demoted chunks out of the
    /// hits; this additionally keeps them out of a surviving hit's outbound
    /// links, where a demoted Note would otherwise still be named (#109).
    pub fn on_surface(mut self, surface: BrowseSurface) -> Self {
        self.surface = surface;
        self
    }

    #[cfg(test)]
    fn with_after_snapshot_read_hook(mut self, hook: SnapshotReadHook) -> Self {
        self.after_snapshot_read_hook = Some(hook);
        self
    }

    pub fn search(
        &self,
        request: VaultSearchRequest,
    ) -> Result<VaultReadProjection<VaultSearchResponse>, VaultReadError> {
        self.run(request, false)
            .map(|projection| projection.map(|judged| judged.response))
    }

    /// [`Self::search`], also saying per Vault whether the best match is
    /// close. Same results, scores and order.
    pub fn search_judged(
        &self,
        request: VaultSearchRequest,
    ) -> Result<VaultReadProjection<JudgedSearchResponse>, VaultReadError> {
        self.run(request, true)
    }

    fn run(
        &self,
        request: VaultSearchRequest,
        judge: bool,
    ) -> Result<VaultReadProjection<JudgedSearchResponse>, VaultReadError> {
        let keyword = request.mode == SearchMode::Keyword;
        self.search_inner(request, judge).map_err(|mut error| {
            if keyword && error.message.contains("interrupted") {
                error.message =
                    "keyword query exceeded its time limit; try fewer terms".to_string();
            }
            error
        })
    }

    fn search_inner(
        &self,
        mut request: VaultSearchRequest,
        judge: bool,
    ) -> Result<VaultReadProjection<JudgedSearchResponse>, VaultReadError> {
        request.query = request.query.trim().to_string();
        if request.query.is_empty() {
            return Err(error(
                None,
                "invalid_search_query",
                "query cannot be empty",
                false,
            ));
        }
        let collection = self.vaults.snapshot();
        let selected = selected_vaults(&collection, request.scope, &self.access)?;
        // Resolved before the read lease because it decides whether this query
        // needs vectors at all: a tag query is answered from structural rows,
        // so a Vault without vectors is a full participant in it.
        let tag_query = tag_prefix_query(&request.query);
        let needs_vectors = tag_query.is_none() && request.mode == SearchMode::Semantic;
        // Embed before checking out a read lease, never while holding one.
        // Inference runs behind the embedder's own Mutex, so concurrent
        // semantic searches queue on it one at a time. A lease held across
        // that wait pins one of the cache's few reader slots while doing no
        // database work at all: four typed-ahead searches were enough to hold
        // every slot and answer `/tree` and `/recent` with an instant 503.
        //
        // Two things move ahead of the snapshot read as a result, both of
        // them visible only when the embedder itself is unhealthy. A query
        // whose Vaults turn out to have no participating snapshot is embedded
        // anyway, and an unhealthy embedder now reports `search_unavailable`
        // where a bad layer name or an unavailable single Vault would have
        // been named first. Both need the snapshot to detect, so keeping that
        // order would mean holding the lease across inference again.
        let query_vector = if needs_vectors && request.limit > 0 && request.per_note_cap > 0 {
            Some(embed_query(self.embedder, &request.query)?)
        } else {
            None
        };
        // The meaningless strings to compare this search with. The baseline
        // describes the default surface, so a search over any other set of
        // layers has nothing to be compared with.
        let probes = if judge
            && query_vector.is_some()
            && request.layers == LayerSelection::default_surface()
        {
            self.cache.close_match.probes(self.embedder)
        } else {
            None
        };
        let mut cache_snapshot = self
            .cache
            .read_snapshot()
            .map_err(|message| error(None, "search_unavailable", &message, true))?;
        if request.mode == SearchMode::Keyword && tag_query.is_none() {
            // One wall-clock budget for the entire pinned keyword read, not a
            // fresh budget for every expanded candidate window. It also ends
            // abandoned requests without depending on transport cancellation.
            cache_snapshot
                .limit_query_time(std::time::Duration::from_millis(750))
                .map_err(|message| error(None, "search_unavailable", &message, true))?;
        }
        let mut snapshots = BTreeMap::new();
        let mut participants = Vec::with_capacity(selected.len());
        for vault in selected {
            // Search never returns a note's frontmatter properties, so it
            // does not pay to parse them for every note in every Vault. A
            // Vault that is not active answers nothing, retained index
            // included (#641).
            let read = match &vault.inactive {
                Some(message) => Err(message.clone()),
                None => SqliteCache::read_vault_snapshot_on(
                    &cache_snapshot,
                    vault.vault_id,
                    NoteBodies::Omit,
                    NoteProperties::Omit,
                ),
            };
            match read {
                Ok(Some(snapshot)) => {
                    let read = self.surface.restrict(snapshot.read);
                    let state = match snapshot.status.freshness {
                        crate::cache::vault_snapshots::VaultSnapshotFreshness::Fresh => {
                            VaultParticipantState::Fresh
                        }
                        crate::cache::vault_snapshots::VaultSnapshotFreshness::Stale => {
                            VaultParticipantState::Stale
                        }
                    };
                    // A structure-only generation has chunk text but no
                    // vectors, so it answers keyword and tag queries in full
                    // and contributes nothing semantic. Say so rather than
                    // letting the per-chunk vector check drop it silently,
                    // which reads to a caller as "no matches here". The
                    // vectorless axis wins over freshness: a structure-only
                    // generation whose embedding pass failed is stale *and*
                    // vectorless, and "stale" would claim it answered.
                    //
                    // The same holds for a selected demoted layer that this
                    // generation built without vectors
                    // (`HATCHDOOR_EMBED_LAYERS=false`): its notes are there,
                    // but nothing semantic about them can be.
                    let state = if needs_vectors
                        && (!snapshot.status.searchable
                            || selected_demoted_layers_lack_vectors(
                                &cache_snapshot,
                                vault.vault_id,
                                &read,
                                &request.layers,
                            )?) {
                        VaultParticipantState::NotSearchable
                    } else {
                        state
                    };
                    participants.push(VaultParticipant {
                        vault_id: vault.vault_id,
                        vault_name: vault.vault_name,
                        state,
                        error: None,
                    });
                    snapshots.insert(vault.vault_id, SearchSnapshot::new(read));
                }
                Ok(None) => self.push_unavailable(
                    request.scope,
                    &mut participants,
                    vault.vault_id,
                    vault.vault_name,
                    "Vault has no participating searchable snapshot",
                )?,
                Err(message) => self.push_unavailable(
                    request.scope,
                    &mut participants,
                    vault.vault_id,
                    vault.vault_name,
                    &message,
                )?,
            }
        }

        #[cfg(test)]
        if let Some(hook) = &self.after_snapshot_read_hook {
            hook();
        }

        let some_participant_unavailable = participants
            .iter()
            .any(|participant| participant.state == VaultParticipantState::Unavailable);
        validate_named_layers(
            &request.layers,
            snapshots.values().map(|snapshot| &snapshot.read),
            some_participant_unavailable,
        )?;
        let (mode, results) = if let Some(tag) = tag_query {
            (
                SearchResponseMode::Tag,
                tag_results(&request, &snapshots, &tag),
            )
        } else {
            let results = match request.mode {
                SearchMode::Semantic => match &query_vector {
                    Some(query_vector) => semantic_results(
                        &request,
                        self.cache,
                        &cache_snapshot,
                        query_vector,
                        &snapshots,
                    )?,
                    // `limit` or `per_note_cap` of zero asks for no results.
                    None => Vec::new(),
                },
                SearchMode::Keyword => {
                    keyword_results(&request, self.cache, &cache_snapshot, &snapshots)?
                }
            };
            (request.mode.into(), results)
        };
        let close_match = match (&probes, &query_vector) {
            (Some(probes), Some(query_vector)) => self.close_matches(
                &cache_snapshot,
                probes,
                query_vector,
                &participants,
                &results,
            ),
            _ => BTreeMap::new(),
        };
        let response = VaultReadProjection {
            scope: request.scope,
            collection_revision: collection.collection_revision,
            partial: participants
                .iter()
                .any(|participant| participant.state != VaultParticipantState::Fresh),
            participants,
            data: JudgedSearchResponse {
                response: VaultSearchResponse { mode, results },
                close_match,
            },
        };
        cache_snapshot
            .commit()
            .map_err(|message| error(None, "search_unavailable", &message, true))?;
        Ok(response)
    }

    /// Which of the Vaults that answered hold a close match. A Vault the
    /// comparison fails for is left out, and the search answers as usual.
    fn close_matches(
        &self,
        conn: &rusqlite::Connection,
        probes: &Probes,
        query_vector: &[f32],
        participants: &[VaultParticipant],
        results: &[VaultSearchResult],
    ) -> BTreeMap<VaultId, bool> {
        let judged = |vault_id: VaultId, best_score: Option<f32>| {
            self.cache
                .close_match
                .is_close(self.cache, conn, vault_id, probes, query_vector, best_score)
                .inspect_err(|error| {
                    // Reported here for the reason `push_unavailable` gives.
                    self.cache.report_corruption(error);
                    tracing::warn!(%vault_id, %error, "could not tell whether the best match is close");
                })
                .ok()
                .map(|close| (vault_id, close))
        };
        // Results are in rank order, so a Vault's first is its best.
        let mut best_scores = BTreeMap::new();
        for result in results {
            best_scores.entry(result.vault_id).or_insert(result.score);
        }
        let mut verdicts: BTreeMap<VaultId, bool> = best_scores
            .iter()
            .filter_map(|(vault_id, score)| judged(*vault_id, Some(*score)))
            .collect();
        // A Vault left out of the answer costs a lookup of its own, and only
        // matters when nothing in the answer is close.
        if !verdicts.values().any(|close| *close) {
            verdicts.extend(
                participants
                    .iter()
                    .filter(|participant| {
                        matches!(
                            participant.state,
                            VaultParticipantState::Fresh | VaultParticipantState::Stale
                        ) && !best_scores.contains_key(&participant.vault_id)
                    })
                    .filter_map(|participant| judged(participant.vault_id, None)),
            );
        }
        verdicts
    }

    fn push_unavailable(
        &self,
        scope: VaultScope,
        participants: &mut Vec<VaultParticipant>,
        vault_id: VaultId,
        vault_name: String,
        message: &str,
    ) -> Result<(), VaultReadError> {
        // In an all-Vault response this error is data rather than an early
        // return. Report it before a later successful query clears SQLite's
        // last error on the pinned connection.
        self.cache.report_corruption(message);
        let issue = error(Some(vault_id), "vault_unavailable", message, true);
        if matches!(scope, VaultScope::One(_)) {
            return Err(issue);
        }
        participants.push(VaultParticipant {
            vault_id,
            vault_name,
            state: VaultParticipantState::Unavailable,
            error: Some(issue),
        });
        Ok(())
    }
}

/// Embeds one search query. Callers run this before checking out a cache read
/// lease, never while holding one.
fn embed_query(embedder: &dyn Embedder, query: &str) -> Result<Vec<f32>, VaultReadError> {
    query_vector(embedder, query)
        .map_err(|message| error(None, "search_unavailable", &message, true))
}

/// The vector a text gets when it is searched for.
pub(super) fn query_vector(embedder: &dyn Embedder, query: &str) -> Result<Vec<f32>, String> {
    embedder
        .embed(&[format!("{}{}", embedder.query_prefix(), query)])?
        .into_iter()
        .next()
        .ok_or_else(|| "embedder returned no vectors".to_string())
}

/// One participant's published rows plus the lookups every hit needs. A hit
/// names its note by slug and carries that note's outbound links; finding
/// either by scanning the snapshot made each hit cost O(notes + links).
struct SearchSnapshot {
    read: VaultSnapshotRead,
    note_by_slug: HashMap<String, usize>,
    /// Source slug to the indexes of the notes it links to, in link order.
    targets_by_source: HashMap<String, Vec<usize>>,
}

impl SearchSnapshot {
    fn new(read: VaultSnapshotRead) -> Self {
        let note_by_slug = read
            .notes
            .iter()
            .enumerate()
            .map(|(index, note)| (note.slug.clone(), index))
            .collect::<HashMap<_, _>>();
        let mut targets_by_source = HashMap::<String, Vec<usize>>::new();
        for link in &read.links {
            if let Some(&target) = note_by_slug.get(&link.target_slug) {
                targets_by_source
                    .entry(link.source_slug.clone())
                    .or_default()
                    .push(target);
            }
        }
        Self {
            read,
            note_by_slug,
            targets_by_source,
        }
    }

    fn note(&self, slug: &str) -> Option<&VaultSnapshotNote> {
        self.note_by_slug
            .get(slug)
            .map(|&index| &self.read.notes[index])
    }
}

/// Whether a semantic search selects demoted notes this generation holds no
/// vectors for. Only a selection that reaches a demoted note the Vault
/// actually has can be missing anything, so the stamp is read only then.
fn selected_demoted_layers_lack_vectors(
    conn: &rusqlite::Connection,
    vault_id: VaultId,
    read: &VaultSnapshotRead,
    selection: &LayerSelection,
) -> Result<bool, VaultReadError> {
    let selects_a_demoted_note = read
        .notes
        .iter()
        .any(|note| note.layer.is_some() && layer_matches(selection, note.layer.as_deref()));
    if !selects_a_demoted_note {
        return Ok(false);
    }
    SqliteCache::vault_snapshot_embeds_demoted_layers_on(conn, vault_id)
        .map(|embedded| !embedded)
        .map_err(|message| error(Some(vault_id), "search_unavailable", &message, true))
}

fn semantic_results(
    request: &VaultSearchRequest,
    cache: &SqliteCache,
    conn: &rusqlite::Connection,
    query_vector: &[f32],
    snapshots: &BTreeMap<VaultId, SearchSnapshot>,
) -> Result<Vec<VaultSearchResult>, VaultReadError> {
    // `limit` and `per_note_cap` are the caller's to check: it gates the
    // embedding on them, so a zero never reaches here.
    if snapshots.is_empty() {
        return Ok(Vec::new());
    }

    progressively_cap_results(request.limit, request.per_note_cap, |raw_k| {
        semantic_hits_with_vector(request, cache, conn, snapshots, query_vector, raw_k)
    })
}

/// The vec0 tables are declared without a `distance_metric`, so sqlite-vec
/// ranks by its default, L2. Every embedder returns unit vectors, for which
/// `L2² = 2 − 2·cos`, so this recovers the cosine similarity. `1 − L2`, the
/// formula this replaced, went negative — and clamped to exactly 0 — for every
/// hit at or below cosine 0.5, which is where most relevant sentence-embedding
/// matches sit.
pub(super) fn semantic_score(l2_distance: f32) -> f32 {
    (1.0 - l2_distance * l2_distance / 2.0).clamp(0.0, 1.0)
}

fn semantic_hits_with_vector(
    request: &VaultSearchRequest,
    cache: &SqliteCache,
    conn: &rusqlite::Connection,
    snapshots: &BTreeMap<VaultId, SearchSnapshot>,
    query_vector: &[f32],
    raw_k: usize,
) -> Result<Vec<VaultSearchResult>, VaultReadError> {
    if raw_k == 0 {
        return Ok(Vec::new());
    }
    let ids = snapshots.keys().copied().collect::<Vec<_>>();
    let hits = cache
        .vault_semantic_search_layered_with_vector(conn, &ids, query_vector, raw_k, &request.layers)
        .map_err(|message| error(None, "search_unavailable", &message, true))?;
    Ok(hits
        .into_iter()
        .filter_map(|hit| {
            let snapshot = snapshots.get(&hit.vault_id)?;
            let note = snapshot.note(&hit.note_slug)?;
            Some(result_for(
                hit.vault_id,
                snapshot,
                note,
                ResultDetails {
                    chunk_id: hit.chunk_id,
                    heading_path: hit.heading_path,
                    content: hit.content,
                    score: semantic_score(hit.distance),
                },
            ))
        })
        .collect())
}

/// One depth policy for both chunk-ranked modes: start from a window sized to
/// the request and the per-note cap, and enlarge it only while the cap leaves
/// the result short, never past [`MAX_RANKED_CANDIDATES`].
fn progressively_cap_results(
    limit: usize,
    per_note_cap: usize,
    mut fetch: impl FnMut(usize) -> Result<Vec<VaultSearchResult>, VaultReadError>,
) -> Result<Vec<VaultSearchResult>, VaultReadError> {
    let mut raw_k = limit
        .saturating_mul(per_note_cap.max(INITIAL_DIVERSITY_OVERFETCH))
        .min(MAX_RANKED_CANDIDATES);
    loop {
        let raw = fetch(raw_k)?;
        let raw_len = raw.len();
        let results = apply_per_note_cap(raw, per_note_cap, limit);
        if results.len() == limit || raw_len < raw_k || raw_k == MAX_RANKED_CANDIDATES {
            return Ok(results);
        }
        raw_k = raw_k.saturating_mul(2).min(MAX_RANKED_CANDIDATES);
    }
}

fn keyword_results(
    request: &VaultSearchRequest,
    cache: &SqliteCache,
    conn: &rusqlite::Connection,
    snapshots: &BTreeMap<VaultId, SearchSnapshot>,
) -> Result<Vec<VaultSearchResult>, VaultReadError> {
    if request.limit == 0 || request.per_note_cap == 0 || snapshots.is_empty() {
        return Ok(Vec::new());
    }
    progressively_cap_results(request.limit, request.per_note_cap, |raw_k| {
        keyword_hits(request, cache, conn, snapshots, raw_k)
    })
}

fn keyword_hits(
    request: &VaultSearchRequest,
    cache: &SqliteCache,
    conn: &rusqlite::Connection,
    snapshots: &BTreeMap<VaultId, SearchSnapshot>,
    raw_k: usize,
) -> Result<Vec<VaultSearchResult>, VaultReadError> {
    let ids = snapshots.keys().copied().collect::<Vec<_>>();
    let raw = cache
        .vault_fts_search_chunks(conn, &ids, &request.query, &request.layers, raw_k)
        .map_err(|message| error(None, "search_unavailable", &message, true))?;
    // The window is BM25-ordered, so its best hit is the query's best hit
    // whatever the window's size, and a hit's score does not move as the
    // window grows.
    let max = raw
        .iter()
        .map(|hit| hit.bm25.abs())
        .fold(f32::NEG_INFINITY, f32::max);
    let mut hits = Vec::new();
    for hit in raw {
        let Some(snapshot) = snapshots.get(&hit.vault_id) else {
            continue;
        };
        let Some(note) = snapshot.note(&hit.note_slug) else {
            continue;
        };
        let score = if max <= f32::EPSILON {
            1.0
        } else {
            (hit.bm25.abs() / max).clamp(0.0, 1.0)
        };
        hits.push(result_for(
            hit.vault_id,
            snapshot,
            note,
            ResultDetails {
                chunk_id: hit.chunk_id,
                heading_path: hit.heading_path,
                content: hit.content,
                score,
            },
        ));
    }
    hits.sort_by(rank_order);
    Ok(hits)
}

/// Tag matches carry no relevance: every one scores 1.0. Truncating one
/// path-ordered list across Vaults therefore let the Vault whose folders sort
/// first take the whole `limit` while the envelope still read complete. Each
/// matching Vault instead takes turns, in its own path order, so a Vault with
/// a match is left out only when `limit` is smaller than the number of Vaults
/// with matches. The chosen notes are then shown in path order.
fn tag_results(
    request: &VaultSearchRequest,
    snapshots: &BTreeMap<VaultId, SearchSnapshot>,
    tag: &str,
) -> Vec<VaultSearchResult> {
    let mut per_vault = snapshots
        .iter()
        .map(|(vault_id, snapshot)| {
            let mut matches = snapshot
                .read
                .notes
                .iter()
                .filter(|note| layer_matches(&request.layers, note.layer.as_deref()))
                .filter(|note| {
                    note.metadata.tags.iter().any(|candidate| {
                        candidate == tag
                            || candidate
                                .strip_prefix(tag)
                                .is_some_and(|tail| tail.starts_with('/'))
                    })
                })
                .collect::<Vec<_>>();
            matches.sort_by(|left, right| {
                left.relative_path
                    .cmp(&right.relative_path)
                    .then_with(|| left.slug.cmp(&right.slug))
            });
            (*vault_id, snapshot, matches.into_iter())
        })
        .collect::<Vec<_>>();

    let mut results = Vec::new();
    let mut exhausted = false;
    while results.len() < request.limit && !exhausted {
        exhausted = true;
        for (vault_id, snapshot, matches) in &mut per_vault {
            if results.len() == request.limit {
                break;
            }
            if let Some(note) = matches.next() {
                exhausted = false;
                results.push(result_for(
                    *vault_id,
                    snapshot,
                    note,
                    ResultDetails {
                        chunk_id: 0,
                        heading_path: None,
                        content: format!("Matched tag: #{tag}"),
                        score: 1.0,
                    },
                ));
            }
        }
    }
    results.sort_by(|left, right| {
        left.note_path
            .cmp(&right.note_path)
            .then_with(|| left.vault_id.cmp(&right.vault_id))
            .then_with(|| left.note_slug.cmp(&right.note_slug))
    });
    results
}

fn validate_named_layers<'a>(
    selection: &LayerSelection,
    snapshots: impl Iterator<Item = &'a VaultSnapshotRead>,
    some_participant_unavailable: bool,
) -> Result<(), VaultReadError> {
    let names = selection.named_layers();
    if names.is_empty() {
        return Ok(());
    }
    // A Vault with no readable snapshot (cold start, a cache rebuild, the
    // window before its first index) may be the one declaring the layer, and
    // nothing here can see its catalog. Rejecting the name would tell the
    // caller, non-retryably, that the layer does not exist; instead the search
    // runs over the readable Vaults and the unavailable participant makes the
    // envelope partial.
    if some_participant_unavailable {
        return Ok(());
    }
    // Each requested name is validated independently: a name is only
    // "absent" if it exists in no participant's declared layer catalog.
    // A name valid in one Vault and absent from another is expected, not an
    // error (layer selection applies per participant Vault). Existence comes
    // from each Vault's declared `.hatchdoor-layer` catalog, not from
    // current note counts, so a declared-but-currently-empty layer still
    // validates.
    let known: std::collections::BTreeSet<&str> = snapshots
        .flat_map(|snapshot| snapshot.layer_catalog.iter())
        .map(|info| info.name.as_str())
        .collect();
    let missing: Vec<&String> = names
        .iter()
        .filter(|name| !known.contains(name.as_str()))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(error(
            None,
            "invalid_layer_selection",
            &format!(
                "the requested named layer(s) are absent from every usable Vault: {}",
                missing
                    .iter()
                    .map(|name| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            false,
        ))
    }
}

struct ResultDetails {
    chunk_id: i64,
    heading_path: Option<String>,
    content: String,
    score: f32,
}

fn result_for(
    vault_id: VaultId,
    snapshot: &SearchSnapshot,
    note: &VaultSnapshotNote,
    details: ResultDetails,
) -> VaultSearchResult {
    let outbound_links = snapshot
        .targets_by_source
        .get(&note.slug)
        .into_iter()
        .flatten()
        .map(|&target| {
            let target = &snapshot.read.notes[target];
            OutboundLink {
                slug: target.slug.clone(),
                title: target.title.clone(),
            }
        })
        .collect();
    VaultSearchResult {
        vault_id,
        chunk_id: details.chunk_id,
        note_slug: note.slug.clone(),
        note_title: note.title.clone(),
        note_path: note.relative_path.clone(),
        heading_path: details.heading_path,
        content: details.content,
        score: details.score,
        layer: note.layer.clone(),
        outbound_links,
        // The empty `properties` object is the established wire shape, not an
        // omission; see the test that pins it.
        metadata: NoteMetadata {
            tags: note.metadata.tags.clone(),
            aliases: note.metadata.aliases.clone(),
            properties: serde_json::Value::Object(serde_json::Map::new()),
        },
    }
}

fn layer_matches(selection: &LayerSelection, layer: Option<&str>) -> bool {
    selection.is_all()
        || (layer.is_none() && selection.includes_default())
        || layer.is_some_and(|layer| selection.named_layers().iter().any(|name| name == layer))
}

fn apply_per_note_cap(
    raw: Vec<VaultSearchResult>,
    per_note_cap: usize,
    limit: usize,
) -> Vec<VaultSearchResult> {
    if per_note_cap == 0 || limit == 0 {
        return Vec::new();
    }
    let mut seen = BTreeMap::<(VaultId, String), usize>::new();
    let mut results = Vec::with_capacity(limit.min(raw.len()));
    for result in raw {
        let count = seen
            .entry((result.vault_id, result.note_slug.clone()))
            .or_default();
        if *count >= per_note_cap {
            continue;
        }
        *count += 1;
        results.push(result);
        if results.len() == limit {
            break;
        }
    }
    results
}

fn rank_order(left: &VaultSearchResult, right: &VaultSearchResult) -> Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.vault_id.cmp(&right.vault_id))
        .then_with(|| left.note_slug.cmp(&right.note_slug))
        .then_with(|| left.chunk_id.cmp(&right.chunk_id))
}

fn error(vault_id: Option<VaultId>, code: &str, message: &str, retryable: bool) -> VaultReadError {
    VaultReadError {
        code: code.to_string(),
        message: message.to_string(),
        vault_id,
        retryable,
    }
}

#[cfg(test)]
mod tests {
    use crate::people::VaultAccess;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::str::FromStr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Condvar, mpsc};
    use std::time::Duration;

    use tempfile::TempDir;
    use unicode_normalization::UnicodeNormalization;

    use crate::cache::SqliteCache;
    use crate::embed::{Embedder, StubEmbedder};
    use crate::search::{LayerSelection, SearchMode, SearchResponseMode};
    use crate::vault::{NoteMetadata, VaultIndex};
    use crate::vault_read::{VaultParticipantState, VaultScope};
    use crate::vault_registry::{NewVaultDefinition, VaultId, VaultRegistryStore, VaultSource};
    use crate::vault_runtime::VaultCollectionRuntime;

    use super::{VaultSearchCore, VaultSearchRequest, VaultSearchResult};

    #[derive(Default)]
    struct DominantNoteEmbedder {
        calls: AtomicUsize,
    }

    impl DominantNoteEmbedder {
        fn reset_calls(&self) {
            self.calls.store(0, Ordering::SeqCst);
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Embedder for DominantNoteEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(texts
                .iter()
                .map(|text| {
                    if text.contains("alpha") || text == "any query" {
                        vec![0.0; 384]
                    } else {
                        vec![1.0; 384]
                    }
                })
                .collect())
        }

        fn embedding_dim(&self) -> usize {
            384
        }

        fn identity(&self) -> String {
            "dominant-note-384".to_string()
        }

        fn token_count(&self, text: &str, _add_special_tokens: bool) -> Result<usize, String> {
            Ok(text.split_whitespace().count())
        }
    }

    struct Workspace {
        _directory: TempDir,
        cache: SqliteCache,
        vaults: VaultCollectionRuntime,
        vault_ids: Vec<VaultId>,
        vault_paths: Vec<std::path::PathBuf>,
    }

    fn workspace(vaults: &[(&str, &[(&str, &str)])]) -> Workspace {
        workspace_on(vaults, |_| SqliteCache::in_memory(384).expect("cache"))
    }

    /// The file-backed twin of [`workspace`]. Production opens the cache from
    /// a file, and only that source pools and accounts read connections, so an
    /// in-memory workspace cannot observe the reader ceiling at all.
    fn file_backed_workspace(vaults: &[(&str, &[(&str, &str)])]) -> Workspace {
        workspace_on(vaults, |directory| {
            SqliteCache::open(directory.join("cache.sqlite3"), 384).expect("file cache")
        })
    }

    fn workspace_on(
        vaults: &[(&str, &[(&str, &str)])],
        open_cache: impl FnOnce(&Path) -> SqliteCache,
    ) -> Workspace {
        let directory = tempfile::tempdir().expect("tempdir");
        let store = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let cache = open_cache(directory.path());
        let runtime = VaultCollectionRuntime::new();
        let mut revision = 0;
        let mut registry = None;
        let mut vault_ids = Vec::new();
        let mut paths = Vec::new();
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
            vault_ids.push(
                next.definitions()
                    .find(|definition| definition.name() == *name)
                    .expect("new definition")
                    .vault_id(),
            );
            paths.push(path);
            registry = Some(next);
        }
        let registry = registry.unwrap_or_else(|| match store.load().expect("load registry") {
            crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
            crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("unexpected recovery"),
        });
        runtime.reconcile(&store, &registry);
        let embedder = StubEmbedder::new(384);
        for (vault_id, path) in vault_ids.iter().zip(&paths) {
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
            vault_paths: paths,
        }
    }

    fn write_files(root: &Path, files: &[(&str, &str)]) {
        for (path, contents) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
            std::fs::write(path, contents).expect("write note");
        }
    }

    /// Keyword search finds a word inside a CJK sentence, a decomposed Hangul
    /// note from a composed query, and other scripts as before (#634).
    #[test]
    fn keyword_search_finds_words_inside_cjk_sentences_and_decomposed_hangul() {
        let hangul = "# 한국어 노트\n\n한글 자모가 조합된 본문입니다."
            .nfd()
            .collect::<String>();
        let files: &[(&str, &str)] = &[
            (
                "日本語のノート.md",
                "# 日本語のノート\n\nひらがな、カタカナ、漢字が混ざった本文です。",
            ),
            ("中文笔记.md", "# 中文笔记\n\n简体中文正文，包含标点符号。"),
            ("Hangul.md", &hangul),
            ("Thai.md", "# บันทึก\n\nภาษาไทยไม่มีการเว้นวรรคระหว่างคำ"),
            (
                "Cyrillic.md",
                "# Русская заметка\n\nКириллица, включая ё и щ.",
            ),
            ("Arabic.md", "# ملاحظة عربية\n\nرابط داخل فقرة عربية."),
            ("Latin.md", "# Café\n\nThe well-known café serves espresso."),
        ];
        let workspace = workspace(&[("Pathological", files)]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let titles = |query: &str| {
            let mut search = request(VaultScope::All, query);
            search.mode = SearchMode::Keyword;
            core.search(search)
                .expect("keyword search")
                .data
                .results
                .into_iter()
                .map(|hit| hit.note_title)
                .collect::<Vec<_>>()
        };
        for (query, title) in [
            ("日本語", "日本語のノート"),
            ("本文", "日本語のノート"),
            ("漢字", "日本語のノート"),
            ("中文", "中文笔记"),
            ("笔记", "中文笔记"),
            ("한국어", "Hangul"),
            ("조합된", "Hangul"),
            ("ภาษาไทย", "Thai"),
            ("เว้นวรรค", "Thai"),
            ("Кириллица", "Cyrillic"),
            ("ё", "Cyrillic"),
            ("عربية", "Arabic"),
            ("cafe", "Latin"),
            ("well-known", "Latin"),
        ] {
            assert_eq!(titles(query), [title], "{query}");
        }
        assert!(
            titles("本文字").is_empty(),
            "a phrase, not any of its pairs"
        );
    }

    #[test]
    fn repeated_keyword_searches_leave_tree_and_statistics_readers_available() {
        let content = format!("# Home\n{}", "word ".repeat(8_000));
        let workspace = file_backed_workspace(&[("Pathological", &[("Home.md", &content)])]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let mut single = request(VaultScope::All, "word");
        single.mode = SearchMode::Keyword;
        let expected = core.search(single.clone()).unwrap().data.results;
        let mut repeated = single;
        repeated.query = "word ".repeat(1_100);
        // Each search meets the test thread while it still holds its pinned
        // reader, so the tree and statistics reads below start with all four
        // searches in flight and every reader slot taken.
        let in_flight = Arc::new(std::sync::Barrier::new(5));
        let hook_barrier = in_flight.clone();
        let held = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        )
        .with_after_snapshot_read_hook(Arc::new(move || {
            hook_barrier.wait();
        }));
        let start = std::time::Instant::now();
        std::thread::scope(|scope| {
            let queries = (0..4)
                .map(|_| scope.spawn(|| held.search(repeated.clone())))
                .collect::<Vec<_>>();
            in_flight.wait();
            let reads = crate::vault_read::VaultReadCore::new(
                &workspace.cache,
                &workspace.vaults,
                VaultAccess::to_everything(),
            );
            assert_eq!(
                reads
                    .trees(VaultScope::All, Default::default())
                    .unwrap()
                    .data
                    .len(),
                1
            );
            assert_eq!(
                reads.statistics(VaultScope::All).unwrap().data[0].note_count,
                1
            );
            for query in queries {
                let hits = query.join().unwrap().unwrap().data.results;
                assert_eq!(
                    serde_json::to_value(hits).unwrap(),
                    serde_json::to_value(&expected).unwrap()
                );
            }
        });
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn keyword_deadline_interrupts_work_and_does_not_poison_the_next_reader() {
        let workspace = file_backed_workspace(&[("First", &[("Home.md", "# Home\nword")])]);
        let embedder = StubEmbedder::new(384);
        let mut query = request(VaultScope::All, "word");
        query.mode = SearchMode::Keyword;
        let delayed = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        )
        .with_after_snapshot_read_hook(Arc::new(|| {
            std::thread::sleep(Duration::from_secs(1));
        }));
        let failure = delayed
            .search(query.clone())
            .expect_err("deadline must interrupt SQLite");
        assert!(failure.message.contains("time limit"), "{failure:?}");
        let response = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        )
        .search(query)
        .expect("a returned connection must have no expired handler");
        assert_eq!(response.data.results.len(), 1);
    }

    /// A browser answers one typed query with several overlapping requests,
    /// and the sidebar adds its own. More of those than the cache has reader
    /// slots must queue for a slot, not collect a 503.
    #[test]
    fn concurrent_searches_past_the_reader_ceiling_queue_rather_than_fail() {
        let workspace = file_backed_workspace(&[
            ("First", &[("Home.md", "# Home\n\nzeno needle")]),
            ("Second", &[("Home.md", "# Home\n\nzeno needle")]),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        // One search at a time. A slot dropped on the floor would push this
        // above zero and never come back down.
        for round in 0..10 {
            core.search(request(VaultScope::All, "zeno"))
                .expect("sequential search");
            assert_eq!(
                workspace.cache.active_read_leases(),
                0,
                "a search must return its reader slot; {round} rounds in, it had not"
            );
        }

        // Search-as-you-type plus the sidebar's tree and recent calls put
        // well over four reads in flight at once. Each one must come back with
        // its results, so a search that failed for some unrelated reason
        // cannot pass this as though it had been served.
        for concurrency in [2_usize, 4, 6, 8] {
            std::thread::scope(|scope| {
                let searches = (0..concurrency)
                    .map(|_| scope.spawn(|| core.search(request(VaultScope::All, "zeno"))))
                    .collect::<Vec<_>>();
                for search in searches {
                    let hits = search
                        .join()
                        .expect("search thread")
                        .unwrap_or_else(|error| {
                            panic!(
                                "{concurrency} concurrent searches must all be served: {error:?}"
                            )
                        });
                    assert_eq!(
                        hits.data.results.len(),
                        2,
                        "a served search must still return both Vaults' matches"
                    );
                }
            });
        }
    }

    /// Every production embedder runs inference behind its own `Mutex`, so
    /// concurrent semantic searches queue on it one at a time. A search that
    /// took its reader slot first would pin that slot for the whole wait while
    /// touching no database at all, and four typed-ahead searches were enough
    /// to starve an unrelated `/tree` or `/recent` read.
    #[test]
    fn a_search_holds_no_reader_slot_while_the_embedder_serializes() {
        let workspace =
            file_backed_workspace(&[("First", &[("Home.md", "# Home\n\nzeno needle")])]);
        let (arrived_tx, arrived_rx) = mpsc::channel();
        let release = Arc::new((std::sync::Mutex::new(false), Condvar::new()));
        let embedder = SerializedSlowEmbedder {
            inner: StubEmbedder::new(384),
            model: std::sync::Mutex::new(()),
            arrived: arrived_tx,
            release: release.clone(),
        };
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        std::thread::scope(|scope| {
            let searches = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let mut semantic = request(VaultScope::All, "zeno");
                        semantic.mode = SearchMode::Semantic;
                        core.search(semantic)
                    })
                })
                .collect::<Vec<_>>();

            // Hold every search inside the embedder at once, the state four
            // typed-ahead queries reach in production. A search that never
            // arrives fails here rather than hanging the test.
            for index in 0..4 {
                arrived_rx
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| panic!("search {index} never reached the embedder"));
            }
            // The lease count is the assertion that isolates this from the
            // reader queue: with a slot held across inference the sidebar read
            // would merely be delayed until one search finished, and a test
            // that only checked `is_ok` would pass on the queue alone.
            let held = workspace.cache.active_read_leases();
            let sidebar = workspace
                .cache
                .snapshot_note_content(workspace.vault_ids[0], "home");

            let (released, wake) = &*release;
            *released
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
            wake.notify_all();

            for search in searches {
                search
                    .join()
                    .expect("search thread")
                    .expect("a search held behind the embedder must still complete");
            }
            assert_eq!(
                held, 0,
                "four searches inside the embedder must hold no reader slot between them"
            );
            assert!(
                sidebar.is_ok(),
                "an unrelated read was starved by searches waiting on the embedder: {:?}",
                sidebar.err()
            );
        });
    }

    /// Stands in for the production embedders, which all wrap inference in a
    /// `Mutex` (see `fastembed_embedder.rs`). Announces each arrival and then
    /// parks until the test releases it, so every caller can be held inside
    /// inference at once.
    struct SerializedSlowEmbedder {
        inner: StubEmbedder,
        model: std::sync::Mutex<()>,
        arrived: mpsc::Sender<()>,
        release: Arc<(std::sync::Mutex<bool>, Condvar)>,
    }

    impl Embedder for SerializedSlowEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.arrived.send(()).expect("announce arrival");
            let (released, wake) = &*self.release;
            let mut parked = released
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            // Bounded so a failing assertion ends the test rather than
            // leaving these threads parked for the scope to join forever.
            while !*parked {
                let (next, wait) = wake
                    .wait_timeout(parked, Duration::from_secs(5))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                parked = next;
                if wait.timed_out() {
                    break;
                }
            }
            drop(parked);
            let _inference = self
                .model
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.inner.embed(texts)
        }

        fn embedding_dim(&self) -> usize {
            self.inner.embedding_dim()
        }

        fn identity(&self) -> String {
            self.inner.identity()
        }

        fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String> {
            self.inner.token_count(text, add_special_tokens)
        }
    }

    fn request(scope: VaultScope, query: &str) -> VaultSearchRequest {
        VaultSearchRequest {
            scope,
            query: query.to_string(),
            mode: SearchMode::Keyword,
            limit: 10,
            per_note_cap: 1,
            layers: LayerSelection::default_surface(),
        }
    }

    /// A structure-only Vault has chunk text but no vectors. Semantic search
    /// must name it rather than let the per-chunk vector check drop it in
    /// silence, which a caller reads as "this Vault has no matches" instead of
    /// "this Vault has not been embedded yet".
    #[test]
    fn semantic_search_reports_a_vectorless_vault_instead_of_dropping_it_silently() {
        let workspace = workspace(&[("Alpha", &[("Home.md", "# Home\n\nneedle body")])]);
        let embedder = StubEmbedder::new(384);
        let vault_id = workspace.vault_ids[0];
        // Re-publish as structure-only, the state between a first index's two
        // passes.
        workspace
            .cache
            .disconnect_vault_snapshot(vault_id)
            .expect("drop the searchable generation");
        workspace
            .cache
            .publish_vault_structure_snapshot(
                vault_id,
                &VaultIndex::build(&workspace.vault_paths[0]).expect("index"),
                &embedder,
                true,
            )
            .expect("publish structure-only snapshot");

        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let semantic = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                ..request(VaultScope::All, "needle")
            })
            .expect("semantic search");

        assert_eq!(
            semantic.participants[0].state,
            VaultParticipantState::NotSearchable
        );
        assert!(
            semantic.partial,
            "a projection missing a Vault's semantic contribution is partial"
        );

        // Keyword search reads the same structural rows and is unaffected.
        let keyword = core
            .search(request(VaultScope::All, "needle"))
            .expect("keyword search");
        assert_eq!(keyword.participants[0].state, VaultParticipantState::Fresh);
        assert!(!keyword.partial);
        assert_eq!(keyword.data.results.len(), 1);
    }

    #[test]
    fn global_keyword_search_keeps_duplicate_slugs_vault_qualified_and_honours_one_scope() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "# Home\n\nshared term")]),
            ("Second", &[("Home.md", "# Home\n\nshared term")]),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        let all = core
            .search(request(VaultScope::All, "shared"))
            .expect("all search");
        assert_eq!(all.data.results.len(), 2);
        let mut expected = workspace.vault_ids.clone();
        expected.sort();
        assert_eq!(
            all.data
                .results
                .iter()
                .map(|result| result.vault_id)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            all.data
                .results
                .iter()
                .all(|result| result.note_slug == "home")
        );

        let one = core
            .search(request(VaultScope::One(workspace.vault_ids[1]), "shared"))
            .expect("one search");
        assert_eq!(one.data.results.len(), 1);
        assert_eq!(one.data.results[0].vault_id, workspace.vault_ids[1]);
    }

    #[test]
    fn semantic_search_overfetches_to_fill_requested_distinct_notes() {
        // Alpha's chunks rank ahead of Bravo's deterministic vector. More than
        // the former fixed raw window (limit * 4 = 8) therefore contains only
        // Alpha and the per-note cap leaves the caller short.
        // The VaultSearchCore seam must backfill enough candidates to surface
        // Bravo as the requested second distinct note.
        let alpha = format!("# Alpha\n\n{}", "alpha ".repeat(9_000));
        let workspace = workspace(&[(
            "Only",
            &[("alpha.md", &alpha), ("bravo.md", "# Bravo\n\nbravo")],
        )]);
        let embedder = DominantNoteEmbedder::default();
        workspace
            .cache
            .replace_vault_snapshot(
                workspace.vault_ids[0],
                &VaultIndex::build(&workspace.vault_paths[0]).expect("index"),
                &embedder,
            )
            .expect("publish deterministic vectors");
        embedder.reset_calls();
        let alpha_chunks: i64 = workspace
            .cache
            .connection()
            .expect("connection")
            .query_row(
                "SELECT COUNT(*) FROM vault_chunks WHERE note_slug = 'alpha'",
                [],
                |row| row.get(0),
            )
            .expect("count alpha chunks");
        assert!(
            alpha_chunks > 8,
            "fixture must exceed the former fixed raw candidate window"
        );
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        let response = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                limit: 2,
                per_note_cap: 1,
                ..request(VaultScope::One(workspace.vault_ids[0]), "any query")
            })
            .expect("semantic search");

        assert_eq!(
            response
                .data
                .results
                .iter()
                .map(|result| result.note_slug.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "bravo"]
        );
        assert_eq!(
            embedder.calls(),
            1,
            "one semantic request must embed its query once across progressive KNN windows"
        );
    }

    #[test]
    fn semantic_candidate_ceiling_returns_the_best_available_partial_set() {
        // This isolates bounded candidate selection from the KNN implementation:
        // 201 Alpha chunks precede Bravo, but 200 is the explicit ceiling.
        let vault_id =
            VaultId::from_str("018f47a0-7768-4d0c-8da3-5aa28d1c31c7").expect("known Vault ID");
        let result = |note_slug: &str, chunk_id| VaultSearchResult {
            vault_id,
            chunk_id,
            note_slug: note_slug.to_string(),
            note_title: note_slug.to_string(),
            note_path: format!("{note_slug}.md"),
            heading_path: None,
            content: String::new(),
            score: 1.0,
            layer: None,
            outbound_links: Vec::new(),
            metadata: NoteMetadata::default(),
        };
        let mut candidates = (0..201)
            .map(|chunk_id| result("alpha", chunk_id))
            .collect::<Vec<_>>();
        candidates.push(result("bravo", 201));
        let mut requested_depths = Vec::new();

        let results = super::progressively_cap_results(2, 1, |raw_k| {
            requested_depths.push(raw_k);
            Ok(candidates[..raw_k.min(candidates.len())].to_vec())
        })
        .expect("bounded selection");

        assert_eq!(requested_depths, vec![8, 16, 32, 64, 128, 200]);
        assert_eq!(
            results
                .iter()
                .map(|result| result.note_slug.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha"]
        );
    }

    #[test]
    fn keyword_search_keeps_metadata_and_hits_in_one_published_generation() {
        let workspace = workspace(&[("Only", &[("Home.md", "# Old title\n\nneedle old")])]);
        let vault_id = workspace.vault_ids[0];
        let cache = SqliteCache::open(workspace._directory.path().join("concurrent.sqlite3"), 384)
            .expect("file-backed cache");
        cache
            .replace_vault_snapshot(
                vault_id,
                &VaultIndex::build(&workspace.vault_paths[0]).expect("old index"),
                &StubEmbedder::new(384),
            )
            .expect("publish old generation");
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let hook = Arc::new({
            let entered = entered.clone();
            let release = release.clone();
            move || {
                entered.wait();
                release.wait();
            }
        });

        std::thread::scope(|scope| {
            let search = scope.spawn(|| {
                let embedder = StubEmbedder::new(384);
                VaultSearchCore::new(
                    &cache,
                    &workspace.vaults,
                    &embedder,
                    VaultAccess::to_everything(),
                )
                .with_after_snapshot_read_hook(hook)
                .search(request(VaultScope::One(vault_id), "needle"))
                .expect("search")
            });
            entered.wait();
            write_files(
                &workspace.vault_paths[0],
                &[("Home.md", "# New title\n\nneedle new")],
            );
            cache
                .replace_vault_snapshot(
                    vault_id,
                    &VaultIndex::build(&workspace.vault_paths[0]).expect("new index"),
                    &StubEmbedder::new(384),
                )
                .expect("publish new generation");
            release.wait();
            let response = search.join().expect("search thread");
            assert_eq!(response.data.results.len(), 1);
            assert_eq!(response.data.results[0].note_title, "Home");
            assert!(response.data.results[0].content.contains("needle old"));
        });
    }

    #[test]
    fn named_layers_are_independent_per_vault_and_absent_everywhere_is_an_error() {
        let workspace = workspace(&[
            (
                "Layered",
                &[
                    ("sources/.hatchdoor-layer", "sources"),
                    ("sources/Clipping.md", "# Clipping\n\nneedle"),
                ],
            ),
            ("Plain", &[("Home.md", "# Home\n\nneedle")]),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (sources, warnings) =
            LayerSelection::parse(&["sources".to_string()], &["sources".to_string()]);
        assert!(warnings.is_empty());

        let selected = core
            .search(VaultSearchRequest {
                layers: sources,
                ..request(VaultScope::All, "needle")
            })
            .expect("selected layer search");
        assert_eq!(selected.data.results.len(), 1);
        assert_eq!(selected.data.results[0].vault_id, workspace.vault_ids[0]);
        assert!(
            selected
                .participants
                .iter()
                .all(|participant| participant.state == VaultParticipantState::Fresh)
        );

        let (missing, _) =
            LayerSelection::parse(&["missing".to_string()], &["missing".to_string()]);
        let error = core
            .search(VaultSearchRequest {
                layers: missing,
                ..request(VaultScope::All, "needle")
            })
            .expect_err("globally absent named layer must fail");
        assert_eq!(error.code, "invalid_layer_selection");
    }

    #[test]
    fn one_absent_named_layer_fails_even_when_another_requested_name_exists() {
        // Regression for #93: validation must check each requested name
        // independently. A single existential OR across all requested names
        // and all notes let `sources,ghost` succeed whenever `sources` alone
        // existed anywhere, silently swallowing the absent `ghost` layer.
        let workspace = workspace(&[
            (
                "Layered",
                &[
                    ("sources/.hatchdoor-layer", "sources"),
                    ("sources/Clipping.md", "# Clipping\n\nneedle"),
                ],
            ),
            ("Plain", &[("Home.md", "# Home\n\nneedle")]),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (selection, warnings) = LayerSelection::parse(
            &["sources".to_string(), "ghost".to_string()],
            &["sources".to_string(), "ghost".to_string()],
        );
        assert!(warnings.is_empty());

        let error = core
            .search(VaultSearchRequest {
                layers: selection,
                ..request(VaultScope::All, "needle")
            })
            .expect_err("a request naming one existent and one globally absent layer must fail");
        assert_eq!(error.code, "invalid_layer_selection");
    }

    #[test]
    fn a_declared_layer_with_currently_no_notes_is_a_valid_selection() {
        // Regression for #93: layer existence must come from the declared
        // `.hatchdoor-layer` catalog, not be inferred from note counts. A
        // layer marker with zero notes classified under it today must still
        // validate, not be wrongly rejected as nonexistent.
        let workspace = workspace(&[(
            "Layered",
            &[
                ("archive/.hatchdoor-layer", "archive"),
                ("Home.md", "# Home\n\nneedle"),
            ],
        )]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (selection, warnings) =
            LayerSelection::parse(&["archive".to_string()], &["archive".to_string()]);
        assert!(warnings.is_empty());

        let response = core
            .search(VaultSearchRequest {
                layers: selection,
                ..request(VaultScope::All, "needle")
            })
            .expect("a declared but currently empty layer must be a valid selection");
        assert!(response.data.results.is_empty());
    }

    #[test]
    fn semantic_search_ranks_one_global_window_and_stale_participants_keep_their_rank() {
        let workspace = workspace(&[
            ("First", &[("Home.md", "# Home\n\nsemantic needle")]),
            ("Second", &[("Home.md", "# Home\n\nsemantic needle")]),
        ]);
        let stale_index = VaultIndex::build(&workspace.vault_paths[1]).expect("stale index");
        std::fs::remove_file(workspace.vault_paths[1].join("Home.md")).expect("break reindex");
        workspace
            .cache
            .replace_vault_snapshot(
                workspace.vault_ids[1],
                &stale_index,
                &StubEmbedder::new(384),
            )
            .expect_err("failed refresh keeps the prior snapshot stale");

        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let response = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                ..request(VaultScope::All, "semantic needle")
            })
            .expect("semantic search");
        assert_eq!(response.data.results.len(), 2);
        assert!(response.partial);
        assert!(
            response
                .participants
                .iter()
                .any(|participant| participant.vault_id == workspace.vault_ids[1]
                    && participant.state == VaultParticipantState::Stale)
        );
        assert!(
            response
                .data
                .results
                .iter()
                .any(|result| result.vault_id == workspace.vault_ids[1])
        );
    }

    /// Search results have never carried a note's frontmatter properties: the
    /// projection was always handed an empty selection, so `properties` has
    /// always serialized as an empty object. That empty object is part of the
    /// wire shape, so it must survive the projection's removal rather than
    /// becoming a missing field, a null, or the note's actual properties.
    ///
    /// Every mode is checked even though one function shapes them all: that
    /// sharing is exactly what a later change could quietly undo.
    #[test]
    fn a_search_result_serializes_its_metadata_with_an_empty_properties_object() {
        let workspace = workspace(&[(
            "Only",
            &[(
                "Home.md",
                "---\ntags: [topic/sub]\naliases: [Homepage]\nstatus: draft\n---\n# Home\n\nneedle body",
            )],
        )]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let expected = serde_json::json!({
            "tags": ["topic/sub"],
            "aliases": ["Homepage"],
            "properties": {},
        });

        for (mode, query) in [
            (SearchMode::Keyword, "needle"),
            (SearchMode::Semantic, "needle"),
            // A tag query answers from structural rows rather than chunks, so
            // it reaches the shared result shaping by its own route.
            (SearchMode::Semantic, "#topic"),
        ] {
            let response = core
                .search(VaultSearchRequest {
                    mode,
                    ..request(VaultScope::All, query)
                })
                .unwrap_or_else(|error| panic!("search {query:?}: {error:?}"));

            assert_eq!(response.data.results.len(), 1, "search {query:?}");
            let serialized =
                serde_json::to_value(&response.data.results[0]).expect("serialize result");
            assert_eq!(
                serialized["metadata"], expected,
                "search {query:?} keeps its tags and aliases and an empty properties object"
            );
        }
    }

    /// A `#tag` query runs as a tag match whatever mode it asked for, so its
    /// response says `tag` rather than echoing a ranking that never ran (#354).
    /// Anything that fails the shorthand parse keeps the requested mode.
    #[test]
    fn response_reports_the_mode_that_actually_ran() {
        let workspace = workspace(&[(
            "Alpha",
            &[("Home.md", "---\ntags: [topic]\n---\n# Home\n\nneedle body")],
        )]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        for (mode, query, expected) in [
            (SearchMode::Semantic, "#topic", SearchResponseMode::Tag),
            (SearchMode::Keyword, "#topic", SearchResponseMode::Tag),
            (SearchMode::Semantic, "needle", SearchResponseMode::Semantic),
            (SearchMode::Keyword, "needle", SearchResponseMode::Keyword),
            (SearchMode::Semantic, "#", SearchResponseMode::Semantic),
            (SearchMode::Keyword, "#", SearchResponseMode::Keyword),
            (
                SearchMode::Semantic,
                "#topic needle",
                SearchResponseMode::Semantic,
            ),
            (
                SearchMode::Keyword,
                "#topic needle",
                SearchResponseMode::Keyword,
            ),
        ] {
            let response = core
                .search(VaultSearchRequest {
                    mode,
                    ..request(VaultScope::All, query)
                })
                .unwrap_or_else(|error| panic!("search {query:?} as {mode:?}: {error:?}"));
            assert_eq!(response.data.mode, expected, "search {query:?} as {mode:?}");
        }
    }

    #[test]
    fn response_mode_serializes_lower_case_like_the_request_mode() {
        for (mode, wire) in [
            (SearchResponseMode::Semantic, "semantic"),
            (SearchResponseMode::Keyword, "keyword"),
            (SearchResponseMode::Tag, "tag"),
        ] {
            assert_eq!(serde_json::to_value(mode).expect("serialize mode"), wire);
        }
    }

    #[test]
    fn tag_shorthand_is_vault_qualified_path_ordered_and_ignores_the_chunk_cap() {
        let workspace = workspace(&[
            (
                "First",
                &[("zeta.md", "---\ntags: [topic/sub]\n---\n# Zeta")],
            ),
            (
                "Second",
                &[("alpha.md", "---\ntags: [topic/sub]\n---\n# Alpha")],
            ),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let response = core
            .search(VaultSearchRequest {
                per_note_cap: 0,
                ..request(VaultScope::All, "#topic")
            })
            .expect("tag shorthand");
        assert_eq!(response.data.results.len(), 2);
        assert_eq!(response.data.results[0].note_path, "alpha");
        assert_eq!(response.data.results[1].note_path, "zeta");
        assert!(
            response
                .data
                .results
                .iter()
                .all(|result| result.chunk_id == 0)
        );
    }

    /// Places each document at a chosen cosine similarity to the query, so a
    /// test can say what score a hit must carry rather than only its order.
    struct CosineEmbedder;

    impl CosineEmbedder {
        fn unit_at(cosine: f32) -> Vec<f32> {
            let mut vector = vec![0.0; 384];
            vector[0] = cosine;
            vector[1] = (1.0 - cosine * cosine).sqrt();
            vector
        }
    }

    impl Embedder for CosineEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            Ok(texts
                .iter()
                .map(|text| {
                    if text.contains("nearby") {
                        Self::unit_at(0.6)
                    } else if text.contains("faraway") {
                        Self::unit_at(0.3)
                    } else {
                        Self::unit_at(1.0)
                    }
                })
                .collect())
        }

        fn embedding_dim(&self) -> usize {
            384
        }

        fn identity(&self) -> String {
            "cosine-384".to_string()
        }

        fn token_count(&self, text: &str, _add_special_tokens: bool) -> Result<usize, String> {
            Ok(text.split_whitespace().count())
        }
    }

    /// The vec0 distance is L2, and `1 - L2` clamps every hit at or below
    /// cosine 0.5 to exactly 0.0. A clearly related chunk must score near its
    /// similarity, and a less related one lower but still above zero.
    #[test]
    fn semantic_scores_follow_cosine_similarity_and_stay_nonzero_for_near_matches() {
        let workspace = workspace(&[(
            "Only",
            &[
                ("Near.md", "# Near\n\nnearby text"),
                ("Far.md", "# Far\n\nfaraway text"),
            ],
        )]);
        let embedder = CosineEmbedder;
        workspace
            .cache
            .replace_vault_snapshot(
                workspace.vault_ids[0],
                &VaultIndex::build(&workspace.vault_paths[0]).expect("index"),
                &embedder,
            )
            .expect("republish with controlled vectors");
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let response = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                ..request(VaultScope::All, "probe")
            })
            .expect("semantic search");
        let score = |slug: &str| {
            response
                .data
                .results
                .iter()
                .find(|result| result.note_slug == slug)
                .unwrap_or_else(|| panic!("{slug} is a hit"))
                .score
        };

        assert!(
            (score("near") - 0.6).abs() < 1e-3,
            "a cosine-0.6 chunk scores its similarity, got {}",
            score("near")
        );
        assert!(
            (score("far") - 0.3).abs() < 1e-3,
            "a cosine-0.3 chunk scores its similarity, got {}",
            score("far")
        );
        assert_eq!(response.data.results[0].note_slug, "near");
    }

    /// The keyword path must bound its candidate window the way the semantic
    /// one does, and still fill the request past a per-note cap.
    #[test]
    fn keyword_search_fills_the_limit_from_a_bounded_window_past_the_per_note_cap() {
        let long_note = (0..40)
            .map(|section| format!("## Part {section}\n\n{}", "common word here. ".repeat(60)))
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut files = vec![("Big.md".to_string(), format!("# Big\n\n{long_note}"))];
        for index in 0..6 {
            files.push((format!("Small{index}.md"), "# Small\n\ncommon".to_string()));
        }
        let files = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect::<Vec<_>>();
        let workspace = workspace(&[("Only", &files)]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        let response = core
            .search(VaultSearchRequest {
                limit: 5,
                ..request(VaultScope::All, "common")
            })
            .expect("keyword search");
        let slugs = response
            .data
            .results
            .iter()
            .map(|result| result.note_slug.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(response.data.results.len(), 5);
        assert_eq!(slugs.len(), 5, "one hit per note under a cap of one");
        assert!(
            response
                .data
                .results
                .windows(2)
                .all(|pair| pair[0].score >= pair[1].score),
            "keyword hits stay in relevance order"
        );
    }

    /// Search never returns frontmatter properties, so it must not read them:
    /// a note row whose stored frontmatter JSON cannot be parsed would
    /// otherwise fail every search over its Vault.
    #[test]
    fn search_does_not_parse_frontmatter_it_never_returns() {
        let workspace = workspace(&[(
            "Only",
            &[("Home.md", "---\nstatus: draft\n---\n# Home\n\nneedle body")],
        )]);
        workspace
            .cache
            .connection()
            .expect("writer")
            .execute("UPDATE vault_notes SET frontmatter_json = 'not json'", [])
            .expect("corrupt the stored frontmatter");
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        for (mode, query) in [
            (SearchMode::Keyword, "needle"),
            (SearchMode::Semantic, "needle"),
            (SearchMode::Keyword, "#missing"),
        ] {
            let response = core
                .search(VaultSearchRequest {
                    mode,
                    ..request(VaultScope::All, query)
                })
                .unwrap_or_else(|error| panic!("search {query:?}: {error:?}"));
            // An `all` read turns a snapshot read error into an unavailable
            // participant, so the state is where a frontmatter parse shows.
            assert_eq!(
                response.participants[0].state,
                VaultParticipantState::Fresh,
                "search {query:?} read the frontmatter it never returns"
            );
        }
    }

    /// Tag hits all score 1.0, so truncating one path-ordered list let the
    /// Vault whose folders sort first take every slot while the envelope read
    /// complete. Each Vault with a match keeps a share of the limit.
    #[test]
    fn tag_shorthand_across_vaults_gives_every_matching_vault_a_share_of_the_limit() {
        let tagged = "---\ntags: [topic]\n---\n# Note";
        let workspace = workspace(&[
            (
                "Early",
                &[("a1.md", tagged), ("a2.md", tagged), ("a3.md", tagged)],
            ),
            (
                "Late",
                &[("z1.md", tagged), ("z2.md", tagged), ("z3.md", tagged)],
            ),
        ]);
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        let response = core
            .search(VaultSearchRequest {
                limit: 2,
                ..request(VaultScope::All, "#topic")
            })
            .expect("tag shorthand");
        let paths = response
            .data
            .results
            .iter()
            .map(|result| result.note_path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            ["a1", "z1"],
            "each Vault's first match, in path order"
        );
        assert!(!response.partial);

        let response = core
            .search(VaultSearchRequest {
                limit: 5,
                ..request(VaultScope::All, "#topic")
            })
            .expect("tag shorthand");
        let paths = response
            .data
            .results
            .iter()
            .map(|result| result.note_path.as_str())
            .collect::<Vec<_>>();
        // Turns run in Vault-ID order, so which Vault gets the odd slot is
        // arbitrary; that neither takes more than one slot over the other is
        // not.
        assert_eq!(paths.len(), 5);
        let early = paths.iter().filter(|path| path.starts_with('a')).count();
        assert!(
            early == 2 || early == 3,
            "the limit is shared between Vaults, got {paths:?}"
        );
        assert!(paths.is_sorted(), "results are shown in path order");
    }

    /// The Vault declaring a layer may have no readable snapshot yet (cold
    /// start, a cache rebuild). Its catalog is invisible then, so the name
    /// cannot be judged absent: the search degrades to a partial envelope
    /// instead of a non-retryable `invalid_layer_selection`.
    #[test]
    fn a_named_layer_over_an_unavailable_declaring_vault_degrades_to_participants() {
        let workspace = workspace(&[
            (
                "Layered",
                &[
                    ("sources/.hatchdoor-layer", "sources"),
                    ("sources/Clipping.md", "# Clipping\n\nneedle"),
                ],
            ),
            ("Plain", &[("Home.md", "# Home\n\nneedle")]),
        ]);
        workspace
            .cache
            .disconnect_vault_snapshot(workspace.vault_ids[0])
            .expect("drop the declaring Vault's snapshot");
        let embedder = StubEmbedder::new(384);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (sources, _) =
            LayerSelection::parse(&["sources".to_string()], &["sources".to_string()]);

        for mode in [SearchMode::Keyword, SearchMode::Semantic] {
            let response = core
                .search(VaultSearchRequest {
                    mode,
                    layers: sources.clone(),
                    ..request(VaultScope::All, "needle")
                })
                .expect("an unreadable declaring Vault degrades rather than failing whole");
            assert!(response.partial);
            assert!(response.data.results.is_empty());
            assert!(response.participants.iter().any(|participant| {
                participant.vault_id == workspace.vault_ids[0]
                    && participant.state == VaultParticipantState::Unavailable
            }));
        }
    }

    /// A structure-only generation whose embedding pass then failed is stale
    /// and vectorless at once. For a semantic search the vectorless axis is
    /// the one that matters: "stale" would say the Vault answered.
    #[test]
    fn a_stale_vectorless_vault_reports_not_searchable_for_semantic_search() {
        let workspace = workspace(&[("Alpha", &[("Home.md", "# Home\n\nneedle body")])]);
        let embedder = StubEmbedder::new(384);
        let vault_id = workspace.vault_ids[0];
        workspace
            .cache
            .disconnect_vault_snapshot(vault_id)
            .expect("drop the searchable generation");
        workspace
            .cache
            .publish_vault_structure_snapshot(
                vault_id,
                &VaultIndex::build(&workspace.vault_paths[0]).expect("index"),
                &embedder,
                true,
            )
            .expect("publish structure-only snapshot");
        workspace
            .cache
            .mark_vault_snapshot_stale(vault_id)
            .expect("the embedding pass failed");

        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let semantic = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                ..request(VaultScope::All, "needle")
            })
            .expect("semantic search");
        assert_eq!(
            semantic.participants[0].state,
            VaultParticipantState::NotSearchable
        );

        let keyword = core
            .search(request(VaultScope::All, "needle"))
            .expect("keyword search");
        assert_eq!(keyword.participants[0].state, VaultParticipantState::Stale);
    }

    /// With `HATCHDOOR_EMBED_LAYERS=false` a demoted layer has chunk rows but
    /// no vectors. A semantic search over it must say so through its
    /// participant rather than return an empty answer that reads complete.
    #[test]
    fn a_semantic_search_over_an_unembedded_demoted_layer_reports_not_searchable() {
        let workspace = workspace(&[(
            "Layered",
            &[
                ("sources/.hatchdoor-layer", "sources"),
                ("sources/Clip.md", "# Clip\n\nmelatonin rhythm"),
                ("Home.md", "# Home\n\nmelatonin rhythm"),
            ],
        )]);
        let embedder = StubEmbedder::new(384);
        workspace
            .cache
            .replace_vault_snapshot_with_embed_layers(
                workspace.vault_ids[0],
                &VaultIndex::build(&workspace.vault_paths[0]).expect("index"),
                &embedder,
                false,
            )
            .expect("republish without demoted vectors");
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (sources, _) =
            LayerSelection::parse(&["sources".to_string()], &["sources".to_string()]);

        for layers in [sources.clone(), LayerSelection::all()] {
            let semantic = core
                .search(VaultSearchRequest {
                    mode: SearchMode::Semantic,
                    layers,
                    ..request(VaultScope::All, "melatonin")
                })
                .expect("semantic search");
            assert_eq!(
                semantic.participants[0].state,
                VaultParticipantState::NotSearchable
            );
            assert!(semantic.partial);
        }

        let default_surface = core
            .search(VaultSearchRequest {
                mode: SearchMode::Semantic,
                ..request(VaultScope::All, "melatonin")
            })
            .expect("default-surface semantic search");
        assert_eq!(
            default_surface.participants[0].state,
            VaultParticipantState::Fresh,
            "the default surface was embedded and answered in full"
        );
        assert_eq!(default_surface.data.results.len(), 1);

        let keyword = core
            .search(VaultSearchRequest {
                layers: sources,
                ..request(VaultScope::All, "melatonin")
            })
            .expect("keyword search");
        assert_eq!(keyword.participants[0].state, VaultParticipantState::Fresh);
        assert_eq!(keyword.data.results.len(), 1);
    }

    /// A model with two subjects, bread and garden, that puts every other
    /// text about equally far from both. `measured` is whether it claims the
    /// no-close-match rule was measured with it.
    struct SubjectEmbedder {
        measured: bool,
        fails_on_other_texts: bool,
        name: &'static str,
        calls: AtomicUsize,
    }

    impl SubjectEmbedder {
        fn new(measured: bool) -> Self {
            Self {
                measured,
                fails_on_other_texts: false,
                name: "subjects-384",
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Embedder for SubjectEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            texts
                .iter()
                .map(|text| {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    let mut vector = vec![0.0; 384];
                    if text.contains("opposite") {
                        vector[0] = -1.0;
                    } else if text.contains("bread") {
                        vector[0] = 1.0;
                    } else if text.contains("garden") {
                        vector[1] = 1.0;
                    } else if self.fails_on_other_texts {
                        return Err("this model only knows its subjects".to_string());
                    } else {
                        // Its own small distance from each subject.
                        let own = blake3::hash(text.as_bytes());
                        vector[0] = 0.10 + f32::from(own.as_bytes()[0]) / 10_000.0;
                        vector[1] = 0.10 + f32::from(own.as_bytes()[1]) / 10_000.0;
                        let rest = 1.0 - vector[0] * vector[0] - vector[1] * vector[1];
                        vector[2] = rest.sqrt();
                    }
                    Ok(vector)
                })
                .collect()
        }

        fn embedding_dim(&self) -> usize {
            384
        }

        fn identity(&self) -> String {
            self.name.to_string()
        }

        fn token_count(&self, text: &str, _add_special_tokens: bool) -> Result<usize, String> {
            Ok(text.split_whitespace().count())
        }

        fn close_match_measured(&self) -> bool {
            self.measured
        }
    }

    /// Publish every Vault of the workspace again, with this model's vectors,
    /// and learn what meaningless text looks like to it, as a start does.
    fn index_with(workspace: &Workspace, embedder: &dyn Embedder) {
        for (vault_id, path) in workspace.vault_ids.iter().zip(&workspace.vault_paths) {
            workspace
                .cache
                .replace_vault_snapshot(
                    *vault_id,
                    &VaultIndex::build(path).expect("index"),
                    embedder,
                )
                .expect("publish");
        }
        workspace.cache.close_match.learn(embedder).expect("learn");
    }

    fn semantic(scope: VaultScope, query: &str) -> VaultSearchRequest {
        VaultSearchRequest {
            mode: SearchMode::Semantic,
            ..request(scope, query)
        }
    }

    const BAKERY: (&str, &[(&str, &str)]) = (
        "Bakery",
        &[
            ("Loaf.md", "# Loaf\n\nbread"),
            ("Shed.md", "# Shed\n\ngarden"),
        ],
    );
    const ALLOTMENT: (&str, &[(&str, &str)]) = (
        "Allotment",
        &[
            ("Beds.md", "# Beds\n\ngarden"),
            ("Fence.md", "# Fence\n\ngarden"),
        ],
    );

    /// #846: a search nothing answers is told apart from one something does,
    /// Vault by Vault.
    #[test]
    fn a_judged_search_says_which_vaults_hold_a_close_match() {
        let workspace = workspace(&[BAKERY, ALLOTMENT]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let (bakery, allotment) = (workspace.vault_ids[0], workspace.vault_ids[1]);
        let judged = |scope, query: &str| {
            core.search_judged(semantic(scope, query))
                .expect("judged search")
                .data
        };

        assert_eq!(
            judged(VaultScope::All, "bread").close_match,
            BTreeMap::from([(bakery, true), (allotment, false)])
        );
        let nonsense = judged(VaultScope::All, "zxqv blorptang");
        assert_eq!(
            nonsense.close_match,
            BTreeMap::from([(bakery, false), (allotment, false)])
        );
        assert!(
            !nonsense.response.results.is_empty(),
            "the nearest notes still come back"
        );
        assert_eq!(
            judged(VaultScope::One(allotment), "garden").close_match,
            BTreeMap::from([(allotment, true)]),
            "a Vault about one thing has a close match for it"
        );
    }

    /// Better results from one Vault can fill the answer. The other Vault is
    /// looked at on its own only when the answer holds nothing close.
    #[test]
    fn a_vault_crowded_out_of_the_answer_is_judged_when_nothing_in_it_is_close() {
        let workspace = workspace(&[BAKERY, ALLOTMENT]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let judged = |query: &str| {
            let mut single = semantic(VaultScope::All, query);
            single.limit = 1;
            let data = core.search_judged(single).expect("judged search").data;
            assert_eq!(data.response.results.len(), 1);
            data.close_match
        };

        assert_eq!(
            judged("zxqv blorptang"),
            BTreeMap::from([
                (workspace.vault_ids[0], false),
                (workspace.vault_ids[1], false)
            ])
        );
        assert_eq!(
            judged("bread"),
            BTreeMap::from([(workspace.vault_ids[0], true)])
        );
    }

    /// A score stops at zero, but the average it is compared with does not. In
    /// a Vault of one note that made the furthest searches look like matches.
    #[test]
    fn a_search_pointing_away_from_a_one_note_vault_is_not_close() {
        let workspace = workspace(&[("Loaf", &[("Loaf.md", "# Loaf\n\nbread")])]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let close = |query: &str| {
            core.search_judged(semantic(VaultScope::All, query))
                .expect("judged search")
                .data
                .close_match[&workspace.vault_ids[0]]
        };
        assert!(!close("opposite"));
        assert!(!close("zxqv blorptang"));
        assert!(close("bread"));
    }

    #[test]
    fn judging_a_search_leaves_its_answer_as_it_was() {
        let workspace = workspace(&[BAKERY, ALLOTMENT]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        for query in ["bread", "zxqv blorptang"] {
            let plain = core
                .search(semantic(VaultScope::All, query))
                .expect("search");
            let judged = core
                .search_judged(semantic(VaultScope::All, query))
                .expect("judged search")
                .map(|judged| judged.response);
            assert_eq!(
                serde_json::to_value(plain).unwrap(),
                serde_json::to_value(judged).unwrap(),
                "{query}"
            );
        }
    }

    /// Whatever cannot be compared is left unjudged, and an unjudged answer
    /// has no `close_match` field at all.
    #[test]
    fn a_search_that_cannot_be_compared_is_not_judged() {
        let workspace = workspace(&[BAKERY]);
        let measured = SubjectEmbedder::new(true);
        index_with(&workspace, &measured);
        let unjudged = |embedder: &SubjectEmbedder, search: VaultSearchRequest| {
            let data = VaultSearchCore::new(
                &workspace.cache,
                &workspace.vaults,
                embedder,
                VaultAccess::to_everything(),
            )
            .search_judged(search)
            .expect("search")
            .data;
            assert!(!data.response.results.is_empty());
            let json = serde_json::to_value(&data).unwrap();
            assert!(json.get("close_match").is_none(), "{json}");
        };

        let mut keyword = semantic(VaultScope::All, "bread");
        keyword.mode = SearchMode::Keyword;
        unjudged(&measured, keyword);
        let mut every_layer = semantic(VaultScope::All, "zxqv blorptang");
        every_layer.layers = LayerSelection::All;
        unjudged(&measured, every_layer);
        unjudged(
            &SubjectEmbedder::new(false),
            semantic(VaultScope::All, "zxqv blorptang"),
        );
        // Another model than the one the strings were embedded with, whose
        // own attempt at them failed: the search works as it does today.
        let mut broken = SubjectEmbedder::new(true);
        broken.fails_on_other_texts = true;
        workspace.cache.close_match.learn(&broken).unwrap_err();
        broken.name = "broken-384";
        unjudged(&broken, semantic(VaultScope::All, "bread"));
    }

    /// A Vault still waiting for its vectors has nothing to compare with.
    #[test]
    fn a_vault_without_vectors_is_not_judged() {
        let workspace = workspace(&[BAKERY, ALLOTMENT]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let (bakery, allotment) = (workspace.vault_ids[0], workspace.vault_ids[1]);
        workspace
            .cache
            .disconnect_vault_snapshot(allotment)
            .expect("forget the index");
        workspace
            .cache
            .publish_vault_structure_snapshot(
                allotment,
                &VaultIndex::build(&workspace.vault_paths[1]).expect("index"),
                &embedder,
                true,
            )
            .expect("publish structure");
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );

        let judged = core
            .search_judged(semantic(VaultScope::All, "zxqv blorptang"))
            .expect("judged search")
            .data;

        assert_eq!(judged.close_match, BTreeMap::from([(bakery, false)]));
    }

    /// A search is never judged, nor delayed, before the model has learned
    /// what meaningless text looks like to it.
    #[test]
    fn a_search_before_the_model_has_learned_is_not_judged_and_costs_one_inference() {
        let workspace = workspace(&[BAKERY]);
        let learned = SubjectEmbedder::new(true);
        index_with(&workspace, &learned);
        let mut fresh = SubjectEmbedder::new(true);
        fresh.name = "fresh-384";
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &fresh,
            VaultAccess::to_everything(),
        );
        let search = || {
            let before = fresh.calls.load(Ordering::SeqCst);
            let data = core
                .search_judged(semantic(VaultScope::All, "bread"))
                .expect("search")
                .data;
            assert_eq!(data.response.results.len(), 2);
            assert_eq!(fresh.calls.load(Ordering::SeqCst) - before, 1);
            data.close_match
        };

        assert_eq!(search(), BTreeMap::new());
        workspace.cache.close_match.learn(&fresh).expect("learn");
        assert_eq!(search(), BTreeMap::from([(workspace.vault_ids[0], true)]));
    }

    /// A baseline is one pass over the whole Vault, so it is kept until the
    /// Vault's passages change, an edit that leaves their number alone
    /// included.
    #[test]
    fn a_vault_is_measured_again_only_after_it_changed() {
        let workspace = workspace(&[BAKERY]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        let core = VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        );
        let baseline_after_a_search = || {
            core.search_judged(semantic(VaultScope::All, "bread"))
                .expect("judged search");
            workspace
                .cache
                .close_match
                .kept_baseline(workspace.vault_ids[0])
                .expect("measured")
        };
        let first = baseline_after_a_search();
        assert!(Arc::ptr_eq(&first, &baseline_after_a_search()));

        write_files(
            &workspace.vault_paths[0],
            &[("Shed.md", "# Shed\n\ngarden tools")],
        );
        assert!(
            Arc::ptr_eq(&first, &baseline_after_a_search()),
            "not indexed yet"
        );
        index_with(&workspace, &embedder);
        assert!(!Arc::ptr_eq(&first, &baseline_after_a_search()));
    }

    /// Another model wipes the index and starts its passage ids over, so a
    /// baseline from before must not be found again.
    #[test]
    fn a_change_of_model_drops_every_baseline() {
        let workspace = workspace(&[BAKERY]);
        let embedder = SubjectEmbedder::new(true);
        index_with(&workspace, &embedder);
        VaultSearchCore::new(
            &workspace.cache,
            &workspace.vaults,
            &embedder,
            VaultAccess::to_everything(),
        )
        .search_judged(semantic(VaultScope::All, "bread"))
        .expect("judged search");
        let kept = || {
            workspace
                .cache
                .close_match
                .kept_baseline(workspace.vault_ids[0])
        };
        assert!(kept().is_some());

        let mut other = SubjectEmbedder::new(true);
        other.name = "other-384";
        index_with(&workspace, &other);
        assert!(kept().is_none());
    }
}
