//! Vault-qualified snapshot storage for the shared disposable SQLite cache.
#![allow(dead_code)] // #92 is the first shared-core consumer of this internal cache seam.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::cache::{BuildHandles, BuildOptions, IndexYield, SqliteCache};
use crate::embed::Embedder;
use crate::vault::{NoteMetadata, VaultIndex};
use crate::vault_registry::VaultId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VaultSnapshotFreshness {
    Fresh,
    Stale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct VaultSnapshotStatus {
    pub(crate) participating: bool,
    pub(crate) freshness: VaultSnapshotFreshness,
    /// Whether this generation carries vectors, and so can answer semantic
    /// search. A Vault's first Index turn publishes its structural rows before
    /// embedding starts, so browsing does not wait on the embedder; that
    /// generation is `participating` and `Fresh` (its notes/links/tags do
    /// describe current Markdown) but not yet `searchable`.
    ///
    /// Deliberately a separate axis from [`VaultSnapshotFreshness`]: a
    /// structure-only generation can itself go stale while a later Index turn
    /// rebuilds it, so folding the two into one enum would produce states no
    /// caller could represent.
    pub(crate) searchable: bool,
}

/// How an Index turn hands its Vault's foreground mutation guard through a
/// candidate build (issue #223).
///
/// The build reads the Vault from disk, then embeds, then publishes. Only the
/// first of those three touches a filesystem path, and only the first needs
/// the guard every HTTP and MCP Markdown write takes first. Holding it across
/// the embedding pass — minutes on a CPU-only host — parks every write behind
/// a turn that is no longer reading anything.
///
/// Supplied only by the Vault-work executor. Every other caller builds with no
/// guard to manage and publishes [`VaultSnapshotFreshness::Fresh`].
pub(crate) struct MutationGuardHandoff {
    /// Released the moment the last note's content is in memory. Until then
    /// the build holds it, so it cannot observe half of a multi-file
    /// foreground mutation; after it, a write no longer waits on embedding.
    pub(crate) read_phase: tokio::sync::OwnedMutexGuard<()>,
    /// Called immediately before publication. Retakes the guard and answers
    /// whether a foreground mutation completed while it was released,
    /// returning the still-held guard so the verdict and the publication it
    /// labels share one acquisition — the answer cannot change in between.
    /// Runs on the build's blocking thread, so it may block.
    pub(crate) freshness_at_publication:
        Box<dyn FnOnce() -> (VaultSnapshotFreshness, tokio::sync::OwnedMutexGuard<()>) + Send>,
}

/// Whether a snapshot read carries the Markdown text of its notes.
///
/// Bodies are the expensive half of the notes table. Detailed statistics and
/// broken-link findings need them; structural reads omit them. They
/// are a flag on the snapshot read rather than a read of their own because
/// they must describe the same published generation the note list does: read
/// separately, an Index turn landing in between would pair one generation's
/// notes with another's text and silently count a new note as empty.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NoteBodies {
    Omit,
    Load,
}

/// Whether a snapshot read parses each note's frontmatter into
/// `metadata.properties`.
///
/// Search never returns a note's properties, so parsing every note's
/// frontmatter JSON in every participating Vault on every search bought an
/// object it then threw away. With `Omit` the column is not selected at all
/// and `properties` is an empty object. Every other reader loads them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NoteProperties {
    Omit,
    Load,
}

/// One Vault's complete published read snapshot. This is intentionally a
/// cache-local representation: callers must treat it as disposable data and
/// keep exact note reads on the authoritative Markdown path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VaultSnapshotRead {
    pub(crate) notes: Vec<VaultSnapshotNote>,
    pub(crate) links: Vec<VaultSnapshotLink>,
    pub(crate) tags_by_note: BTreeMap<String, Vec<String>>,
    /// Each note's Markdown text, keyed by slug, and empty unless the read
    /// asked for [`NoteBodies::Load`].
    pub(crate) note_bodies: BTreeMap<String, String>,
    /// This Vault's declared layer catalog (name + optional description), as
    /// published alongside this generation's other snapshot rows. Sourced
    /// from `.hatchdoor-layer` markers at populate time, not inferred from
    /// current note counts, so a declared layer with zero notes still
    /// appears here. Empty for a generation published before this key
    /// existed, or a Vault with no layer markers.
    pub(crate) layer_catalog: Vec<crate::search::LayerInfo>,
}

/// What a snapshot publication did. An attempt superseded by a newer one
/// publishes nothing, and says so: reporting it as a publication would let an
/// Index turn mark its Vault current on the strength of rows it never wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotPublication {
    Published,
    Superseded,
    /// The build stopped early so another Vault could index (ADR-35
    /// decision 3). Nothing was published; the vectors it computed are in
    /// the Vault's saved progress for its next turn to resume from.
    Paused,
}

/// A participant state and every row used to project it, read from one pinned
/// SQLite snapshot. `None` means there is no currently participating snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishedVaultSnapshot {
    pub(crate) status: VaultSnapshotStatus,
    pub(crate) read: VaultSnapshotRead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// One published note's structural row. Deliberately without its Markdown
/// body: every collection read projects these, while detailed statistics and
/// broken-link findings also fetch bodies through
/// [`SqliteCache::read_vault_note_bodies`] rather than making every tree,
/// recent, graph, and query read carry the whole Vault's text.
pub(crate) struct VaultSnapshotNote {
    pub(crate) title: String,
    pub(crate) slug: String,
    /// The Vault-relative path without the note file's extension.
    pub(crate) relative_path: String,
    /// The note file's extension as its name spells it: `md` in any case,
    /// since a `.MD` file is a note too (#637, #675).
    pub(crate) extension: String,
    pub(crate) size_bytes: i64,
    pub(crate) mtime_ns: i64,
    pub(crate) layer: Option<String>,
    pub(crate) metadata: NoteMetadata,
}

impl VaultSnapshotNote {
    /// The Vault-relative path of the note's file, its extension spelled as
    /// on disk (#675).
    pub(crate) fn file_path(&self) -> String {
        format!("{}.{}", self.relative_path, self.extension)
    }
}

/// The extension a note file's indexed path ends in, which is `md` in some
/// case for every note; a path that somehow does not reads as `md`.
fn note_extension(absolute_path: &str) -> String {
    std::path::Path::new(absolute_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| extension.eq_ignore_ascii_case("md"))
        .unwrap_or("md")
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VaultSnapshotLink {
    pub(crate) source_slug: String,
    pub(crate) target_slug: String,
}

/// How long an Index turn may embed before the vectors it has computed are
/// written to disk. A process killed outright loses at most this much work;
/// an error or a panic that ends the build flushes the rest on the way out.
const SAVE_EMBEDDINGS_EVERY: Duration = Duration::from_secs(10);

/// One Vault's saved embedding progress (ADR-35): the vectors an Index turn
/// computed and has not yet published, kept in the shared on-disk cache so an
/// interrupted turn resumes instead of starting over.
///
/// Saved vectors are never searchable. They sit in their own table, which no
/// search reads, until the turn that needs them publishes a complete
/// generation and the table's rows for this Vault are deleted in the same
/// transaction. Losing them costs time, never data (ADR-01).
///
/// A row is reused only under the search model and the embed-layers policy it
/// was saved with; opening the store discards the Vault's rows saved under
/// anything else. Saving is an optimisation, so a failure to save or to look
/// up is logged and the build carries on.
///
/// Saves belong to one snapshot attempt and stop once a newer attempt
/// supersedes it. Removing a Vault begins one, so a turn still embedding a
/// removed Vault cannot write its progress back after the removal deleted it.
pub(crate) struct SavedEmbeddings<'a> {
    cache: &'a SqliteCache,
    vault: VaultId,
    attempt: u64,
    vault_id: String,
    embedder_id: String,
    embed_layers: bool,
    pending: Vec<SavedEmbedding>,
    last_saved: Instant,
}

struct SavedEmbedding {
    content_hash: String,
    embedding: Vec<u8>,
    millis: i64,
}

/// A vector found in saved progress, with the embedding time it cost, so a
/// resumed turn's time estimate keeps the throughput the saved work ran at.
pub(crate) struct SavedVector {
    pub(crate) vector: Vec<f32>,
    pub(crate) took: Duration,
}

impl<'a> SavedEmbeddings<'a> {
    fn open(
        cache: &'a SqliteCache,
        vault: VaultId,
        attempt: u64,
        embedder_id: String,
        embed_layers: bool,
    ) -> Result<Self, String> {
        let vault_id = vault.to_string();
        // Vectors from another model are no use to any Vault, so they go
        // wherever they are; another embed-layers policy is this turn's own
        // setting, so only this Vault's rows are judged by it.
        cache
            .connection()?
            .execute(
                "DELETE FROM vault_embedding_progress \
                 WHERE embedder_id <> ?2 OR (vault_id = ?1 AND embed_layers <> ?3)",
                params![vault_id, embedder_id, i64::from(embed_layers)],
            )
            .map_err(|error| format!("discard unusable saved embedding progress: {error}"))?;
        Ok(Self {
            cache,
            vault,
            attempt,
            vault_id,
            embedder_id,
            embed_layers,
            pending: Vec::new(),
            last_saved: Instant::now(),
        })
    }

    /// The saved vector for this embedding input, if an earlier turn computed
    /// one.
    pub(crate) fn find(&self, content_hash: &str) -> Option<SavedVector> {
        let found = self.cache.read().and_then(|conn| {
            conn.query_row(
                "SELECT embedding, embedding_millis FROM vault_embedding_progress \
                 WHERE vault_id = ?1 AND content_hash = ?2",
                params![self.vault_id, content_hash],
                |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(|error| format!("read saved embedding: {error}"))
        });
        match found {
            Ok(found) => found.map(|(bytes, millis)| SavedVector {
                vector: bytemuck::pod_collect_to_vec(&bytes),
                took: Duration::from_millis(u64::try_from(millis).unwrap_or_default()),
            }),
            Err(error) => {
                tracing::warn!(%error, "could not read saved embedding progress; embedding again");
                None
            }
        }
    }

    /// Keep only the saved vectors this turn can still use. Anything else
    /// belongs to content that has left the Vault or changed since, and
    /// would otherwise sit in the cache until the Vault next publishes.
    pub(crate) fn retain(&mut self, wanted: &HashSet<&str>) {
        let pruned = (|| -> Result<usize, String> {
            let mut conn = self.cache.connection()?;
            let tx = conn
                .transaction()
                .map_err(|error| format!("start pruning saved embeddings: {error}"))?;
            let saved = {
                let mut statement = tx
                    .prepare(
                        "SELECT content_hash FROM vault_embedding_progress WHERE vault_id = ?1",
                    )
                    .map_err(|error| format!("prepare saved embedding hashes: {error}"))?;
                statement
                    .query_map(params![self.vault_id], |row| row.get::<_, String>(0))
                    .map_err(|error| format!("query saved embedding hashes: {error}"))?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(|error| format!("read saved embedding hash: {error}"))?
            };
            let mut pruned = 0;
            for hash in saved.iter().filter(|hash| !wanted.contains(hash.as_str())) {
                pruned += tx
                    .execute(
                        "DELETE FROM vault_embedding_progress \
                         WHERE vault_id = ?1 AND content_hash = ?2",
                        params![self.vault_id, hash],
                    )
                    .map_err(|error| format!("prune saved embedding: {error}"))?;
            }
            tx.commit()
                .map_err(|error| format!("commit pruning saved embeddings: {error}"))?;
            Ok(pruned)
        })();
        match pruned {
            Ok(0) => {}
            Ok(pruned) => tracing::debug!(
                pruned,
                "Dropped saved embeddings this Vault no longer needs"
            ),
            Err(error) => {
                self.cache.report_corruption(&error);
                tracing::warn!(%error, "could not prune saved embedding progress")
            }
        }
    }

    /// Remember a vector this turn just computed, and write everything
    /// remembered so far once the save interval has passed.
    pub(crate) fn record(&mut self, content_hash: &str, vector: &[f32], took: Duration) {
        self.pending.push(SavedEmbedding {
            content_hash: content_hash.to_string(),
            embedding: bytemuck::cast_slice(vector).to_vec(),
            millis: i64::try_from(took.as_millis()).unwrap_or(i64::MAX),
        });
        if self.last_saved.elapsed() >= SAVE_EMBEDDINGS_EVERY {
            self.save();
        }
    }

    /// Write every remembered vector to disk in one transaction.
    fn save(&mut self) {
        self.last_saved = Instant::now();
        if self.pending.is_empty() {
            return;
        }
        // Held across the write, in the order publication takes the same
        // two locks, so a removal either lands before this check or deletes
        // what this save wrote.
        let attempts = self
            .cache
            .vault_snapshot_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if attempts.get(&self.vault).copied() != Some(self.attempt) {
            tracing::debug!(
                "a newer snapshot attempt superseded this turn; not saving its progress"
            );
            self.pending.clear();
            return;
        }
        let saved = (|| -> Result<(), String> {
            let mut conn = self.cache.connection()?;
            let tx = conn
                .transaction()
                .map_err(|error| format!("start saving embeddings: {error}"))?;
            for saved in &self.pending {
                tx.execute(
                    "INSERT INTO vault_embedding_progress(vault_id, content_hash, embedder_id, \
                     embed_layers, embedding, embedding_millis) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT(vault_id, content_hash) DO UPDATE SET \
                     embedder_id = excluded.embedder_id, embed_layers = excluded.embed_layers, \
                     embedding = excluded.embedding, embedding_millis = excluded.embedding_millis",
                    params![
                        self.vault_id,
                        saved.content_hash,
                        self.embedder_id,
                        i64::from(self.embed_layers),
                        saved.embedding,
                        saved.millis,
                    ],
                )
                .map_err(|error| format!("save embedding: {error}"))?;
            }
            tx.commit()
                .map_err(|error| format!("commit saved embeddings: {error}"))
        })();
        drop(attempts);
        match saved {
            Ok(()) => self.pending.clear(),
            Err(error) => {
                self.cache.report_corruption(&error);
                tracing::warn!(%error, "could not save embedding progress; it will be retried")
            }
        }
    }
}

/// However the build ends, whatever it computed since the last save reaches
/// disk: a finished build's publication then deletes it, and an interrupted
/// one's next turn reuses it.
impl Drop for SavedEmbeddings<'_> {
    fn drop(&mut self) {
        self.save();
    }
}

enum SnapshotRelation {
    Notes,
    Links,
    Chunks,
}

impl SnapshotRelation {
    fn table(self) -> &'static str {
        match self {
            Self::Notes => "vault_notes",
            Self::Links => "vault_note_links",
            Self::Chunks => "vault_chunks",
        }
    }
}

impl SqliteCache {
    /// Build one Vault's candidate index and replace only that Vault's shared
    /// cache rows in one transaction. A failed candidate leaves the prior
    /// searchable snapshot in place and marks it stale.
    pub(crate) fn replace_vault_snapshot(
        &self,
        vault_id: VaultId,
        index: &VaultIndex,
        embedder: &dyn Embedder,
    ) -> Result<SnapshotPublication, String> {
        self.replace_vault_snapshot_with_embed_layers(vault_id, index, embedder, true)
    }

    /// Build and publish one Vault's candidate snapshot with its operation's
    /// already-bound embedding-layer policy. The default publisher remains
    /// all-layer embedding for callers outside runtime composition.
    pub(crate) fn replace_vault_snapshot_with_embed_layers(
        &self,
        vault_id: VaultId,
        index: &VaultIndex,
        embedder: &dyn Embedder,
        embed_layers: bool,
    ) -> Result<SnapshotPublication, String> {
        self.replace_vault_snapshot_with_embed_layers_and_progress(
            vault_id,
            index,
            embedder,
            embed_layers,
            None,
            None,
            None,
        )
    }

    /// `mutation_guard` is the Index turn's hold on this Vault's foreground
    /// mutation lock, released at the read/embed boundary inside the build and
    /// retaken to publish. See [`MutationGuardHandoff`]; `None` builds exactly
    /// as before and publishes fresh.
    ///
    /// `index_yield` lets the build stop early for another Vault, in which
    /// case it publishes nothing and returns [`SnapshotPublication::Paused`].
    #[allow(clippy::too_many_arguments)] // The Index turn's three optional handles.
    pub(crate) fn replace_vault_snapshot_with_embed_layers_and_progress(
        &self,
        vault_id: VaultId,
        index: &VaultIndex,
        embedder: &dyn Embedder,
        embed_layers: bool,
        on_progress: Option<Arc<dyn Fn(crate::startup::IndexingProgressSnapshot) + Send + Sync>>,
        mutation_guard: Option<MutationGuardHandoff>,
        index_yield: Option<&IndexYield>,
    ) -> Result<SnapshotPublication, String> {
        let _epoch = self
            .snapshot_model_epoch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Vault snapshots share one sqlite-vec table, so their vectors must
        // have one embedding identity and dimension. A model change wipes the
        // disposable cache before even a single Vault is rebuilt; otherwise a
        // partial rebuild could make global semantic search compare unrelated
        // vector spaces.
        self.reset_if_embedder_changed(embedder)?;
        let attempt = self.begin_vault_snapshot_attempt(vault_id)?;
        let (vault_read_guard, freshness_at_publication) = match mutation_guard {
            Some(handoff) => (
                Some(handoff.read_phase),
                Some(handoff.freshness_at_publication),
            ),
            None => (None, None),
        };
        // Opened after the model check above, so a model change has already
        // wiped every saved vector along with the rest of the cache.
        let saved_embeddings =
            match SavedEmbeddings::open(self, vault_id, attempt, embedder.identity(), embed_layers)
            {
                Ok(saved) => Some(saved),
                Err(error) => {
                    tracing::warn!(
                        %vault_id,
                        %error,
                        "could not open saved embedding progress; this turn embeds without it"
                    );
                    None
                }
            };
        let result = (|| {
            let candidate = SqliteCache::in_memory(embedder.embedding_dim())?;
            // Seed the empty candidate with this Vault's published rows so the
            // build's own reuse machinery can find them. Without this the
            // candidate starts empty, every content hash misses, and an
            // unchanged Vault re-embeds from scratch on every Index turn —
            // including on every restart. Purely an optimisation: on failure the
            // seeding transaction rolls back and the build proceeds from empty.
            if let Err(error) = self.seed_candidate_from_snapshot(vault_id, &candidate) {
                tracing::warn!(
                    %vault_id,
                    %error,
                    "could not seed the candidate cache from the published snapshot; rebuilding this Vault from scratch"
                );
            }
            candidate.replace_with_options(
                index,
                embedder,
                BuildHandles {
                    vault_id: Some(vault_id),
                    on_progress,
                    vault_read_guard,
                    saved_embeddings,
                    index_yield,
                },
                embed_layers,
                &BuildOptions::default(),
            )?;
            // The verdict comes back with the guard that makes it true, and
            // that guard outlives the publication below.
            let (freshness, _published_under_guard) = match freshness_at_publication {
                Some(verdict) => {
                    let (freshness, guard) = verdict();
                    (freshness, Some(guard))
                }
                None => (VaultSnapshotFreshness::Fresh, None),
            };
            self.publish_vault_candidate(
                vault_id,
                attempt,
                &candidate,
                &embedder.identity(),
                true,
                freshness,
            )
            .inspect_err(|message| self.report_corruption(message))
        })();
        // A pause is not a failure. The retained generation was marked stale
        // when the turn began, which is all an unfinished rebuild shows.
        if result.is_err() && index_yield.is_some_and(IndexYield::yielded) {
            return Ok(SnapshotPublication::Paused);
        }
        if result.is_err() {
            self.mark_vault_snapshot_stale_if_current(vault_id, attempt)?;
        }
        result
    }

    /// Publish this Vault's structural rows (notes, links, tags, chunk
    /// text) ahead of any embedding work, so browsing a Vault does not
    /// wait on the minutes of vector building that searching it does.
    ///
    /// Returns whether a generation was published: `false` too when a newer
    /// snapshot attempt superseded this one. This is a no-op for a Vault
    /// that already has a searchable snapshot: replacing one with a
    /// structure-only generation would take working search away for the length
    /// of a rebuild, which is strictly worse than serving the prior generation
    /// marked stale. So this only ever fires on a Vault's first successful
    /// index (or its first after a model change wiped the cache).
    ///
    /// The chunker needs the embedder's tokenizer, so this still waits for the
    /// model to load. It does not wait for the model to *run*, which is the
    /// part measured in minutes.
    pub(crate) fn publish_vault_structure_snapshot(
        &self,
        vault_id: VaultId,
        index: &VaultIndex,
        embedder: &dyn Embedder,
        embed_layers: bool,
    ) -> Result<bool, String> {
        let _epoch = self
            .snapshot_model_epoch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.reset_if_embedder_changed(embedder)?;
        if self.has_searchable_snapshot(vault_id)? {
            return Ok(false);
        }
        let attempt = self.begin_vault_snapshot_attempt(vault_id)?;
        let result = (|| {
            let candidate = SqliteCache::in_memory(embedder.embedding_dim())?;
            // No seeding: by the check above there is no searchable generation
            // to reuse vectors from, which is all seeding exists for.
            candidate.replace_with_options(
                index,
                embedder,
                // No read guard to hand over: the Index turn still holds its
                // own across this pass — which reads every note's content —
                // and releases it inside the embedding build that follows.
                BuildHandles {
                    vault_id: Some(vault_id),
                    ..BuildHandles::default()
                },
                embed_layers,
                &BuildOptions {
                    embed: false,
                    ..BuildOptions::default()
                },
            )?;
            self.publish_vault_candidate(
                vault_id,
                attempt,
                &candidate,
                &embedder.identity(),
                false,
                VaultSnapshotFreshness::Fresh,
            )
            .inspect_err(|message| self.report_corruption(message))
        })();
        if result.is_err() {
            self.mark_vault_snapshot_stale_if_current(vault_id, attempt)?;
        }
        result.map(|publication| publication == SnapshotPublication::Published)
    }

    /// Deliberately does not filter on `participating`. Retirement keeps a
    /// disabled Vault's rows and only clears participation, so a disabled
    /// Vault sits at `(participating = 0, searchable = 1)` with every vector
    /// intact. Treating that as "no searchable generation" would fire the
    /// structure pass on re-enable, whose publication deletes those vectors
    /// and forces a full re-embed of the whole Vault — twice wrong, because
    /// seeding would then find nothing to reuse either.
    fn has_searchable_snapshot(&self, vault_id: VaultId) -> Result<bool, String> {
        let conn = self.read()?;
        Ok(conn
            .query_row(
                "SELECT 1 FROM vault_snapshots WHERE vault_id = ?1 AND searchable = 1",
                params![vault_id.to_string()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("look up searchable Vault snapshot {vault_id}: {error}"))?
            .is_some())
    }

    /// Mark a retained Vault snapshot stale: for the duration of an active
    /// Index turn's scan/candidate-build, so concurrent reads do not report a
    /// retained snapshot as fresh while it is known to be behind the
    /// authoritative Markdown; and when rebuilding fails before
    /// candidate-cache publication begins, so it stays stale afterward. A
    /// no-op (no error) when the Vault has no existing snapshot row.
    pub(crate) fn mark_vault_snapshot_stale(&self, vault_id: VaultId) -> Result<(), String> {
        let attempt = self.begin_vault_snapshot_attempt(vault_id)?;
        self.mark_vault_snapshot_stale_if_current(vault_id, attempt)
    }

    /// Mark a Vault's published snapshot stale because a foreground write has
    /// just changed its authoritative Markdown (#324). A no-op when the Vault
    /// has no snapshot row.
    ///
    /// Unlike [`Self::mark_vault_snapshot_stale`], this begins no snapshot
    /// attempt, so an Index turn already building keeps its right to publish;
    /// the caller must hold the Vault's foreground mutation guard, which is
    /// what makes that safe. Such a turn either read before the write, and so
    /// publishes `Stale` because a mutation intervened, or reads after it, and
    /// so publishes a generation that includes it.
    pub(crate) fn mark_vault_snapshot_behind_write(&self, vault_id: VaultId) -> Result<(), String> {
        let conn = self.connection()?;
        conn.execute(
            "UPDATE vault_snapshots SET freshness = 'stale' WHERE vault_id = ?1",
            params![vault_id.to_string()],
        )
        .map_err(|error| format!("mark Vault snapshot {vault_id} stale after a write: {error}"))?;
        Ok(())
    }

    /// Remove a Vault from shared-cache participation without deleting its
    /// last successful rows. Re-enabling is intentionally coupled to a later
    /// successful [`Self::replace_vault_snapshot`] publication.
    pub(crate) fn disable_vault_snapshot(&self, vault_id: VaultId) -> Result<(), String> {
        let conn = self.connection()?;
        conn.execute(
            "UPDATE vault_snapshots SET participating = 0 WHERE vault_id = ?1",
            params![vault_id.to_string()],
        )
        .map_err(|error| format!("disable Vault snapshot {vault_id}: {error}"))?;
        Ok(())
    }

    /// Forget exactly one Vault's disposable shared-cache rows, its saved
    /// embedding progress included.
    ///
    /// Begins a snapshot attempt first, so an Index turn still building this
    /// Vault can neither publish nor save progress after the rows are gone.
    pub(crate) fn disconnect_vault_snapshot(&self, vault_id: VaultId) -> Result<(), String> {
        self.begin_vault_snapshot_attempt(vault_id)?;
        // A failed statement rolls the transaction back, which clears the
        // connection's error, so report corruption from the returned message.
        (|| {
            let mut conn = self.connection()?;
            let tx = conn
                .transaction()
                .map_err(|error| format!("start Vault snapshot disconnect: {error}"))?;
            delete_vault_snapshot(&tx, &vault_id.to_string())?;
            delete_saved_embeddings(&tx, &vault_id.to_string())?;
            tx.commit()
                .map_err(|error| format!("commit Vault snapshot disconnect: {error}"))
        })()
        .inspect_err(|message| self.report_corruption(message))
    }

    pub(crate) fn snapshot_note_count(&self, vault_id: VaultId) -> Result<usize, String> {
        self.snapshot_count(SnapshotRelation::Notes, vault_id)
    }

    pub(crate) fn snapshot_link_count(&self, vault_id: VaultId) -> Result<usize, String> {
        self.snapshot_count(SnapshotRelation::Links, vault_id)
    }

    pub(crate) fn snapshot_chunk_count(&self, vault_id: VaultId) -> Result<usize, String> {
        self.snapshot_count(SnapshotRelation::Chunks, vault_id)
    }

    pub(crate) fn snapshot_note_content(
        &self,
        vault_id: VaultId,
        slug: &str,
    ) -> Result<Option<String>, String> {
        let conn = self.read()?;
        conn.query_row(
            "SELECT content FROM vault_notes WHERE vault_id = ?1 AND slug = ?2",
            params![vault_id.to_string(), slug],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| format!("read Vault snapshot note {vault_id}/{slug}: {error}"))
    }

    pub(crate) fn snapshot_status(
        &self,
        vault_id: VaultId,
    ) -> Result<Option<VaultSnapshotStatus>, String> {
        let conn = self.read()?;
        Self::read_snapshot_status(&conn, vault_id)
    }

    /// Enumerate every Vault with disposable snapshot state so current
    /// registry reconciliation can remove disconnected orphans. Saved
    /// embedding progress counts: a Vault removed before its first
    /// publication can leave nothing else behind.
    pub(crate) fn snapshot_vault_ids(&self) -> Result<Vec<VaultId>, String> {
        let conn = self.read()?;
        let mut statement = conn
            .prepare(
                "SELECT vault_id FROM vault_snapshots \
                 UNION SELECT vault_id FROM vault_embedding_progress ORDER BY vault_id",
            )
            .map_err(|error| format!("prepare snapshot Vault IDs: {error}"))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| format!("query snapshot Vault IDs: {error}"))?;
        rows.map(|row| {
            row.map_err(|error| format!("read snapshot Vault ID: {error}"))?
                .parse()
                .map_err(|error| format!("parse snapshot Vault ID: {error}"))
        })
        .collect()
    }

    /// Read one participating Vault's state and projection rows from one
    /// SQLite snapshot. This prevents a concurrent publish or disconnect from
    /// pairing a prior freshness value with empty or newer rows.
    pub(crate) fn read_vault_snapshot(
        &self,
        vault_id: VaultId,
        bodies: NoteBodies,
    ) -> Result<Option<PublishedVaultSnapshot>, String> {
        // The guard rolls the snapshot back on any early return or panic, so
        // the connection never goes back to the pool mid-transaction.
        let mut snapshot = self.read_snapshot()?;
        let read = {
            let Some(status) = Self::read_snapshot_status(&snapshot, vault_id)? else {
                return Ok(None);
            };
            if !status.participating {
                return Ok(None);
            }
            let read =
                Self::read_vault_snapshot_rows(&snapshot, vault_id, bodies, NoteProperties::Load)?;
            PublishedVaultSnapshot { status, read }
        };
        snapshot.commit()?;
        Ok(Some(read))
    }

    /// Read one participating snapshot using the caller's already-pinned
    /// SQLite read transaction. Search uses this with its KNN/FTS query so
    /// projection metadata and hits always describe one generation.
    pub(crate) fn read_vault_snapshot_on(
        conn: &rusqlite::Connection,
        vault_id: VaultId,
        bodies: NoteBodies,
        properties: NoteProperties,
    ) -> Result<Option<PublishedVaultSnapshot>, String> {
        let Some(status) = Self::read_snapshot_status(conn, vault_id)? else {
            return Ok(None);
        };
        if !status.participating {
            return Ok(None);
        }
        Ok(Some(PublishedVaultSnapshot {
            status,
            read: Self::read_vault_snapshot_rows(conn, vault_id, bodies, properties)?,
        }))
    }

    /// Whether the published generation embedded its demoted layers, read on
    /// the caller's pinned transaction. `HATCHDOOR_EMBED_LAYERS=false` builds
    /// chunk rows for demoted notes but no vectors, so a semantic search over
    /// such a layer has nothing to rank. The build stamps its setting into the
    /// generation's metadata; a generation without the stamp predates it and
    /// was built with the default, which embeds every layer.
    pub(crate) fn vault_snapshot_embeds_demoted_layers_on(
        conn: &rusqlite::Connection,
        vault_id: VaultId,
    ) -> Result<bool, String> {
        let stamp: Option<String> = conn
            .query_row(
                "SELECT value FROM vault_snapshot_metadata WHERE vault_id = ?1 AND key = 'embed_layers'",
                params![vault_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("read Vault snapshot embed-layer stamp: {error}"))?;
        Ok(stamp.as_deref() != Some("false"))
    }

    fn read_snapshot_status(
        conn: &rusqlite::Connection,
        vault_id: VaultId,
    ) -> Result<Option<VaultSnapshotStatus>, String> {
        let row: Option<(i64, String, i64)> = conn
            .query_row(
                "SELECT participating, freshness, searchable FROM vault_snapshots \
                 WHERE vault_id = ?1",
                params![vault_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| format!("read Vault snapshot status {vault_id}: {error}"))?;
        row.map(|(participating, freshness, searchable)| {
            let freshness = match freshness.as_str() {
                "fresh" => VaultSnapshotFreshness::Fresh,
                "stale" => VaultSnapshotFreshness::Stale,
                unexpected => {
                    return Err(format!(
                        "read Vault snapshot status {vault_id}: unexpected freshness {unexpected:?}"
                    ));
                }
            };
            Ok(VaultSnapshotStatus {
                participating: participating != 0,
                freshness,
                searchable: searchable != 0,
            })
        })
        .transpose()
    }

    fn read_vault_snapshot_rows(
        conn: &rusqlite::Connection,
        vault_id: VaultId,
        bodies: NoteBodies,
        properties: NoteProperties,
    ) -> Result<VaultSnapshotRead, String> {
        let vault_id = vault_id.to_string();
        let frontmatter_column = match properties {
            NoteProperties::Load => "frontmatter_json",
            NoteProperties::Omit => "NULL",
        };
        let mut notes_statement = conn
            .prepare(&format!(
                "SELECT title, slug, relative_path, size_bytes, mtime_ns, layer, \
                 aliases_json, {frontmatter_column}, absolute_path \
                 FROM vault_notes WHERE vault_id = ?1 ORDER BY relative_path"
            ))
            .map_err(|error| format!("prepare Vault snapshot notes: {error}"))?;
        let mut notes = notes_statement
            .query_map(params![&vault_id], |row| {
                Ok(VaultSnapshotNote {
                    title: row.get(0)?,
                    slug: row.get(1)?,
                    relative_path: row.get(2)?,
                    extension: note_extension(&row.get::<_, String>(8)?),
                    size_bytes: row.get(3)?,
                    mtime_ns: row.get(4)?,
                    layer: row.get(5)?,
                    metadata: NoteMetadata {
                        tags: Vec::new(),
                        aliases: serde_json::from_str(&row.get::<_, String>(6)?).map_err(
                            |error| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    6,
                                    rusqlite::types::Type::Text,
                                    Box::new(error),
                                )
                            },
                        )?,
                        properties: match row.get::<_, Option<String>>(7)? {
                            Some(json) => serde_json::from_str(&json).map_err(|error| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    7,
                                    rusqlite::types::Type::Text,
                                    Box::new(error),
                                )
                            })?,
                            None => serde_json::Value::Object(serde_json::Map::new()),
                        },
                    },
                })
            })
            .map_err(|error| format!("query Vault snapshot notes: {error}"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| format!("read Vault snapshot notes: {error}"))?;
        drop(notes_statement);

        let mut links_statement = conn
            .prepare(
                "SELECT source_slug, target_slug FROM vault_note_links \
                 WHERE vault_id = ?1 ORDER BY source_slug, target_slug",
            )
            .map_err(|error| format!("prepare Vault snapshot links: {error}"))?;
        let links = links_statement
            .query_map(params![&vault_id], |row| {
                Ok(VaultSnapshotLink {
                    source_slug: row.get(0)?,
                    target_slug: row.get(1)?,
                })
            })
            .map_err(|error| format!("query Vault snapshot links: {error}"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| format!("read Vault snapshot links: {error}"))?;
        drop(links_statement);

        let mut tags_statement = conn
            .prepare(
                "SELECT note_slug, tag FROM vault_tags WHERE vault_id = ?1 \
                 ORDER BY note_slug, tag",
            )
            .map_err(|error| format!("prepare Vault snapshot tags: {error}"))?;
        let mut tags_by_note = BTreeMap::<String, Vec<String>>::new();
        let tag_rows = tags_statement
            .query_map(params![&vault_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| format!("query Vault snapshot tags: {error}"))?;
        for tag in tag_rows {
            let (slug, tag) = tag.map_err(|error| format!("read Vault snapshot tag: {error}"))?;
            tags_by_note.entry(slug).or_default().push(tag);
        }

        for note in &mut notes {
            note.metadata.tags = tags_by_note.get(&note.slug).cloned().unwrap_or_default();
        }
        drop(tags_statement);

        let note_bodies = match bodies {
            NoteBodies::Omit => BTreeMap::new(),
            NoteBodies::Load => {
                let mut statement = conn
                    .prepare("SELECT slug, content FROM vault_notes WHERE vault_id = ?1")
                    .map_err(|error| format!("prepare Vault snapshot note bodies: {error}"))?;
                let rows = statement
                    .query_map(params![&vault_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(|error| format!("query Vault snapshot note bodies: {error}"))?;
                let mut loaded = BTreeMap::new();
                for row in rows {
                    let (slug, content) =
                        row.map_err(|error| format!("read Vault snapshot note body: {error}"))?;
                    loaded.insert(slug, content);
                }
                loaded
            }
        };

        let layer_catalog_json: Option<String> = conn
            .query_row(
                "SELECT value FROM vault_snapshot_metadata WHERE vault_id = ?1 AND key = 'layer_catalog'",
                params![&vault_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("read Vault snapshot layer catalog: {error}"))?;
        let layer_catalog = match layer_catalog_json {
            Some(json) => serde_json::from_str(&json)
                .map_err(|error| format!("parse Vault snapshot layer catalog: {error}"))?,
            None => Vec::new(),
        };

        Ok(VaultSnapshotRead {
            notes,
            links,
            tags_by_note,
            note_bodies,
            layer_catalog,
        })
    }

    fn snapshot_count(
        &self,
        relation: SnapshotRelation,
        vault_id: VaultId,
    ) -> Result<usize, String> {
        let table = relation.table();
        let conn = self.read()?;
        let count = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE vault_id = ?1"),
                params![vault_id.to_string()],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|error| format!("count Vault snapshot rows in {table}: {error}"))?;
        usize::try_from(count)
            .map_err(|error| format!("count Vault snapshot rows in {table}: {error}"))
    }

    fn begin_vault_snapshot_attempt(&self, vault_id: VaultId) -> Result<u64, String> {
        let mut attempts = self
            .vault_snapshot_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let attempt = attempts
            .get(&vault_id)
            .copied()
            .unwrap_or_default()
            .checked_add(1)
            .ok_or_else(|| format!("Vault snapshot attempt counter overflowed for {vault_id}"))?;
        attempts.insert(vault_id, attempt);
        Ok(attempt)
    }

    fn mark_vault_snapshot_stale_if_current(
        &self,
        vault_id: VaultId,
        attempt: u64,
    ) -> Result<(), String> {
        let attempts = self
            .vault_snapshot_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if attempts.get(&vault_id).copied() != Some(attempt) {
            return Ok(());
        }
        let conn = self.connection()?;
        conn.execute(
            "UPDATE vault_snapshots SET freshness = 'stale' WHERE vault_id = ?1",
            params![vault_id.to_string()],
        )
        .map_err(|error| format!("mark Vault snapshot {vault_id} stale: {error}"))?;
        drop(attempts);
        Ok(())
    }

    /// Copy one Vault's published snapshot back into a fresh candidate cache:
    /// the exact inverse of [`SqliteCache::publish_vault_candidate`], and it
    /// must stay in step with it table for table.
    ///
    /// The build path decides what to re-embed by looking up each chunk's
    /// content hash *in the database it is writing to* (`preserve_existing_vectors`
    /// in `cache::populate`), and skips an unchanged note entirely on its
    /// stored hash/mtime/size. A candidate that starts empty therefore misses
    /// every lookup by construction. Seeding restores exactly the state the
    /// single-Vault startup path enjoys on its durable cache, so an unchanged
    /// Vault costs a row copy instead of a full re-embed.
    ///
    /// Reuse is safe here because vectors are keyed by a hash of the embedded
    /// input and `reset_if_embedder_changed` has already run: a model swap
    /// wipes the snapshot before anything can be seeded from it, so no vector
    /// can cross an embedding-space boundary. All work happens in one candidate
    /// transaction, so a partial seed is never visible — either the whole prior
    /// snapshot lands or the candidate stays empty.
    fn seed_candidate_from_snapshot(
        &self,
        vault_id: VaultId,
        candidate: &SqliteCache,
    ) -> Result<(), String> {
        let vault_id = vault_id.to_string();
        let source = self.connection()?;
        // Only a searchable generation is worth seeding. A structure-only one
        // has no vectors to reuse, and seeding it would be actively harmful:
        // its note rows carry current hashes/mtimes, so `upsert_note_if_changed`
        // would report every note `Unchanged`, skip chunking, and leave the
        // Vault permanently without vectors.
        if source
            .query_row(
                "SELECT 1 FROM vault_snapshots WHERE vault_id = ?1 AND searchable = 1",
                params![vault_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("look up the published Vault snapshot: {error}"))?
            .is_none()
        {
            return Ok(());
        }

        let mut target = candidate.connection()?;
        let tx = target
            .transaction()
            .map_err(|error| format!("start candidate seeding: {error}"))?;

        seed_metadata(&tx, &source, &vault_id)?;
        seed_notes(&tx, &source, &vault_id)?;
        seed_two_string_rows(
            &tx,
            &source,
            &vault_id,
            "SELECT source_slug, target_slug FROM vault_note_links WHERE vault_id = ?1",
            "INSERT INTO note_links(source_slug, target_slug) VALUES (?1, ?2)",
            "snapshot links",
        )?;
        seed_two_string_rows(
            &tx,
            &source,
            &vault_id,
            "SELECT note_slug, tag FROM vault_tags WHERE vault_id = ?1",
            "INSERT INTO tags(note_slug, tag) VALUES (?1, ?2)",
            "snapshot tags",
        )?;
        seed_chunks_and_vectors(&tx, &source, &vault_id)?;

        tx.commit()
            .map_err(|error| format!("commit candidate seeding: {error}"))
    }

    /// `searchable` records whether this generation carries vectors. A
    /// structure-only generation publishes with `false`; the embedding pass
    /// that follows republishes the same Vault with `true`.
    ///
    /// `freshness` is the caller's verdict on whether this generation still
    /// describes the authoritative Markdown. A build that held the Vault's
    /// foreground mutation guard from its first read to here publishes
    /// `Fresh`; one that released the guard across its embedding pass
    /// publishes `Stale` when a foreground mutation landed while it was
    /// released (issue #223). A stale generation still participates and still
    /// answers search — it is labelled, not withheld.
    fn publish_vault_candidate(
        &self,
        vault_id: VaultId,
        attempt: u64,
        candidate: &SqliteCache,
        embedder_identity: &str,
        searchable: bool,
        freshness: VaultSnapshotFreshness,
    ) -> Result<SnapshotPublication, String> {
        let source = candidate.read()?;
        let attempts = self
            .vault_snapshot_attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if attempts.get(&vault_id).copied() != Some(attempt) {
            return Ok(SnapshotPublication::Superseded);
        }
        let vault_id = vault_id.to_string();
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|error| format!("start Vault snapshot publication: {error}"))?;

        // Only what differs is written: an Index turn that changed nothing
        // commits nothing, and one that changed a note rewrites that note's
        // rows alone (#827). The result is still exactly the candidate's
        // generation, published in this one transaction (ADR-02).
        let freshness = match freshness {
            VaultSnapshotFreshness::Fresh => "fresh",
            VaultSnapshotFreshness::Stale => "stale",
        };
        tx.execute(
            "INSERT INTO vault_snapshots(vault_id, participating, freshness, searchable) \
             VALUES (?1, 1, ?2, ?3) \
             ON CONFLICT(vault_id) DO UPDATE SET participating = 1, \
             freshness = excluded.freshness, searchable = excluded.searchable \
             WHERE participating IS NOT 1 OR freshness IS NOT excluded.freshness \
             OR searchable IS NOT excluded.searchable",
            params![vault_id, freshness, i64::from(searchable)],
        )
        .map_err(|error| format!("record Vault snapshot: {error}"))?;

        sync_metadata(&tx, &source, &vault_id)?;
        let vault_key = assign_vault_key(&tx, &vault_id)?;
        sync_notes(&tx, &source, &vault_id, vault_key)?;
        sync_pairs(&tx, &source, &vault_id, &LINKS)?;
        sync_pairs(&tx, &source, &vault_id, &TAGS)?;
        // A searchable generation carries a vector for every chunk, so the
        // progress saved on the way to it has nothing left to resume. A
        // structure-only one does not, and the embedding pass that follows
        // it still needs that progress.
        if searchable {
            delete_saved_embeddings(&tx, &vault_id)?;
        }
        tx.execute(
            "INSERT INTO metadata(key, value) VALUES ('embedder_id', ?1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value \
             WHERE value IS NOT excluded.value",
            params![embedder_identity],
        )
        .map_err(|error| format!("stamp shared embedder identity: {error}"))?;

        let result = tx
            .commit()
            .map(|()| SnapshotPublication::Published)
            .map_err(|error| format!("commit Vault snapshot publication: {error}"));
        drop(attempts);
        result
    }
}

/// The integer this Vault's vectors are filed under, assigned on its first
/// publication and kept for the life of the cache. Read before it is written,
/// so a publication that changes nothing writes nothing here either.
fn assign_vault_key(tx: &Transaction<'_>, vault_id: &str) -> Result<i64, String> {
    let existing = tx
        .query_row(
            "SELECT vault_key FROM vault_keys WHERE vault_id = ?1",
            params![vault_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| format!("look up the Vault's vector key: {error}"))?;
    if let Some(vault_key) = existing {
        return Ok(vault_key);
    }
    tx.query_row(
        "INSERT INTO vault_keys(vault_id) VALUES (?1) RETURNING vault_key",
        params![vault_id],
        |row| row.get(0),
    )
    .map_err(|error| format!("assign the Vault's vector key: {error}"))
}

/// Make the Vault's snapshot metadata the candidate's, writing only the keys
/// whose value differs.
fn sync_metadata(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
) -> Result<(), String> {
    let wanted: BTreeMap<String, String> = string_rows(
        source,
        "SELECT key, value FROM metadata",
        [],
        "candidate metadata",
    )?;
    let published: BTreeMap<String, String> = string_rows(
        tx,
        "SELECT key, value FROM vault_snapshot_metadata WHERE vault_id = ?1",
        params![vault_id],
        "snapshot metadata",
    )?;
    for key in published.keys().filter(|key| !wanted.contains_key(*key)) {
        tx.execute(
            "DELETE FROM vault_snapshot_metadata WHERE vault_id = ?1 AND key = ?2",
            params![vault_id, key],
        )
        .map_err(|error| format!("remove snapshot metadata: {error}"))?;
    }
    for (key, value) in &wanted {
        if published.get(key) == Some(value) {
            continue;
        }
        tx.execute(
            "INSERT INTO vault_snapshot_metadata(vault_id, key, value) VALUES (?1, ?2, ?3) \
             ON CONFLICT(vault_id, key) DO UPDATE SET value = excluded.value",
            params![vault_id, key, value],
        )
        .map_err(|error| format!("copy candidate metadata: {error}"))?;
    }
    Ok(())
}

/// Every row of a two-text-column query, gathered into a map or a set.
fn string_rows<C: FromIterator<(String, String)>>(
    conn: &rusqlite::Connection,
    sql: &str,
    params: impl rusqlite::Params,
    label: &str,
) -> Result<C, String> {
    let mut statement = conn
        .prepare(sql)
        .map_err(|error| format!("prepare {label}: {error}"))?;
    let rows = statement
        .query_map(params, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| format!("query {label}: {error}"))?;
    rows.collect::<Result<_, _>>()
        .map_err(|error| format!("read {label}: {error}"))
}

/// The columns a note's row is published with, `slug` first, in one order for
/// the candidate's `notes` and the snapshot's `vault_notes`.
const NOTE_COLUMNS: [&str; 12] = [
    "slug",
    "title",
    "relative_path",
    "absolute_path",
    "content",
    "content_hash",
    "layer",
    "aliases_json",
    "frontmatter_json",
    "mtime_ns",
    "size_bytes",
    "indexed_at",
];
const NOTE_TITLE: usize = 1;
const NOTE_PATH: usize = 2;
const NOTE_CONTENT: usize = 4;

/// A chunk's columns, its vectors and the demoted vector's layer, `note_slug`
/// first. `KEYWORD_TEXT` names the column the snapshot stores and the
/// candidate does not: publication derives it from the chunk's content.
const CHUNK_COLUMNS: [&str; 13] = [
    "c.note_slug",
    "c.ordinal",
    "c.heading_path",
    "c.content",
    "c.byte_start",
    "c.byte_end",
    "c.content_hash",
    "c.tags",
    "c.aliases",
    KEYWORD_TEXT,
    "v.embedding",
    "d.embedding",
    "d.layer",
];
const KEYWORD_TEXT: &str = "c.keyword_text";
const CHUNK_CONTENT: usize = 3;

/// Which generation a digest or a row is read from.
#[derive(Clone, Copy)]
enum Generation<'a> {
    /// One Vault's rows in the shared cache.
    Published { vault_id: &'a str },
    /// The candidate a build filled, which holds that one Vault alone.
    Candidate,
}

impl Generation<'_> {
    fn notes_sql(self) -> String {
        let columns = NOTE_COLUMNS.join(", ");
        match self {
            Self::Published { .. } => {
                format!("SELECT {columns} FROM vault_notes WHERE vault_id = ?1")
            }
            Self::Candidate => format!("SELECT {columns} FROM notes"),
        }
    }

    fn chunks_sql(self) -> String {
        let (columns, chunks, vectors, scope) = match self {
            Self::Published { .. } => (
                CHUNK_COLUMNS.join(", "),
                "vault_chunks",
                "vault_chunk_vectors",
                "WHERE c.vault_id = ?1",
            ),
            Self::Candidate => (
                CHUNK_COLUMNS
                    .map(|column| {
                        if column == KEYWORD_TEXT {
                            "NULL"
                        } else {
                            column
                        }
                    })
                    .join(", "),
                "chunks",
                "chunk_vectors",
                "",
            ),
        };
        format!(
            "SELECT {columns} FROM {chunks} c \
             LEFT JOIN {vectors} v ON v.chunk_id = c.id \
             LEFT JOIN {vectors}_demoted d ON d.chunk_id = c.id \
             {scope} ORDER BY c.note_slug, c.ordinal, c.id"
        )
    }

    fn prepare<'conn>(
        self,
        conn: &'conn rusqlite::Connection,
        sql: &str,
        label: &str,
    ) -> Result<rusqlite::Statement<'conn>, String> {
        let mut statement = conn
            .prepare(sql)
            .map_err(|error| format!("prepare {label}: {error}"))?;
        if let Self::Published { vault_id } = self {
            statement
                .raw_bind_parameter(1, vault_id)
                .map_err(|error| format!("bind {label}: {error}"))?;
        }
        Ok(statement)
    }
}

/// What publication compares a note by: a digest of everything published for
/// it, and its path, which decides whether a changed note can be rewritten in
/// place.
#[derive(PartialEq, Eq)]
struct NoteDigest {
    digest: [u8; 32],
    relative_path: String,
}

/// Make the Vault's published notes the candidate's. A note whose digest
/// matches keeps every row and id it has. A changed note at the same path
/// gets its row updated and its chunks and text replaced, so the links other
/// notes hold to it stay where they are. A note that left, or whose path
/// changed, is deleted, and the candidate's new and moved notes are copied
/// in after every deletion: a note can take over a path or a slug that
/// another changed note held.
fn sync_notes(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
    vault_key: i64,
) -> Result<(), String> {
    let published = note_digests(tx, Generation::Published { vault_id })?;
    let candidate = note_digests(source, Generation::Candidate)?;
    let mut removed = Vec::new();
    let mut updated = Vec::new();
    for (slug, note) in &published {
        match candidate.get(slug) {
            Some(wanted) if wanted == note => {}
            Some(wanted) if wanted.relative_path == note.relative_path => {
                updated.push(slug.as_str())
            }
            _ => removed.push(slug.as_str()),
        }
    }
    let added = candidate
        .iter()
        .filter(|(slug, wanted)| {
            published
                .get(*slug)
                .is_none_or(|note| note.relative_path != wanted.relative_path)
        })
        .map(|(slug, _)| slug.as_str())
        .collect::<Vec<_>>();
    if removed.is_empty() && updated.is_empty() && added.is_empty() {
        return Ok(());
    }

    let mut text_rows = published_note_text_rows(tx, vault_id)?;
    for slug in &removed {
        clear_published_note(tx, vault_id, slug, text_rows.remove(*slug))?;
        tx.execute(
            "DELETE FROM vault_notes WHERE vault_id = ?1 AND slug = ?2",
            params![vault_id, slug],
        )
        .map_err(|error| format!("remove published note: {error}"))?;
    }
    for slug in updated {
        clear_published_note(tx, vault_id, slug, text_rows.remove(slug))?;
        copy_note(tx, source, vault_id, vault_key, slug, NoteRow::Update)?;
    }
    for slug in added {
        copy_note(tx, source, vault_id, vault_key, slug, NoteRow::Insert)?;
    }
    Ok(())
}

/// One digest per note slug, over the note's row and then its chunks in
/// order, keyword text and vectors included.
fn note_digests(
    conn: &rusqlite::Connection,
    generation: Generation<'_>,
) -> Result<BTreeMap<String, NoteDigest>, String> {
    let mut notes: BTreeMap<String, (blake3::Hasher, String)> = BTreeMap::new();
    let mut statement = generation.prepare(conn, &generation.notes_sql(), "notes")?;
    let mut rows = statement.raw_query();
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("read notes: {error}"))?
    {
        let slug: String = row
            .get(0)
            .map_err(|error| format!("read note slug: {error}"))?;
        let relative_path: String = row
            .get(NOTE_PATH)
            .map_err(|error| format!("read note path: {error}"))?;
        let mut hasher = blake3::Hasher::new();
        for column in 1..NOTE_COLUMNS.len() {
            let value = row
                .get_ref(column)
                .map_err(|error| format!("read note: {error}"))?;
            digest_value(&mut hasher, value);
        }
        notes.insert(slug, (hasher, relative_path));
    }

    let mut statement = generation.prepare(conn, &generation.chunks_sql(), "chunks")?;
    let mut rows = statement.raw_query();
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("read chunks: {error}"))?
    {
        let slug: String = row
            .get(0)
            .map_err(|error| format!("read chunk note: {error}"))?;
        // A chunk always has its note: both sides constrain it by foreign
        // key. One that somehow did not would only make its note differ.
        let (hasher, _) = notes.entry(slug).or_default();
        // Marks where one chunk starts, so two chunks cannot hash like one.
        hasher.update(b"chunk");
        for (column, name) in CHUNK_COLUMNS.iter().enumerate().skip(1) {
            if *name == KEYWORD_TEXT && matches!(generation, Generation::Candidate) {
                let content: String = row
                    .get(CHUNK_CONTENT)
                    .map_err(|error| format!("read chunk: {error}"))?;
                let keyword = super::keyword::keyword_index_text(&content);
                digest_value(
                    hasher,
                    match &keyword {
                        Some(text) => rusqlite::types::ValueRef::Text(text.as_bytes()),
                        None => rusqlite::types::ValueRef::Null,
                    },
                );
                continue;
            }
            let value = row
                .get_ref(column)
                .map_err(|error| format!("read chunk: {error}"))?;
            digest_value(hasher, value);
        }
    }
    Ok(notes
        .into_iter()
        .map(|(slug, (hasher, relative_path))| {
            let digest = *hasher.finalize().as_bytes();
            (
                slug,
                NoteDigest {
                    digest,
                    relative_path,
                },
            )
        })
        .collect())
}

/// Feed one SQL value to a digest with its type and length, so no two
/// different rows can produce the same byte stream.
fn digest_value(hasher: &mut blake3::Hasher, value: rusqlite::types::ValueRef<'_>) {
    use rusqlite::types::ValueRef;
    let (tag, bytes): (u8, &[u8]) = match value {
        ValueRef::Null => (0, &[]),
        ValueRef::Integer(number) => {
            hasher.update(&[1]).update(&number.to_le_bytes());
            return;
        }
        ValueRef::Real(number) => {
            hasher.update(&[2]).update(&number.to_le_bytes());
            return;
        }
        ValueRef::Text(text) => (3, text),
        ValueRef::Blob(blob) => (4, blob),
    };
    hasher
        .update(&[tag])
        .update(&(bytes.len() as u64).to_le_bytes())
        .update(bytes);
}

/// The rowids of this Vault's note text rows, by slug. The note text table is
/// full-text, so finding one note's row means reading the Vault's: done once
/// per publication that changes anything.
fn published_note_text_rows(
    tx: &Transaction<'_>,
    vault_id: &str,
) -> Result<BTreeMap<String, Vec<i64>>, String> {
    let mut rows_by_slug: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut statement = tx
        .prepare("SELECT slug, rowid FROM vault_note_fts WHERE vault_id = ?1")
        .map_err(|error| format!("prepare note text rows: {error}"))?;
    let rows = statement
        .query_map(params![vault_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|error| format!("query note text rows: {error}"))?;
    for row in rows {
        let (slug, rowid) = row.map_err(|error| format!("read note text row: {error}"))?;
        rows_by_slug.entry(slug).or_default().push(rowid);
    }
    Ok(rows_by_slug)
}

/// Remove a published note's chunks, their vectors and keyword rows, and its
/// note text row, leaving the note row itself. Vectors and note text sit in
/// virtual tables no foreign key reaches, so they go by hand; deleting a
/// chunk fires the trigger that clears its keyword row.
fn clear_published_note(
    tx: &Transaction<'_>,
    vault_id: &str,
    slug: &str,
    text_rows: Option<Vec<i64>>,
) -> Result<(), String> {
    let chunk_ids = {
        let mut statement = tx
            .prepare_cached("SELECT id FROM vault_chunks WHERE vault_id = ?1 AND note_slug = ?2")
            .map_err(|error| format!("prepare published chunk ids: {error}"))?;
        statement
            .query_map(params![vault_id, slug], |row| row.get::<_, i64>(0))
            .map_err(|error| format!("query published chunk ids: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("read published chunk id: {error}"))?
    };
    for chunk_id in chunk_ids {
        tx.execute(
            "DELETE FROM vault_chunk_vectors WHERE chunk_id = ?1",
            params![chunk_id],
        )
        .map_err(|error| format!("remove published default vector: {error}"))?;
        tx.execute(
            "DELETE FROM vault_chunk_vectors_demoted WHERE chunk_id = ?1",
            params![chunk_id],
        )
        .map_err(|error| format!("remove published demoted vector: {error}"))?;
    }
    tx.execute(
        "DELETE FROM vault_chunks WHERE vault_id = ?1 AND note_slug = ?2",
        params![vault_id, slug],
    )
    .map_err(|error| format!("remove published chunks: {error}"))?;
    for rowid in text_rows.into_iter().flatten() {
        tx.execute(
            "DELETE FROM vault_note_fts WHERE rowid = ?1",
            params![rowid],
        )
        .map_err(|error| format!("remove published note text: {error}"))?;
    }
    Ok(())
}

/// Whether `copy_note` writes a new note row or updates the one the note
/// already has.
enum NoteRow {
    Insert,
    Update,
}

/// Copy one candidate note into the Vault's published generation: its row,
/// its note text row, its chunks with their vectors. `NoteRow::Update` is for
/// a note `clear_published_note` has just emptied.
fn copy_note(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
    vault_key: i64,
    slug: &str,
    write: NoteRow,
) -> Result<(), String> {
    let values = source
        .prepare_cached(&format!(
            "{} WHERE slug = ?1",
            Generation::Candidate.notes_sql()
        ))
        .map_err(|error| format!("prepare candidate note: {error}"))?
        .query_row(params![slug], |row| {
            (0..NOTE_COLUMNS.len())
                .map(|column| row.get::<_, rusqlite::types::Value>(column))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| format!("read candidate note {slug}: {error}"))?;
    let text = |column: usize| match &values[column] {
        rusqlite::types::Value::Text(text) => text.clone(),
        _ => String::new(),
    };
    let (title, relative_path, content) = (text(NOTE_TITLE), text(NOTE_PATH), text(NOTE_CONTENT));
    let sql = match write {
        NoteRow::Insert => format!(
            "INSERT INTO vault_notes(vault_id, {}) VALUES (?1, {})",
            NOTE_COLUMNS.join(", "),
            (2..=NOTE_COLUMNS.len() + 1)
                .map(|n| format!("?{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        NoteRow::Update => format!(
            "UPDATE vault_notes SET {} WHERE vault_id = ?1 AND slug = ?2",
            NOTE_COLUMNS
                .iter()
                .enumerate()
                .skip(1)
                .map(|(index, column)| format!("{column} = ?{}", index + 2))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    tx.execute(
        &sql,
        rusqlite::params_from_iter(
            std::iter::once(rusqlite::types::Value::Text(vault_id.to_string())).chain(values),
        ),
    )
    .map_err(|error| format!("copy candidate note: {error}"))?;
    tx.execute(
        "INSERT INTO vault_note_fts(vault_id, title, relative_path, content, slug) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![vault_id, title, relative_path, content, slug],
    )
    .map_err(|error| format!("copy candidate note FTS: {error}"))?;

    let mut statement = source
        .prepare_cached(
            "SELECT c.ordinal, c.heading_path, c.content, c.byte_start, c.byte_end, \
             c.content_hash, c.tags, c.aliases, v.embedding, d.embedding, d.layer \
             FROM chunks c \
             LEFT JOIN chunk_vectors v ON v.chunk_id = c.id \
             LEFT JOIN chunk_vectors_demoted d ON d.chunk_id = c.id \
             WHERE c.note_slug = ?1 ORDER BY c.id",
        )
        .map_err(|error| format!("prepare candidate chunks: {error}"))?;
    let rows = statement
        .query_map(params![slug], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<Vec<u8>>>(8)?,
                row.get::<_, Option<Vec<u8>>>(9)?,
                row.get::<_, Option<String>>(10)?,
            ))
        })
        .map_err(|error| format!("query candidate chunks: {error}"))?;
    for row in rows {
        let (
            ordinal,
            heading_path,
            content,
            byte_start,
            byte_end,
            content_hash,
            tags,
            aliases,
            default_embedding,
            demoted_embedding,
            demoted_layer,
        ) = row.map_err(|error| format!("read candidate chunk: {error}"))?;
        let chunk_id: i64 = tx
            .query_row(
                "INSERT INTO vault_chunks(vault_id, note_slug, ordinal, heading_path, content, \
                 byte_start, byte_end, content_hash, tags, aliases, keyword_text) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
                params![
                    vault_id,
                    slug,
                    ordinal,
                    heading_path,
                    content,
                    byte_start,
                    byte_end,
                    content_hash,
                    tags,
                    aliases,
                    super::keyword::keyword_index_text(&content),
                ],
                |row| row.get(0),
            )
            .map_err(|error| format!("copy candidate chunk: {error}"))?;
        if let Some(embedding) = default_embedding {
            tx.execute(
                "INSERT INTO vault_chunk_vectors(chunk_id, embedding, vault_key) VALUES (?1, ?2, ?3)",
                params![chunk_id, embedding, vault_key],
            )
            .map_err(|error| format!("copy candidate default vector: {error}"))?;
        }
        if let Some(embedding) = demoted_embedding {
            tx.execute(
                "INSERT INTO vault_chunk_vectors_demoted(chunk_id, embedding, layer, vault_key) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![chunk_id, embedding, demoted_layer, vault_key],
            )
            .map_err(|error| format!("copy candidate demoted vector: {error}"))?;
        }
    }
    Ok(())
}

/// A two-column relation published per Vault: links, and tags.
struct PublishedPairs {
    candidate: &'static str,
    published: &'static str,
    delete: &'static str,
    insert: &'static str,
    label: &'static str,
}

const LINKS: PublishedPairs = PublishedPairs {
    candidate: "SELECT source_slug, target_slug FROM note_links",
    published: "SELECT source_slug, target_slug FROM vault_note_links WHERE vault_id = ?1",
    delete: "DELETE FROM vault_note_links \
             WHERE vault_id = ?1 AND source_slug = ?2 AND target_slug = ?3",
    insert: "INSERT INTO vault_note_links(vault_id, source_slug, target_slug) VALUES (?1, ?2, ?3)",
    label: "links",
};

const TAGS: PublishedPairs = PublishedPairs {
    candidate: "SELECT note_slug, tag FROM tags",
    published: "SELECT note_slug, tag FROM vault_tags WHERE vault_id = ?1",
    delete: "DELETE FROM vault_tags WHERE vault_id = ?1 AND note_slug = ?2 AND tag = ?3",
    insert: "INSERT INTO vault_tags(vault_id, note_slug, tag) VALUES (?1, ?2, ?3)",
    label: "tags",
};

/// Make the Vault's published rows of one relation the candidate's, deleting
/// and inserting only the pairs that differ. Runs after the notes are synced,
/// so it also restores a pair the note sync's cascade took with a note that
/// was removed or moved.
fn sync_pairs(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
    relation: &PublishedPairs,
) -> Result<(), String> {
    let wanted: BTreeSet<(String, String)> =
        string_rows(source, relation.candidate, [], relation.label)?;
    let published: BTreeSet<(String, String)> =
        string_rows(tx, relation.published, params![vault_id], relation.label)?;
    for (first, second) in published.difference(&wanted) {
        tx.execute(relation.delete, params![vault_id, first, second])
            .map_err(|error| format!("remove published {}: {error}", relation.label))?;
    }
    for (first, second) in wanted.difference(&published) {
        tx.execute(relation.insert, params![vault_id, first, second])
            .map_err(|error| format!("copy candidate {}: {error}", relation.label))?;
    }
    Ok(())
}

fn delete_vault_snapshot(tx: &Transaction<'_>, vault_id: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM vault_chunk_vectors WHERE chunk_id IN \
         (SELECT id FROM vault_chunks WHERE vault_id = ?1)",
        params![vault_id],
    )
    .map_err(|error| format!("clear Vault default vectors: {error}"))?;
    tx.execute(
        "DELETE FROM vault_chunk_vectors_demoted WHERE chunk_id IN \
         (SELECT id FROM vault_chunks WHERE vault_id = ?1)",
        params![vault_id],
    )
    .map_err(|error| format!("clear Vault demoted vectors: {error}"))?;
    tx.execute(
        "DELETE FROM vault_note_fts WHERE vault_id = ?1",
        params![vault_id],
    )
    .map_err(|error| format!("clear Vault note FTS rows: {error}"))?;
    tx.execute(
        "DELETE FROM vault_snapshots WHERE vault_id = ?1",
        params![vault_id],
    )
    .map_err(|error| format!("clear Vault snapshot rows: {error}"))?;
    Ok(())
}

fn delete_saved_embeddings(tx: &Transaction<'_>, vault_id: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM vault_embedding_progress WHERE vault_id = ?1",
        params![vault_id],
    )
    .map_err(|error| format!("clear Vault saved embedding progress: {error}"))?;
    Ok(())
}

fn seed_metadata(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
) -> Result<(), String> {
    let mut statement = source
        .prepare(
            "SELECT key, value FROM vault_snapshot_metadata \
             WHERE vault_id = ?1 AND key != 'schema_version'",
        )
        .map_err(|error| format!("prepare snapshot metadata: {error}"))?;
    let rows = statement
        .query_map(params![vault_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| format!("query snapshot metadata: {error}"))?;
    for row in rows {
        let (key, value) = row.map_err(|error| format!("read snapshot metadata: {error}"))?;
        // The build reads back marker-set and embed-layer metadata to decide
        // whether every note needs a forced refresh. The candidate keeps its
        // own schema_version: a snapshot published before a schema change
        // records the old one, and the build's model check would take the
        // candidate for a cache waiting to migrate (ADR-50) and wipe it.
        tx.execute(
            "INSERT INTO metadata(key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|error| format!("seed snapshot metadata: {error}"))?;
    }
    Ok(())
}

fn seed_notes(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
) -> Result<(), String> {
    let mut statement = source
        .prepare(
            "SELECT slug, title, relative_path, absolute_path, content, content_hash, layer, \
                    aliases_json, frontmatter_json, mtime_ns, size_bytes, indexed_at FROM vault_notes WHERE vault_id = ?1",
        )
        .map_err(|error| format!("prepare snapshot notes: {error}"))?;
    let rows = statement
        .query_map(params![vault_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, i64>(9)?,
                row.get::<_, i64>(10)?,
                row.get::<_, i64>(11)?,
            ))
        })
        .map_err(|error| format!("query snapshot notes: {error}"))?;
    for row in rows {
        let (
            slug,
            title,
            relative_path,
            absolute_path,
            content,
            content_hash,
            layer,
            aliases_json,
            frontmatter_json,
            mtime_ns,
            size_bytes,
            indexed_at,
        ) = row.map_err(|error| format!("read snapshot note: {error}"))?;
        let note_id: i64 = tx
            .query_row(
                "INSERT INTO notes(slug, title, relative_path, absolute_path, content, \
                 content_hash, layer, aliases_json, frontmatter_json, mtime_ns, size_bytes, \
                 indexed_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                 RETURNING id",
                params![
                    slug,
                    title,
                    relative_path,
                    absolute_path,
                    content,
                    content_hash,
                    layer,
                    aliases_json,
                    frontmatter_json,
                    mtime_ns,
                    size_bytes,
                    indexed_at,
                ],
                |row| row.get(0),
            )
            .map_err(|error| format!("seed snapshot note: {error}"))?;
        // `notes` has no FTS trigger — the build maintains note_fts by hand, so
        // seeding must too or an unchanged note would publish without its row.
        tx.execute(
            "INSERT INTO note_fts(rowid, title, relative_path, content, slug) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![note_id, title, relative_path, content, slug],
        )
        .map_err(|error| format!("seed snapshot note FTS: {error}"))?;
    }
    Ok(())
}

fn seed_two_string_rows(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
    select: &str,
    insert: &str,
    label: &str,
) -> Result<(), String> {
    let mut statement = source
        .prepare(select)
        .map_err(|error| format!("prepare {label}: {error}"))?;
    let rows = statement
        .query_map(params![vault_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| format!("query {label}: {error}"))?;
    for row in rows {
        let (first, second) = row.map_err(|error| format!("read {label}: {error}"))?;
        tx.execute(insert, params![first, second])
            .map_err(|error| format!("seed {label}: {error}"))?;
    }
    Ok(())
}

fn seed_chunks_and_vectors(
    tx: &Transaction<'_>,
    source: &rusqlite::Connection,
    vault_id: &str,
) -> Result<(), String> {
    let mut statement = source
        .prepare(
            "SELECT c.note_slug, c.ordinal, c.heading_path, c.content, c.byte_start, \
                    c.byte_end, c.content_hash, c.tags, c.aliases, v.embedding, \
                    d.embedding, d.layer \
             FROM vault_chunks c \
             LEFT JOIN vault_chunk_vectors v ON v.chunk_id = c.id \
             LEFT JOIN vault_chunk_vectors_demoted d ON d.chunk_id = c.id \
             WHERE c.vault_id = ?1",
        )
        .map_err(|error| format!("prepare snapshot chunks: {error}"))?;
    let rows = statement
        .query_map(params![vault_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<Vec<u8>>>(9)?,
                row.get::<_, Option<Vec<u8>>>(10)?,
                row.get::<_, Option<String>>(11)?,
            ))
        })
        .map_err(|error| format!("query snapshot chunks: {error}"))?;
    for row in rows {
        let (
            note_slug,
            ordinal,
            heading_path,
            content,
            byte_start,
            byte_end,
            content_hash,
            tags,
            aliases,
            default_embedding,
            demoted_embedding,
            demoted_layer,
        ) = row.map_err(|error| format!("read snapshot chunk: {error}"))?;
        let chunk_id: i64 = tx
            .query_row(
                "INSERT INTO chunks(note_slug, ordinal, heading_path, content, byte_start, \
                 byte_end, content_hash, tags, aliases) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id",
                params![
                    note_slug,
                    ordinal,
                    heading_path,
                    content,
                    byte_start,
                    byte_end,
                    content_hash,
                    tags,
                    aliases,
                ],
                |row| row.get(0),
            )
            .map_err(|error| format!("seed snapshot chunk: {error}"))?;
        if let Some(embedding) = default_embedding {
            tx.execute(
                "INSERT INTO chunk_vectors(chunk_id, embedding) VALUES (?1, ?2)",
                params![chunk_id, embedding],
            )
            .map_err(|error| format!("seed snapshot default vector: {error}"))?;
        }
        if let Some(embedding) = demoted_embedding {
            tx.execute(
                "INSERT INTO chunk_vectors_demoted(chunk_id, embedding, layer) \
                 VALUES (?1, ?2, ?3)",
                params![chunk_id, embedding, demoted_layer],
            )
            .map_err(|error| format!("seed snapshot demoted vector: {error}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::str::FromStr;
    use std::sync::{Arc, Barrier};

    use tempfile::tempdir;

    use super::{NoteBodies, SnapshotPublication, VaultSnapshotFreshness, VaultSnapshotStatus};
    use crate::cache::SqliteCache;
    use crate::cache::{BuildHandles, BuildOptions};
    use crate::embed::{Embedder, StubEmbedder};
    use crate::search::LayerSelection;
    use crate::vault::VaultIndex;
    use crate::vault_registry::VaultId;
    use rusqlite::params;

    /// A snapshot row keeps the case its note's extension is written in
    /// (#675).
    #[test]
    fn a_note_extension_is_read_from_its_indexed_path() {
        assert_eq!(super::note_extension("/v/a/Upper.MD"), "MD");
        assert_eq!(super::note_extension("/v/Mixed.Md"), "Md");
        assert_eq!(super::note_extension("/v/plain.md"), "md");
        assert_eq!(super::note_extension("/v/odd"), "md");
    }

    struct NamedEmbedder {
        inner: StubEmbedder,
        identity: &'static str,
    }
    impl Embedder for NamedEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.inner.embed(texts)
        }
        fn embedding_dim(&self) -> usize {
            384
        }
        fn identity(&self) -> String {
            self.identity.to_string()
        }
        fn token_count(&self, text: &str, add: bool) -> Result<usize, String> {
            self.inner.token_count(text, add)
        }
    }

    /// Counts the texts actually sent for embedding, so a test can prove that a
    /// rebuild reused prior vectors instead of paying for them again.
    struct CountingEmbedder {
        inner: StubEmbedder,
        embedded: std::sync::atomic::AtomicUsize,
    }
    impl CountingEmbedder {
        fn new() -> Self {
            Self {
                inner: StubEmbedder::new(384),
                embedded: std::sync::atomic::AtomicUsize::new(0),
            }
        }
        fn embedded(&self) -> usize {
            self.embedded.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn reset(&self) {
            self.embedded.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }
    impl Embedder for CountingEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.embedded
                .fetch_add(texts.len(), std::sync::atomic::Ordering::Relaxed);
            self.inner.embed(texts)
        }
        fn embedding_dim(&self) -> usize {
            384
        }
        fn identity(&self) -> String {
            "counting-384".to_string()
        }
        fn token_count(&self, text: &str, add: bool) -> Result<usize, String> {
            self.inner.token_count(text, add)
        }
    }

    fn vault_id(value: &str) -> VaultId {
        VaultId::from_str(value).expect("known Vault ID")
    }

    fn index(files: &[(&str, &str)]) -> (tempfile::TempDir, VaultIndex) {
        let directory = tempdir().expect("tempdir");
        for (path, content) in files {
            let path = directory.path().join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
            std::fs::write(path, content).expect("write note");
        }
        let index = VaultIndex::build(directory.path()).expect("build index");
        (directory, index)
    }

    /// How many of a published generation's chunks carry a vector. Zero is the
    /// structure-only signature; search skips vectorless chunks, so this is
    /// exactly what separates a browsable Vault from a searchable one.
    fn vectored_chunks(cache: &SqliteCache, vault_id: VaultId) -> usize {
        let conn = cache.read().expect("read connection");
        conn.query_row(
            "SELECT COUNT(*) FROM vault_chunks c \
             WHERE c.vault_id = ?1 \
             AND (EXISTS (SELECT 1 FROM vault_chunk_vectors v WHERE v.chunk_id = c.id) \
                  OR EXISTS (SELECT 1 FROM vault_chunk_vectors_demoted d WHERE d.chunk_id = c.id))",
            params![vault_id.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .expect("count vectored chunks") as usize
    }

    #[test]
    fn structure_pass_publishes_browsable_rows_with_no_vectors() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[
            ("Home.md", "# Home\n\nhome body\n\n[[Shared]]"),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = CountingEmbedder::new();

        let published = cache
            .publish_vault_structure_snapshot(id, &index, &embedder, true)
            .expect("publish structure-only snapshot");

        assert!(published, "a Vault with no prior generation publishes one");
        assert_eq!(
            embedder.embedded(),
            0,
            "the structure pass must not embed anything: that is the wait it exists to remove"
        );
        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: false,
            }),
            "structural rows are current, so the generation is fresh but not searchable"
        );
        let read = cache
            .read_vault_snapshot(id, NoteBodies::Omit)
            .expect("read snapshot")
            .expect("snapshot participates")
            .read;
        assert_eq!(read.notes.len(), 2, "browsing has every Note");
        assert_eq!(read.links.len(), 1, "and the links between them");
        assert_eq!(vectored_chunks(&cache, id), 0);
    }

    /// Both passes of an Index turn hand the build their Vault, so every line
    /// either pass logs names it (issue #155).
    #[test]
    fn both_index_passes_log_their_vault_id() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[("Home.md", "# Home\n\nhome body")]);
        let logs = crate::config::log_capture::CapturedLogs::default();

        tracing::dispatcher::with_default(&logs.dispatch(tracing::Level::DEBUG), || {
            cache
                .publish_vault_structure_snapshot(id, &index, &StubEmbedder::new(384), true)
                .expect("publish structure-only snapshot");
            cache
                .replace_vault_snapshot(id, &index, &StubEmbedder::new(384))
                .expect("publish searchable snapshot");
        });

        let lines = logs.lines();
        for message in ["Preparing search index", "Search index ready"] {
            let matching: Vec<&String> =
                lines.iter().filter(|line| line.contains(message)).collect();
            assert_eq!(
                matching.len(),
                2,
                "one `{message}` line per pass: {lines:#?}"
            );
            for line in matching {
                assert!(line.contains(&format!("vault_id={id}")), "{line}");
            }
        }
    }

    /// The trap this design has to clear: the structure pass writes note rows
    /// carrying current hashes and mtimes. If the embedding pass seeded its
    /// candidate from them, every note would report `Unchanged`, chunking would
    /// be skipped, and the Vault would stay unsearchable forever.
    #[test]
    fn embedding_pass_after_a_structure_pass_still_vectors_every_chunk() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[
            ("Home.md", "# Home\n\nhome body\n\n[[Shared]]"),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = CountingEmbedder::new();

        cache
            .publish_vault_structure_snapshot(id, &index, &embedder, true)
            .expect("publish structure-only snapshot");
        assert_eq!(vectored_chunks(&cache, id), 0);

        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("publish the searchable generation");

        assert!(
            embedder.embedded() > 0,
            "the embedding pass must not be short-circuited by the structure pass's note rows"
        );
        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            })
        );
        assert_eq!(
            vectored_chunks(&cache, id),
            2,
            "every chunk carries a vector once the embedding pass has run"
        );
    }

    /// Publishing structure over an already-searchable Vault would take working
    /// search away for the length of every rebuild. Serving the prior
    /// generation marked stale is strictly better, so the structure pass only
    /// ever fires on a Vault's first index.
    #[test]
    fn structure_pass_is_a_no_op_once_a_vault_is_searchable() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[("Home.md", "# Home\n\nhome body")]);
        let embedder = CountingEmbedder::new();

        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("publish the searchable generation");
        let vectored = vectored_chunks(&cache, id);
        assert!(vectored > 0);

        let published = cache
            .publish_vault_structure_snapshot(id, &index, &embedder, true)
            .expect("structure pass runs without error");

        assert!(!published, "an already-searchable Vault publishes nothing");
        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            }),
            "search stays available across a rebuild"
        );
        assert_eq!(vectored_chunks(&cache, id), vectored);
    }

    /// Regression: retirement keeps a disabled Vault's rows and only clears
    /// participation, so its vectors survive. Re-enabling must not fire the
    /// structure pass over them — that publication deletes every retained
    /// vector, and the embedding pass that follows then has nothing to seed
    /// from, turning a row copy into a full re-embed of the whole Vault.
    #[test]
    fn re_enabling_a_disabled_vault_reuses_its_retained_vectors() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[
            ("Home.md", "# Home\n\nhome body"),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = CountingEmbedder::new();

        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("publish the searchable generation");
        assert!(embedder.embedded() > 0);
        cache
            .disable_vault_snapshot(id)
            .expect("retire the Vault without deleting its rows");

        // Re-enable: reconciliation clears participation again, then queues an
        // Index turn, which runs both passes.
        cache
            .disable_vault_snapshot(id)
            .expect("re-enable clears participation first");
        embedder.reset();
        let published = cache
            .publish_vault_structure_snapshot(id, &index, &embedder, true)
            .expect("structure pass runs without error");
        assert!(
            !published,
            "a disabled Vault's retained generation is still searchable, so the \
             structure pass must not replace it"
        );
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("republish on re-enable");

        assert_eq!(
            embedder.embedded(),
            0,
            "re-enabling an unchanged Vault must reuse its retained vectors, not re-embed it"
        );
        assert_eq!(vectored_chunks(&cache, id), 2);
    }

    /// Regression: every Index turn built its candidate in a fresh empty cache,
    /// so the build's content-hash reuse lookup could never hit and an
    /// unchanged Vault re-embedded itself in full — on every edit and every
    /// restart.
    #[test]
    fn rebuilding_an_unchanged_vault_reuses_its_published_vectors() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[
            ("Home.md", "# Home\n\nhome body\n\n[[Shared]]"),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = CountingEmbedder::new();

        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("publish the first snapshot");
        let first_pass = embedder.embedded();
        assert!(first_pass > 0, "the first build must embed something");

        embedder.reset();
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("rebuild the unchanged Vault");
        assert_eq!(
            embedder.embedded(),
            0,
            "an unchanged Vault must reuse every published vector"
        );

        // Reuse must not cost the snapshot any content.
        assert_eq!(cache.snapshot_note_count(id).expect("notes"), 2);
        assert_eq!(cache.snapshot_chunk_count(id).expect("chunks"), 2);
        assert_eq!(cache.snapshot_link_count(id).expect("links"), 1);
        assert_eq!(
            cache
                .snapshot_note_content(id, "home")
                .expect("content")
                .as_deref(),
            Some("# Home\n\nhome body\n\n[[Shared]]")
        );
    }

    /// sqlite-vec never frees the SQL it formats to write or delete a text
    /// metadata value longer than 12 bytes (asg017/sqlite-vec#265). A
    /// publication deletes and rewrites the vectors of every note that
    /// changed, so a 36-byte Vault ID stored that way leaked two strings per
    /// rewritten chunk, without limit (#600). The Vault here alternates
    /// between two versions, so every publication rewrites every vector:
    /// republishing an unchanged Vault writes none (#827) and would prove
    /// nothing.
    ///
    /// `sqlite3_memory_used` counts for the whole process and other tests run
    /// beside this one, so the measurement runs alone in a child process.
    #[test]
    fn republishing_a_vault_does_not_grow_sqlite_memory() {
        const ALONE: &str = "HATCHDOOR_TEST_PUBLISH_MEMORY_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "cache::vault_snapshots::tests::republishing_a_vault_does_not_grow_sqlite_memory",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(ALONE, "1")
                .output()
                .expect("run the measurement in its own process");
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "the measurement failed or did not run:\n{stdout}\n{stderr}"
            );
            return;
        }

        let directory = tempdir().expect("tempdir");
        let cache = SqliteCache::open(directory.path().join("cache.sqlite3"), 384).expect("open");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let version = |label: &str| {
            let notes = (0..200)
                .map(|n| {
                    (
                        format!("Note {n}.md"),
                        format!("# Note {n}\n\n{label} body of note {n}"),
                    )
                })
                .collect::<Vec<_>>();
            let files = notes
                .iter()
                .map(|(path, content)| (path.as_str(), content.as_str()))
                .collect::<Vec<_>>();
            index(&files)
        };
        let (_first_vault, first) = version("first");
        let (_second_vault, second) = version("second");
        let embedder = StubEmbedder::new(384);
        let publications = std::cell::Cell::new(0_usize);
        let publish = || {
            let index = if publications.get().is_multiple_of(2) {
                &first
            } else {
                &second
            };
            publications.set(publications.get() + 1);
            assert_eq!(
                cache
                    .replace_vault_snapshot(id, index, &embedder)
                    .expect("publish"),
                SnapshotPublication::Published
            );
        };

        for _ in 0..5 {
            publish();
        }
        let warm = unsafe { rusqlite::ffi::sqlite3_memory_used() };
        for _ in 0..20 {
            publish();
        }
        let grown = unsafe { rusqlite::ffi::sqlite3_memory_used() } - warm;
        println!("SQLite memory grew {grown} bytes over 20 publications");
        // The leak this guards against costs about 4,000 strings here, over
        // 400 KB. What remains is allocator and page-cache noise.
        assert!(
            grown < 64 * 1024,
            "SQLite memory grew {grown} bytes over 20 publications"
        );
    }

    #[test]
    fn editing_one_note_re_embeds_only_that_note() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, first_index) = index(&[
            ("Home.md", "# Home\n\nhome body"),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &first_index, &embedder)
            .expect("publish the first snapshot");

        std::fs::write(
            directory.path().join("Home.md"),
            "# Home\n\nhome body, rewritten",
        )
        .expect("edit one note");
        let edited = VaultIndex::build(directory.path()).expect("rebuild index");
        embedder.reset();
        cache
            .replace_vault_snapshot(id, &edited, &embedder)
            .expect("rebuild after the edit");

        assert_eq!(
            embedder.embedded(),
            1,
            "only the edited note's chunk may be re-embedded"
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "home")
                .expect("content")
                .as_deref(),
            Some("# Home\n\nhome body, rewritten"),
            "the edit must still reach the published snapshot"
        );
    }

    /// A slug is derived from a note's filename alone, so two notes with the
    /// same stem in different folders compete for it and the index build hands
    /// it to whichever path sorts first. The Index turn seeds its candidate
    /// from the published snapshot, where the old holder still owns the slug,
    /// so the new note's insert used to hit `notes.slug` and fail the turn -
    /// forever, since the next turn seeds from the same unchanged snapshot
    /// (issue #226).
    #[test]
    fn a_duplicate_filename_stem_in_another_folder_publishes_a_fresh_generation() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, first_index) = index(&[
            ("Home.md", "# Home\n\nhome body"),
            ("Projects/Overview.md", "# Overview\n\nprojects body"),
        ]);
        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &first_index, &embedder)
            .expect("publish the first snapshot");

        std::fs::create_dir_all(directory.path().join("Archive")).expect("archive dir");
        std::fs::write(
            directory.path().join("Archive/Overview.md"),
            "# Overview\n\narchive body",
        )
        .expect("add the colliding note");
        let collided = VaultIndex::build(directory.path()).expect("rebuild index");
        embedder.reset();

        cache
            .replace_vault_snapshot(id, &collided, &embedder)
            .expect("a duplicate filename stem must not fail the Index turn");

        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            }),
            "the turn succeeded, so collection reads must stop reporting a stale \
             participant - a collection read's `partial` is exactly \
             `any(state != Fresh)` over these participants"
        );
        let read = cache
            .read_vault_snapshot(id, NoteBodies::Omit)
            .expect("read snapshot")
            .expect("snapshot participates")
            .read;
        assert_eq!(read.notes.len(), 3, "every visible note is published");
        assert_eq!(
            cache
                .snapshot_note_content(id, "overview")
                .expect("content")
                .as_deref(),
            Some("# Overview\n\narchive body"),
            "the earlier-sorting path holds the undecorated slug"
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "overview-2")
                .expect("content")
                .as_deref(),
            Some("# Overview\n\nprojects body"),
            "the note that lost the slug stays reachable under its new one"
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "home")
                .expect("content")
                .as_deref(),
            Some("# Home\n\nhome body"),
            "the untouched note is unaffected"
        );
        assert_eq!(
            embedder.embedded(),
            2,
            "only the new note and the one whose slug moved may be re-embedded: \
             an unchanged note still reuses its published vectors"
        );
    }

    /// The wedge this bug produced: the prior generation is retained and marked
    /// stale by a failed turn, and nothing republishes it. One successful turn
    /// over the same duplicate-stem Vault has to clear that on its own, with no
    /// file deleted and no cache wiped. The failed turn is staged here through
    /// the one failure mode a fixed build still has - a Vault that reads as
    /// empty - because the slug collision itself can no longer fail a turn; what
    /// matters is that recovery seeds from the same stale published snapshot the
    /// real wedge leaves behind.
    #[test]
    fn a_stale_snapshot_recovers_on_the_first_turn_that_indexes_a_duplicate_stem() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, first_index) =
            index(&[("Projects/Overview.md", "# Overview\n\nprojects body")]);
        let embedder = StubEmbedder::new(384);
        cache
            .replace_vault_snapshot(id, &first_index, &embedder)
            .expect("publish the first snapshot");

        std::fs::create_dir_all(directory.path().join("Archive")).expect("archive dir");
        std::fs::write(
            directory.path().join("Archive/Overview.md"),
            "# Overview\n\narchive body",
        )
        .expect("add the colliding note");
        let collided = VaultIndex::build(directory.path()).expect("rebuild index");

        // Strand the Vault exactly where a failed turn leaves it: the prior
        // generation retained, searchable, and flagged stale.
        std::fs::remove_file(directory.path().join("Archive/Overview.md")).expect("remove");
        std::fs::remove_file(directory.path().join("Projects/Overview.md")).expect("remove");
        assert!(
            cache
                .replace_vault_snapshot(id, &collided, &embedder)
                .is_err(),
            "a turn that can read nothing must fail and retain the prior generation"
        );
        assert_eq!(
            cache
                .snapshot_status(id)
                .expect("read status")
                .map(|status| status.freshness),
            Some(VaultSnapshotFreshness::Stale),
            "the Vault is now wedged the way the report describes"
        );

        std::fs::write(
            directory.path().join("Projects/Overview.md"),
            "# Overview\n\nprojects body",
        )
        .expect("restore");
        std::fs::write(
            directory.path().join("Archive/Overview.md"),
            "# Overview\n\narchive body",
        )
        .expect("restore");

        cache
            .replace_vault_snapshot(id, &collided, &embedder)
            .expect("one successful turn must clear the wedge");

        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            }),
            "recovery takes no manual intervention"
        );
        assert_eq!(
            cache
                .read_vault_snapshot(id, NoteBodies::Omit)
                .expect("read snapshot")
                .expect("snapshot participates")
                .read
                .notes
                .len(),
            2,
            "both same-stem notes are published"
        );
    }

    /// Reuse must never cross an embedding space: a different model wipes the
    /// shared cache before seeding can offer it anything.
    #[test]
    fn a_changed_embedder_re_embeds_instead_of_reusing_seeded_vectors() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[("Home.md", "# Home\n\nhome body")]);

        cache
            .replace_vault_snapshot(
                id,
                &index,
                &NamedEmbedder {
                    inner: StubEmbedder::new(384),
                    identity: "first-model-384",
                },
            )
            .expect("publish with the first model");

        let second = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index, &second)
            .expect("rebuild with a different model");
        assert!(
            second.embedded() > 0,
            "a model swap must re-embed rather than reuse the previous space"
        );
    }

    #[test]
    fn equal_note_identities_and_links_remain_isolated_by_vault_id() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_first_directory, first_index) = index(&[
            ("Home.md", "# Home\n\nfirst-only chunk\n\n[[Shared]]"),
            ("Shared.md", "# Shared\n\nfirst target"),
        ]);
        let (_second_directory, second_index) = index(&[
            ("Home.md", "# Home\n\nsecond-only chunk\n\n[[Shared]]"),
            ("Shared.md", "# Shared\n\nsecond target"),
        ]);
        let embedder = StubEmbedder::new(384);

        cache
            .replace_vault_snapshot(first, &first_index, &embedder)
            .expect("publish first Vault snapshot");
        cache
            .replace_vault_snapshot(second, &second_index, &embedder)
            .expect("publish second Vault snapshot");

        assert_eq!(cache.snapshot_note_count(first).expect("first notes"), 2);
        assert_eq!(cache.snapshot_note_count(second).expect("second notes"), 2);
        assert_eq!(cache.snapshot_link_count(first).expect("first links"), 1);
        assert_eq!(cache.snapshot_link_count(second).expect("second links"), 1);
        assert_eq!(cache.snapshot_chunk_count(first).expect("first chunks"), 2);
        assert_eq!(
            cache.snapshot_chunk_count(second).expect("second chunks"),
            2
        );
        assert_eq!(
            cache
                .snapshot_note_content(first, "home")
                .expect("first content")
                .as_deref(),
            Some("# Home\n\nfirst-only chunk\n\n[[Shared]]")
        );
        assert_eq!(
            cache
                .snapshot_note_content(second, "home")
                .expect("second content")
                .as_deref(),
            Some("# Home\n\nsecond-only chunk\n\n[[Shared]]")
        );
    }

    #[test]
    fn failed_reindex_keeps_the_prior_snapshot_stale_until_a_full_success_reenables_it() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let vault_id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_first_directory, first_index) = index(&[("Home.md", "# Home\n\nfirst")]);
        let (second_directory, second_index) = index(&[("Home.md", "# Home\n\nsecond")]);
        let working = StubEmbedder::new(384);

        cache
            .replace_vault_snapshot(vault_id, &first_index, &working)
            .expect("publish first snapshot");
        std::fs::remove_file(second_directory.path().join("Home.md"))
            .expect("make the pending reindex unreadable");
        let failed = cache.replace_vault_snapshot(vault_id, &second_index, &working);
        assert!(failed.is_err(), "the reindex must report its failure");
        assert_eq!(
            cache
                .snapshot_note_content(vault_id, "home")
                .expect("read retained content")
                .as_deref(),
            Some("# Home\n\nfirst")
        );
        assert_eq!(
            cache.snapshot_status(vault_id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Stale,
                searchable: true,
            })
        );

        cache
            .disable_vault_snapshot(vault_id)
            .expect("disable snapshot participation");
        assert_eq!(
            cache
                .snapshot_status(vault_id)
                .expect("read disabled status"),
            Some(VaultSnapshotStatus {
                participating: false,
                freshness: VaultSnapshotFreshness::Stale,
                searchable: true,
            })
        );

        std::fs::write(second_directory.path().join("Home.md"), "# Home\n\nsecond")
            .expect("restore the next full index source");
        cache
            .replace_vault_snapshot(vault_id, &second_index, &working)
            .expect("full reindex reenables the snapshot");
        assert_eq!(
            cache.snapshot_status(vault_id).expect("read fresh status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            })
        );
        assert_eq!(
            cache
                .snapshot_note_content(vault_id, "home")
                .expect("read replacement content")
                .as_deref(),
            Some("# Home\n\nsecond")
        );
    }

    #[test]
    fn one_vault_publication_is_atomic_for_readers_and_disconnect_is_vault_local() {
        let directory = tempdir().expect("tempdir");
        let cache = SqliteCache::open(directory.path().join("cache.sqlite3"), 384)
            .expect("open file cache");
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_old_directory, old_index) = index(&[("Home.md", "# Home\n\nold")]);
        let (_new_directory, new_index) = index(&[("Home.md", "# Home\n\nnew")]);
        let (_second_directory, second_index) = index(&[("Home.md", "# Home\n\nsecond")]);
        let embedder = StubEmbedder::new(384);

        cache
            .replace_vault_snapshot(first, &old_index, &embedder)
            .expect("publish first Vault's old snapshot");
        cache
            .replace_vault_snapshot(second, &second_index, &embedder)
            .expect("publish second Vault snapshot");

        let reader = cache.read().expect("checkout reader");
        reader
            .execute_batch("BEGIN")
            .expect("begin reader snapshot");
        let before: String = reader
            .query_row(
                "SELECT content FROM vault_notes WHERE vault_id = ?1 AND slug = 'home'",
                [first.to_string()],
                |row| row.get(0),
            )
            .expect("read old snapshot");
        assert_eq!(before, "# Home\n\nold");

        cache
            .replace_vault_snapshot(first, &new_index, &embedder)
            .expect("replace first Vault only");
        let held: String = reader
            .query_row(
                "SELECT content FROM vault_notes WHERE vault_id = ?1 AND slug = 'home'",
                [first.to_string()],
                |row| row.get(0),
            )
            .expect("reader retains a complete old snapshot");
        assert_eq!(held, "# Home\n\nold");
        reader
            .execute_batch("COMMIT")
            .expect("release reader snapshot");
        drop(reader);

        assert_eq!(
            cache
                .snapshot_note_content(first, "home")
                .expect("read replacement")
                .as_deref(),
            Some("# Home\n\nnew")
        );
        cache
            .disconnect_vault_snapshot(first)
            .expect("disconnect only first Vault");
        assert_eq!(cache.snapshot_status(first).expect("first status"), None);
        assert!(
            cache
                .read_vault_snapshot(first, NoteBodies::Omit)
                .expect("read disconnected snapshot")
                .is_none(),
            "a disconnected Vault must be unavailable, never an empty projection"
        );
        assert_eq!(cache.snapshot_note_count(first).expect("first rows"), 0);
        assert_eq!(
            cache
                .snapshot_note_content(second, "home")
                .expect("second snapshot remains")
                .as_deref(),
            Some("# Home\n\nsecond")
        );
    }

    #[test]
    fn a_superseded_publication_reports_that_it_published_nothing() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let vault_id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[("Home.md", "# Home\n\nsuperseded")]);
        let embedder = StubEmbedder::new(384);
        let candidate = SqliteCache::in_memory(384).expect("open candidate");
        candidate
            .replace_with_options(
                &index,
                &embedder,
                BuildHandles::default(),
                true,
                &BuildOptions::default(),
            )
            .expect("build candidate");

        let older = cache
            .begin_vault_snapshot_attempt(vault_id)
            .expect("begin older attempt");
        let _newer = cache
            .begin_vault_snapshot_attempt(vault_id)
            .expect("begin newer attempt");

        let publication = cache
            .publish_vault_candidate(
                vault_id,
                older,
                &candidate,
                &embedder.identity(),
                true,
                VaultSnapshotFreshness::Fresh,
            )
            .expect("a superseded attempt is not an error");
        assert_eq!(publication, SnapshotPublication::Superseded);
        assert_eq!(cache.snapshot_status(vault_id).expect("read status"), None);

        let published = cache
            .replace_vault_snapshot(vault_id, &index, &embedder)
            .expect("publish current attempt");
        assert_eq!(published, SnapshotPublication::Published);
    }

    #[test]
    fn older_failed_attempt_cannot_stale_a_newer_published_snapshot() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let vault_id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(&[("Home.md", "# Home\n\nfresh")]);
        let embedder = StubEmbedder::new(384);
        cache
            .replace_vault_snapshot(vault_id, &index, &embedder)
            .expect("publish fresh snapshot");

        let older = cache
            .begin_vault_snapshot_attempt(vault_id)
            .expect("begin older attempt");
        let _newer = cache
            .begin_vault_snapshot_attempt(vault_id)
            .expect("begin newer attempt");
        cache
            .mark_vault_snapshot_stale_if_current(vault_id, older)
            .expect("finish older failed attempt");

        assert_eq!(
            cache.snapshot_status(vault_id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Fresh,
                searchable: true,
            })
        );
    }

    #[test]
    fn model_change_wipes_other_vault_snapshots_before_partial_rebuild() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_first_directory, first_index) = index(&[("Home.md", "# Home\n\nfirst")]);
        let (_second_directory, second_index) = index(&[("Home.md", "# Home\n\nsecond")]);
        let old_model = StubEmbedder::new(384);
        let new_model = StubEmbedder::new(512);

        cache
            .replace_vault_snapshot(first, &first_index, &old_model)
            .expect("publish first old-model snapshot");
        cache
            .replace_vault_snapshot(second, &second_index, &old_model)
            .expect("publish second old-model snapshot");
        cache
            .replace_vault_snapshot(first, &first_index, &new_model)
            .expect("publish first rebuilt snapshot");

        assert!(
            cache
                .snapshot_status(first)
                .expect("first status")
                .expect("first rebuilt snapshot")
                .participating
        );
        assert_eq!(
            cache.snapshot_status(second).expect("second status"),
            None,
            "a partial rebuild must not leave old-model vectors participating"
        );
        assert_eq!(
            cache
                .get_metadata("embedder_id")
                .expect("embedder identity"),
            Some("stub-512".to_string())
        );
    }

    #[test]
    fn concurrent_same_dimension_model_changes_leave_one_shared_identity() {
        let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_a, first_index) = index(&[("Home.md", "# First")]);
        let (_b, second_index) = index(&[("Home.md", "# Second")]);
        let barrier = Arc::new(Barrier::new(2));
        std::thread::scope(|scope| {
            for (id, index, name) in [
                (first, &first_index, "model-a-384"),
                (second, &second_index, "model-b-384"),
            ] {
                let cache = cache.clone();
                let barrier = barrier.clone();
                scope.spawn(move || {
                    barrier.wait();
                    cache
                        .replace_vault_snapshot(
                            id,
                            index,
                            &NamedEmbedder {
                                inner: StubEmbedder::new(384),
                                identity: name,
                            },
                        )
                        .expect("publish");
                });
            }
        });
        let global = cache
            .get_metadata("embedder_id")
            .expect("global")
            .expect("identity");
        let conn = cache.connection().expect("conn");
        let mut stmt = conn
            .prepare("SELECT value FROM vault_snapshot_metadata WHERE key = 'embedder_id'")
            .expect("metadata");
        let identities = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("rows");
        assert!(!identities.is_empty());
        assert!(identities.iter().all(|identity| identity == &global));
    }

    #[test]
    fn snapshot_and_production_populate_share_one_model_epoch() {
        let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
        let vault = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_a, snapshot_index) = index(&[("Snapshot.md", "# Snapshot")]);
        let (_b, legacy_index) = index(&[("Legacy.md", "# Legacy")]);
        let barrier = Arc::new(Barrier::new(2));
        std::thread::scope(|scope| {
            let cache_a = cache.clone();
            let barrier_a = barrier.clone();
            scope.spawn(move || {
                barrier_a.wait();
                cache_a
                    .replace_vault_snapshot(
                        vault,
                        &snapshot_index,
                        &NamedEmbedder {
                            inner: StubEmbedder::new(384),
                            identity: "model-a-384",
                        },
                    )
                    .expect("snapshot");
            });
            let cache_b = cache.clone();
            let barrier_b = barrier.clone();
            scope.spawn(move || {
                barrier_b.wait();
                cache_b
                    .replace_from_index_with_progress(
                        &legacy_index,
                        &NamedEmbedder {
                            inner: StubEmbedder::new(384),
                            identity: "model-b-384",
                        },
                        None,
                        true,
                    )
                    .expect("legacy");
            });
        });
        let global = cache
            .get_metadata("embedder_id")
            .expect("global")
            .expect("identity");
        let conn = cache.connection().expect("conn");
        let mut statement = conn
            .prepare("SELECT value FROM vault_snapshot_metadata WHERE key = 'embedder_id'")
            .expect("metadata");
        let identities = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("rows");
        assert!(identities.iter().all(|identity| identity == &global));
    }

    #[test]
    fn missing_global_identity_uses_vault_metadata_before_model_change() {
        let cache = SqliteCache::in_memory(384).expect("cache");
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_a, first_index) = index(&[("Home.md", "# First")]);
        let (_b, second_index) = index(&[("Home.md", "# Second")]);
        let old = NamedEmbedder {
            inner: StubEmbedder::new(384),
            identity: "model-old-384",
        };
        let new = NamedEmbedder {
            inner: StubEmbedder::new(384),
            identity: "model-new-384",
        };
        cache
            .replace_vault_snapshot(first, &first_index, &old)
            .expect("old");
        cache
            .connection()
            .expect("conn")
            .execute("DELETE FROM metadata WHERE key = 'embedder_id'", [])
            .expect("drop global stamp");
        cache
            .replace_vault_snapshot(second, &second_index, &new)
            .expect("new");
        assert_eq!(cache.snapshot_status(first).expect("first"), None);
        assert_eq!(
            cache.get_metadata("embedder_id").expect("global"),
            Some("model-new-384".to_string())
        );
    }

    #[test]
    fn failing_global_identity_stamp_rolls_back_target_publication() {
        let cache = SqliteCache::in_memory(384).expect("cache");
        let first = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let second = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_a, first_index) = index(&[("Home.md", "# First")]);
        let (_b, second_index) = index(&[("Home.md", "# Second")]);
        let embedder = StubEmbedder::new(384);
        cache
            .replace_vault_snapshot(first, &first_index, &embedder)
            .expect("first");
        cache.connection().expect("conn").execute_batch("CREATE TRIGGER fail_embedder_stamp BEFORE INSERT ON metadata WHEN NEW.key = 'embedder_id' BEGIN SELECT RAISE(ABORT, 'stamp failed'); END;").expect("trigger");
        assert!(
            cache
                .replace_vault_snapshot(second, &second_index, &embedder)
                .is_err()
        );
        assert_eq!(cache.snapshot_status(second).expect("second"), None);
        assert!(
            cache
                .snapshot_status(first)
                .expect("first")
                .expect("snapshot")
                .participating
        );
        assert_eq!(
            cache.get_metadata("embedder_id").expect("global"),
            Some("stub-384".to_string())
        );
    }

    /// Embeds like [`CountingEmbedder`] under a chosen identity until `limit`
    /// texts are done, then panics on the next call: the way a crash or a
    /// restart cuts an Index turn short partway through its embedding.
    struct InterruptingEmbedder {
        inner: StubEmbedder,
        identity: &'static str,
        limit: usize,
        embedded: std::sync::atomic::AtomicUsize,
    }
    impl Embedder for InterruptingEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            let done = self.embedded.load(std::sync::atomic::Ordering::Relaxed);
            if done + texts.len() > self.limit {
                panic!("the Index turn was interrupted after {done} chunks");
            }
            self.embedded
                .fetch_add(texts.len(), std::sync::atomic::Ordering::Relaxed);
            self.inner.embed(texts)
        }
        fn embedding_dim(&self) -> usize {
            384
        }
        fn identity(&self) -> String {
            self.identity.to_string()
        }
        fn token_count(&self, text: &str, add: bool) -> Result<usize, String> {
            self.inner.token_count(text, add)
        }
    }

    /// Run one embedding build that stops after `limit` chunks.
    fn interrupted_build(
        cache: &SqliteCache,
        vault_id: VaultId,
        index: &VaultIndex,
        identity: &'static str,
        limit: usize,
    ) {
        interrupted_build_with_layers(cache, vault_id, index, identity, limit, true);
    }

    fn interrupted_build_with_layers(
        cache: &SqliteCache,
        vault_id: VaultId,
        index: &VaultIndex,
        identity: &'static str,
        limit: usize,
        embed_layers: bool,
    ) {
        let embedder = InterruptingEmbedder {
            inner: StubEmbedder::new(384),
            identity,
            limit,
            embedded: std::sync::atomic::AtomicUsize::new(0),
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cache.replace_vault_snapshot_with_embed_layers(vault_id, index, &embedder, embed_layers)
        }));
        assert!(outcome.is_err(), "the build must have been interrupted");
        assert_eq!(
            embedder.embedded.load(std::sync::atomic::Ordering::Relaxed),
            limit,
            "the interrupted build embedded exactly {limit} chunks first"
        );
    }

    /// How many vectors this Vault has saved but not yet published.
    fn saved_vectors(cache: &SqliteCache, vault_id: VaultId) -> usize {
        let conn = cache.read().expect("read connection");
        conn.query_row(
            "SELECT COUNT(*) FROM vault_embedding_progress WHERE vault_id = ?1",
            params![vault_id.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .expect("count saved vectors") as usize
    }

    const THREE_NOTES: &[(&str, &str)] = &[
        ("A.md", "# A\n\nalpha body"),
        ("B.md", "# B\n\nbravo body"),
        ("C.md", "# C\n\ncharlie body"),
    ];

    /// ADR-35 decisions 1 and 2: an interrupted first build keeps the vectors
    /// it computed, the Vault is not searchable from them, and the next build
    /// embeds only what the first did not save.
    #[test]
    fn an_interrupted_build_resumes_from_the_vectors_it_saved() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        let same_model = NamedEmbedder {
            inner: StubEmbedder::new(384),
            identity: "counting-384",
        };
        cache
            .publish_vault_structure_snapshot(id, &index, &same_model, true)
            .expect("publish structure-only snapshot");

        interrupted_build(&cache, id, &index, "counting-384", 2);

        assert_eq!(
            saved_vectors(&cache, id),
            2,
            "both finished chunks are saved"
        );
        let status = cache
            .snapshot_status(id)
            .expect("read status")
            .expect("snapshot");
        assert!(
            !status.searchable,
            "saved progress must never make a partly embedded Vault searchable"
        );
        assert_eq!(
            vectored_chunks(&cache, id),
            0,
            "no partial vector reaches the searchable tables"
        );
        let query = StubEmbedder::new(384)
            .embed(&["alpha body".to_string()])
            .expect("embed query")
            .remove(0);
        let hits = cache
            .vault_semantic_search_layered_with_vector(
                &cache.read().expect("read"),
                &[id],
                &query,
                10,
                &crate::search::LayerSelection::All,
            )
            .expect("semantic search");
        assert!(
            hits.is_empty(),
            "search finds nothing from the partial work: {hits:?}"
        );

        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("the resumed build publishes");
        assert_eq!(
            embedder.embedded(),
            1,
            "the resumed build embeds only the chunk the interrupted one did not save"
        );
        assert_eq!(vectored_chunks(&cache, id), 3);
        assert!(
            cache
                .snapshot_status(id)
                .expect("read status")
                .expect("snapshot")
                .searchable
        );
        assert_eq!(
            saved_vectors(&cache, id),
            0,
            "publication takes over the saved vectors, so they do not pile up"
        );
    }

    /// A Vault that already answers search keeps answering from its prior
    /// generation, marked stale, while an interrupted rebuild's vectors sit
    /// unpublished.
    #[test]
    fn an_interrupted_rebuild_keeps_serving_the_prior_generation() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, first_index) = index(THREE_NOTES);
        cache
            .replace_vault_snapshot(id, &first_index, &StubEmbedder::new(384))
            .expect("publish the first generation");
        for (path, body) in [
            ("A.md", "# A\n\nalpha, edited"),
            ("B.md", "# B\n\nbravo, edited"),
        ] {
            std::fs::write(directory.path().join(path), body).expect("edit note");
        }
        let edited = VaultIndex::build(directory.path()).expect("rebuild index");

        // The executor marks the snapshot stale for the length of the turn.
        cache.mark_vault_snapshot_stale(id).expect("mark stale");
        interrupted_build(&cache, id, &edited, "stub-384", 1);

        assert_eq!(
            cache.snapshot_status(id).expect("read status"),
            Some(VaultSnapshotStatus {
                participating: true,
                freshness: VaultSnapshotFreshness::Stale,
                searchable: true,
            })
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "a")
                .expect("content")
                .as_deref(),
            Some("# A\n\nalpha body"),
            "search still reads the prior generation, not the partial rebuild"
        );
        assert_eq!(saved_vectors(&cache, id), 1);

        let embedder = NamedCountingEmbedder::new("stub-384");
        cache
            .replace_vault_snapshot(id, &edited, &embedder)
            .expect("the resumed rebuild publishes");
        assert_eq!(embedder.embedded(), 1, "one edited chunk was saved already");
        assert_eq!(
            cache
                .snapshot_note_content(id, "b")
                .expect("content")
                .as_deref(),
            Some("# B\n\nbravo, edited")
        );
        assert_eq!(vectored_chunks(&cache, id), 3);
    }

    /// A different search model means a different vector space, so nothing
    /// saved under the old one may be reused, and it is thrown away.
    #[test]
    fn a_changed_embedder_discards_saved_progress() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        let old_model = NamedEmbedder {
            inner: StubEmbedder::new(384),
            identity: "old-model-384",
        };
        cache
            .publish_vault_structure_snapshot(id, &index, &old_model, true)
            .expect("structure under the old model");

        interrupted_build(&cache, id, &index, "old-model-384", 2);
        assert_eq!(saved_vectors(&cache, id), 2);

        // The new model's first build is itself interrupted after one chunk,
        // so nothing has been published to hide what happened to the rest.
        interrupted_build(&cache, id, &index, "counting-384", 1);
        assert_eq!(
            saved_vectors(&cache, id),
            1,
            "only the new model's own chunk is saved; the old model's are discarded"
        );

        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("the new model's build publishes");
        assert_eq!(
            embedder.embedded(),
            2,
            "nothing the old model saved is reused"
        );
    }

    /// Even when no published generation carries the old model's identity
    /// (so the cache-wide reset has nothing to compare against), saved
    /// progress still records its own model and is discarded on a mismatch.
    #[test]
    fn saved_progress_carries_its_own_model_identity() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let other = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_other_directory, other_index) = index(THREE_NOTES);
        let (_directory, index) = index(THREE_NOTES);

        interrupted_build(&cache, id, &index, "old-model-384", 2);
        interrupted_build(&cache, other, &other_index, "old-model-384", 1);
        assert_eq!(cache.get_metadata("embedder_id").expect("identity"), None);

        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("publish");
        assert_eq!(embedder.embedded(), 3);
        assert_eq!(
            saved_vectors(&cache, other),
            0,
            "another Vault's old-model vectors are discarded too, not left to linger"
        );
    }

    /// Reuse is by content: a note edited between the two builds is
    /// re-embedded, and the unchanged notes' saved vectors are reused.
    #[test]
    fn a_note_edited_between_builds_is_re_embedded() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, index_before) = index(THREE_NOTES);

        // Notes embed in path order, so A and B are saved and C is not.
        interrupted_build(&cache, id, &index_before, "counting-384", 2);
        std::fs::write(directory.path().join("A.md"), "# A\n\nalpha, edited").expect("edit A");
        let index_after = VaultIndex::build(directory.path()).expect("rebuild index");

        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index_after, &embedder)
            .expect("publish");
        assert_eq!(
            embedder.embedded(),
            2,
            "the edited A and the never-saved C are embedded; B is reused"
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "a")
                .expect("content")
                .as_deref(),
            Some("# A\n\nalpha, edited")
        );
    }

    /// Saved progress for content that has left the Vault is dropped by the
    /// next build rather than kept forever.
    #[test]
    fn saved_vectors_for_content_no_longer_in_the_vault_are_dropped() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, index_before) = index(&[
            ("A.md", "# A\n\nalpha body"),
            ("B.md", "# B\n\nbravo body"),
            ("C.md", "# C\n\ncharlie body"),
            ("D.md", "# D\n\ndelta body"),
        ]);

        interrupted_build(&cache, id, &index_before, "stub-384", 2);
        assert_eq!(saved_vectors(&cache, id), 2);
        std::fs::remove_file(directory.path().join("A.md")).expect("delete A");
        let index_after = VaultIndex::build(directory.path()).expect("rebuild index");

        // B is saved and reused, so this build embeds C, then stops at D.
        interrupted_build(&cache, id, &index_after, "stub-384", 1);
        assert_eq!(
            saved_vectors(&cache, id),
            2,
            "B and C are kept; the deleted A's vector is not"
        );
    }

    /// A note a build cannot read is missing from its workload, not gone from
    /// the Vault, so its saved vectors survive the prune.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_note_keeps_its_saved_vectors() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: `geteuid` reads the process's effective user and cannot fail.
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads a file whatever its permissions say
        }
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (directory, index_before) = index(THREE_NOTES);

        interrupted_build(&cache, id, &index_before, "stub-384", 2);
        // Not invalid UTF-8: such a note is now indexed lossily (#637).
        let note = directory.path().join("A.md");
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o000))
            .expect("make A unreadable");
        let index_after = VaultIndex::build(directory.path()).expect("rebuild index");

        // B is reused and C is the first thing embedded, which stops it.
        interrupted_build(&cache, id, &index_after, "stub-384", 0);
        assert_eq!(
            saved_vectors(&cache, id),
            2,
            "A's saved vector outlives a pass that could not read A"
        );
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o644)).expect("restore A");
    }

    /// Removing a Vault deletes its saved progress; disabling keeps it, the
    /// way disabling keeps the rest of its disposable rows.
    #[test]
    fn removing_a_vault_deletes_its_saved_progress_and_disabling_keeps_it() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let kept = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let removed = vault_id("22345678-1234-4567-89ab-1234567890ab");
        let (_a, kept_index) = index(THREE_NOTES);
        let (_b, removed_index) = index(THREE_NOTES);
        cache
            .publish_vault_structure_snapshot(kept, &kept_index, &StubEmbedder::new(384), true)
            .expect("structure");
        interrupted_build(&cache, kept, &kept_index, "stub-384", 2);
        interrupted_build(&cache, removed, &removed_index, "stub-384", 1);

        cache.disable_vault_snapshot(kept).expect("disable");
        cache
            .disconnect_vault_snapshot(removed)
            .expect("disconnect");

        assert_eq!(
            saved_vectors(&cache, kept),
            2,
            "disabling keeps saved progress"
        );
        assert_eq!(saved_vectors(&cache, removed), 0, "removal deletes it");
    }

    /// Removing a Vault while its Index turn is still embedding: the turn runs
    /// on, but nothing it computes afterwards is saved, and it publishes
    /// nothing, so the removal stays the last word on the Vault's rows.
    #[test]
    fn a_vault_removed_mid_build_gets_no_progress_written_back() {
        struct RemovingEmbedder<'a> {
            inner: StubEmbedder,
            cache: &'a SqliteCache,
            vault_id: VaultId,
            calls: std::sync::atomic::AtomicUsize,
        }
        impl Embedder for RemovingEmbedder<'_> {
            fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
                if self
                    .calls
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    == 1
                {
                    self.cache
                        .disconnect_vault_snapshot(self.vault_id)
                        .expect("remove the Vault mid-build");
                }
                self.inner.embed(texts)
            }
            fn embedding_dim(&self) -> usize {
                384
            }
            fn identity(&self) -> String {
                "stub-384".to_string()
            }
            fn token_count(&self, text: &str, add: bool) -> Result<usize, String> {
                self.inner.token_count(text, add)
            }
        }

        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        let embedder = RemovingEmbedder {
            inner: StubEmbedder::new(384),
            cache: &cache,
            vault_id: id,
            calls: std::sync::atomic::AtomicUsize::new(0),
        };

        let publication = cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("the build itself completes");

        assert_eq!(publication, SnapshotPublication::Superseded);
        assert_eq!(saved_vectors(&cache, id), 0);
        assert_eq!(cache.snapshot_status(id).expect("status"), None);
        assert!(cache.snapshot_vault_ids().expect("ids").is_empty());
    }

    /// A Vault whose only disposable state is saved progress (its structure
    /// pass never published) is still found and removed by reconciliation.
    #[test]
    fn a_vault_with_only_saved_progress_is_still_enumerated_for_cleanup() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        interrupted_build(&cache, id, &index, "stub-384", 1);
        assert_eq!(cache.snapshot_status(id).expect("status"), None);

        assert_eq!(cache.snapshot_vault_ids().expect("ids"), vec![id]);
    }

    /// The percentage carries across an interruption: the resumed build's
    /// first report counts the saved work as done.
    #[test]
    fn a_resumed_builds_first_progress_report_counts_saved_work() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        interrupted_build(&cache, id, &index, "stub-384", 2);

        let reports = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = reports.clone();
        cache
            .replace_vault_snapshot_with_embed_layers_and_progress(
                id,
                &index,
                &StubEmbedder::new(384),
                true,
                Some(Arc::new(move |progress| {
                    sink.lock().expect("reports").push(progress)
                })),
                None,
                None,
            )
            .expect("publish");

        let reports = reports.lock().expect("reports");
        let first = reports.first().expect("a progress report");
        assert_eq!(first.chunks_total, 3);
        assert_eq!(first.chunks_completed, 2, "the saved chunks count as done");
        assert!(first.tokens_completed > 0);
        assert!(first.tokens_completed < first.tokens_total);
        let last = reports.last().expect("a final report");
        assert_eq!(last.chunks_completed, 3);
        assert_eq!(last.tokens_completed, last.tokens_total);
    }

    /// Saved progress respects the embed-layers policy it was saved under.
    #[test]
    fn saved_progress_is_not_reused_under_the_other_embed_layers_policy() {
        let cache = SqliteCache::in_memory(384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        interrupted_build_with_layers(&cache, id, &index, "counting-384", 2, true);

        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot_with_embed_layers(id, &index, &embedder, false)
            .expect("publish");
        assert_eq!(embedder.embedded(), 3);
    }

    /// Saved progress is disposable: deleting the whole cache file still
    /// rebuilds the Vault correctly from Markdown.
    #[test]
    fn deleting_the_cache_with_saved_progress_still_rebuilds_from_markdown() {
        let state = tempdir().expect("state dir");
        let path = state.path().join("cache.sqlite");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_directory, index) = index(THREE_NOTES);
        {
            let cache = SqliteCache::open(&path, 384).expect("open cache");
            interrupted_build(&cache, id, &index, "counting-384", 2);
            assert_eq!(saved_vectors(&cache, id), 2);
        }
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }

        let cache = SqliteCache::open(&path, 384).expect("reopen cache");
        let embedder = CountingEmbedder::new();
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("rebuild");
        assert_eq!(embedder.embedded(), 3);
        assert_eq!(vectored_chunks(&cache, id), 3);
    }

    struct NamedCountingEmbedder {
        inner: CountingEmbedder,
        identity: &'static str,
    }
    impl NamedCountingEmbedder {
        fn new(identity: &'static str) -> Self {
            Self {
                inner: CountingEmbedder::new(),
                identity,
            }
        }
        fn embedded(&self) -> usize {
            self.inner.embedded()
        }
    }
    impl Embedder for NamedCountingEmbedder {
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.inner.embed(texts)
        }
        fn embedding_dim(&self) -> usize {
            384
        }
        fn identity(&self) -> String {
            self.identity.to_string()
        }
        fn token_count(&self, text: &str, add: bool) -> Result<usize, String> {
            self.inner.token_count(text, add)
        }
    }

    /// Every row identity this Vault has in the shared cache: a note's rowid,
    /// its full-text row, each chunk's id, each link's and tag's rowid. A
    /// publication that rewrites a row gives it a new one.
    fn published_row_ids(cache: &SqliteCache, vault_id: VaultId) -> Vec<String> {
        let conn = cache.read().expect("read connection");
        let vault_id = vault_id.to_string();
        let mut ids = Vec::new();
        for (label, sql) in [
            (
                "note",
                "SELECT slug, rowid FROM vault_notes WHERE vault_id = ?1 ORDER BY slug",
            ),
            (
                "note text",
                "SELECT slug, rowid FROM vault_note_fts WHERE vault_id = ?1 ORDER BY slug",
            ),
            (
                "chunk",
                "SELECT note_slug || '#' || ordinal, id FROM vault_chunks \
                 WHERE vault_id = ?1 ORDER BY note_slug, ordinal",
            ),
            (
                "link",
                "SELECT source_slug || '>' || target_slug, rowid FROM vault_note_links \
                 WHERE vault_id = ?1 ORDER BY source_slug, target_slug",
            ),
            (
                "tag",
                "SELECT note_slug || ':' || tag, rowid FROM vault_tags \
                 WHERE vault_id = ?1 ORDER BY note_slug, tag",
            ),
        ] {
            let mut statement = conn.prepare(sql).expect("prepare row ids");
            let rows = statement
                .query_map(params![vault_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })
                .expect("query row ids");
            for row in rows {
                let (key, id) = row.expect("row id");
                ids.push(format!("{label} {key} = {id}"));
            }
        }
        ids
    }

    const FRESH_AND_SEARCHABLE: Option<VaultSnapshotStatus> = Some(VaultSnapshotStatus {
        participating: true,
        freshness: VaultSnapshotFreshness::Fresh,
        searchable: true,
    });

    /// An Index turn that finds nothing to update used to delete every row
    /// the Vault had in the shared cache and write it all back: about 175 MiB
    /// a pass on a 962-note Vault (#827). It must commit nothing at all.
    #[test]
    fn republishing_an_unchanged_vault_writes_nothing_to_the_cache_file() {
        let directory = tempdir().expect("tempdir");
        let path = directory.path().join("cache.sqlite3");
        let cache = SqliteCache::open(&path, 384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_vault, index) = index(&[
            (
                "Home.md",
                "---\ntags: [home]\n---\n# Home\n\nhome body\n\n[[Shared]]",
            ),
            ("Shared.md", "# Shared\n\nshared body"),
        ]);
        let embedder = StubEmbedder::new(384);
        assert_eq!(
            cache
                .replace_vault_snapshot(id, &index, &embedder)
                .expect("first publication"),
            SnapshotPublication::Published
        );
        let ids_before = published_row_ids(&cache, id);
        assert!(
            ids_before.iter().any(|id| id.starts_with("tag ")),
            "the fixture must publish a tag so tags are covered"
        );

        // `data_version` moves for another connection's committed write and
        // for nothing else.
        let watcher = rusqlite::Connection::open(&path).expect("watcher connection");
        let data_version = || {
            watcher
                .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
                .expect("read data_version")
        };
        let version_before = data_version();

        assert_eq!(
            cache
                .replace_vault_snapshot(id, &index, &embedder)
                .expect("republish the unchanged Vault"),
            SnapshotPublication::Published
        );

        assert_eq!(
            data_version(),
            version_before,
            "a turn that changed nothing must commit nothing to the cache file"
        );
        assert_eq!(published_row_ids(&cache, id), ids_before);
        assert_eq!(
            cache.snapshot_status(id).expect("status"),
            FRESH_AND_SEARCHABLE
        );
    }

    /// The Index turn marks the Vault stale before it starts, so a turn that
    /// finds nothing to write still has to put the verdict back: `fresh`, or
    /// `stale` when a foreground write overlapped its embedding (#223).
    #[test]
    fn an_unchanged_republication_still_records_the_turns_verdict() {
        let directory = tempdir().expect("tempdir");
        let cache =
            SqliteCache::open(directory.path().join("cache.sqlite3"), 384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (_vault, index) = index(&[("Home.md", "# Home\n\nhome body")]);
        let embedder = StubEmbedder::new(384);
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("first publication");

        cache.mark_vault_snapshot_stale(id).expect("mark stale");
        cache
            .replace_vault_snapshot(id, &index, &embedder)
            .expect("unchanged turn");
        assert_eq!(
            cache.snapshot_status(id).expect("status"),
            FRESH_AND_SEARCHABLE,
            "a turn that wrote no rows must still clear the stale mark it began with"
        );

        let candidate = SqliteCache::in_memory(384).expect("open candidate");
        cache
            .seed_candidate_from_snapshot(id, &candidate)
            .expect("seed candidate");
        candidate
            .replace_with_options(
                &index,
                &embedder,
                BuildHandles::default(),
                true,
                &BuildOptions::default(),
            )
            .expect("build candidate");
        let attempt = cache.begin_vault_snapshot_attempt(id).expect("attempt");
        assert_eq!(
            cache
                .publish_vault_candidate(
                    id,
                    attempt,
                    &candidate,
                    &embedder.identity(),
                    true,
                    VaultSnapshotFreshness::Stale,
                )
                .expect("publish a stale verdict"),
            SnapshotPublication::Published
        );
        assert_eq!(
            cache
                .snapshot_status(id)
                .expect("status")
                .map(|status| status.freshness),
            Some(VaultSnapshotFreshness::Stale),
            "an unchanged generation published under a stale verdict is labelled stale"
        );
    }

    /// Keyword hits for one query in one Vault, as note slug and chunk text.
    fn keyword_hits(cache: &SqliteCache, vault_id: VaultId, query: &str) -> Vec<String> {
        let conn = cache.read().expect("read connection");
        cache
            .vault_fts_search_chunks(&conn, &[vault_id], query, &LayerSelection::all(), 20)
            .expect("keyword search")
            .into_iter()
            .map(|hit| {
                format!(
                    "{} | {:?} | {} | {}",
                    hit.note_slug, hit.heading_path, hit.content, hit.bm25
                )
            })
            .collect()
    }

    /// Semantic hits across every layer for one fixed query, as note slug,
    /// chunk text and distance.
    fn semantic_hits(
        cache: &SqliteCache,
        vault_id: VaultId,
        embedder: &StubEmbedder,
    ) -> Vec<String> {
        let query = embedder
            .embed(&["home body".to_string()])
            .expect("embed query")
            .remove(0);
        let conn = cache.read().expect("read connection");
        cache
            .vault_semantic_search_layered_with_vector(
                &conn,
                &[vault_id],
                &query,
                20,
                &LayerSelection::all(),
            )
            .expect("semantic search")
            .into_iter()
            .map(|hit| {
                format!(
                    "{} | {:?} | {} | {}",
                    hit.note_slug, hit.heading_path, hit.content, hit.distance
                )
            })
            .collect()
    }

    /// A pass that edits one note rewrites that note's rows and leaves every
    /// other note's rows where they are, the links other notes hold to it
    /// included (#827).
    #[test]
    fn editing_one_note_rewrites_only_that_notes_rows() {
        let directory = tempdir().expect("tempdir");
        let cache =
            SqliteCache::open(directory.path().join("cache.sqlite3"), 384).expect("open cache");
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        let (vault, first) = index(&[
            (
                "Home.md",
                "---\ntags: [home]\n---\n# Home\n\nhome body\n\n[[Shared]]",
            ),
            // Its link to Home is the first link row, and Other's link is
            // the last, so deleting and inserting the first could not give it
            // its old rowid back.
            ("Aardvark.md", "# Aardvark\n\naardvark body [[Home]]"),
            ("Shared.md", "# Shared\n\nshared body"),
            (
                "Other.md",
                "---\ntags: [other]\n---\n# Other\n\nother body [[Shared]]",
            ),
        ]);
        let embedder = StubEmbedder::new(384);
        cache
            .replace_vault_snapshot(id, &first, &embedder)
            .expect("first publication");
        let before = published_row_ids(&cache, id);
        assert!(before.contains(&"link aardvark>home = 1".to_string()));

        std::fs::write(
            vault.path().join("Home.md"),
            "---\ntags: [home]\n---\n# Home\n\nhome prose, rewritten\n\n[[Shared]]",
        )
        .expect("edit Home");
        let edited = VaultIndex::build(vault.path()).expect("rebuild index");
        cache
            .replace_vault_snapshot(id, &edited, &embedder)
            .expect("publish the edit");

        let after = published_row_ids(&cache, id);
        let changed = |ids: &[String]| {
            ids.iter()
                .filter(|id| !before.contains(id) || !after.contains(id))
                .map(|id| id.split(" = ").next().expect("key").to_string())
                .collect::<BTreeSet<_>>()
        };
        let changed = changed(&before)
            .into_iter()
            .chain(changed(&after))
            .collect::<BTreeSet<_>>();
        // A row SQLite deletes and inserts again may get its old rowid back,
        // so some of the edited note's rows can look untouched. What may not
        // happen is any other note's row moving.
        let homes_own = |key: &str| {
            [
                "note home",
                "note text home",
                "chunk home#",
                "link home>",
                "tag home:",
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix))
        };
        assert!(
            changed.iter().all(|key| homes_own(key)),
            "only the edited note's own rows may be rewritten: {changed:?}"
        );
        assert!(
            changed.contains("chunk home#0"),
            "the edited note's text must be rewritten: {changed:?}"
        );
        assert_eq!(
            cache
                .snapshot_note_content(id, "home")
                .expect("content")
                .as_deref(),
            Some("---\ntags: [home]\n---\n# Home\n\nhome prose, rewritten\n\n[[Shared]]")
        );
        let prose = keyword_hits(&cache, id, "prose");
        assert!(
            prose.len() == 1 && prose[0].starts_with("home |"),
            "search must find the new text: {prose:?}"
        );
        assert!(
            keyword_hits(&cache, id, "body")
                .iter()
                .all(|hit| !hit.starts_with("home |")),
            "search must no longer find the old text"
        );
    }

    /// The rows a generation holds, apart from row ids and the time each
    /// note was indexed, read either from a Vault's published snapshot
    /// (`Some(vault_id)`) or from a candidate cache a build filled (`None`).
    /// The two read the same rows in the same shape, so a publication is
    /// faithful exactly when its snapshot's dump equals its candidate's.
    fn generation_dump(cache: &SqliteCache, vault_id: Option<VaultId>) -> Vec<String> {
        let conn = cache.read().expect("read connection");
        let (scope, prefix, vault_key) = match vault_id {
            Some(_) => (
                "WHERE vault_id = ?1",
                "vault_",
                "WHERE vault_key = (SELECT vault_key FROM vault_keys WHERE vault_id = ?1)",
            ),
            None => ("WHERE ?1 IS NULL", "", "WHERE ?1 IS NULL"),
        };
        let (notes, note_text, chunks, links, tags, metadata) = match vault_id {
            Some(_) => (
                "vault_notes",
                "vault_note_fts",
                "vault_chunks",
                "vault_note_links",
                "vault_tags",
                "vault_snapshot_metadata",
            ),
            None => (
                "notes",
                "note_fts",
                "chunks",
                "note_links",
                "tags",
                "metadata",
            ),
        };
        let chunk_scope = scope.replace("vault_id", "c.vault_id");
        let mut dump = Vec::new();
        for sql in [
            format!("SELECT 'metadata', key, value FROM {metadata} {scope} ORDER BY key"),
            format!(
                "SELECT 'note', slug, title, relative_path, absolute_path, content, \
                 content_hash, layer, aliases_json, frontmatter_json, mtime_ns, size_bytes \
                 FROM {notes} {scope} ORDER BY slug"
            ),
            format!(
                "SELECT 'note text', slug, title, relative_path, content \
                 FROM {note_text} {scope} ORDER BY slug"
            ),
            format!(
                "SELECT 'chunk', c.note_slug, c.ordinal, c.heading_path, c.content, \
                 c.byte_start, c.byte_end, c.content_hash, c.tags, c.aliases, \
                 hex(v.embedding), hex(d.embedding), d.layer \
                 FROM {chunks} c \
                 LEFT JOIN {prefix}chunk_vectors v ON v.chunk_id = c.id \
                 LEFT JOIN {prefix}chunk_vectors_demoted d ON d.chunk_id = c.id \
                 {chunk_scope} ORDER BY c.note_slug, c.ordinal"
            ),
            format!("SELECT 'default vectors', COUNT(*) FROM {prefix}chunk_vectors {vault_key}"),
            format!(
                "SELECT 'demoted vectors', COUNT(*) FROM {prefix}chunk_vectors_demoted {vault_key}"
            ),
            format!(
                "SELECT 'link', source_slug, target_slug FROM {links} {scope} \
                 ORDER BY source_slug, target_slug"
            ),
            format!("SELECT 'tag', note_slug, tag FROM {tags} {scope} ORDER BY note_slug, tag"),
        ] {
            let mut statement = conn.prepare(&sql).expect("prepare dump");
            let columns = statement.column_count();
            let mut rows = statement
                .query(params![vault_id.map(|id| id.to_string())])
                .expect("query dump");
            while let Some(row) = rows.next().expect("read dump") {
                let line = (0..columns)
                    .map(|column| {
                        format!(
                            "{:?}",
                            row.get::<_, rusqlite::types::Value>(column)
                                .expect("dump value")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                dump.push(line);
            }
        }
        dump
    }

    /// Republishing after a change must give exactly the generation a cache
    /// built from scratch would hold, whatever kind of change it was: what
    /// publication leaves alone has to be what a full replacement would have
    /// written again (#827).
    #[test]
    fn a_republished_generation_matches_one_built_from_scratch() {
        type Change = fn(&std::path::Path);
        let cases: [(&str, bool, bool, Change); 11] = [
            ("nothing changed", true, true, |_| {}),
            ("a linked note edited", true, true, |vault| {
                std::fs::write(
                    vault.join("Shared.md"),
                    "# Shared\n\nshared body, edited\n\n[[Home]] [[Plan]]",
                )
                .expect("edit")
            }),
            ("a note added", true, true, |vault| {
                std::fs::write(vault.join("Projects/New.md"), "# New\n\nnew body [[Home]]")
                    .expect("add")
            }),
            ("a linked note removed", true, true, |vault| {
                std::fs::remove_file(vault.join("Shared.md")).expect("remove")
            }),
            ("a note moved to another folder", true, true, |vault| {
                std::fs::create_dir_all(vault.join("Archive")).expect("dir");
                std::fs::rename(vault.join("Shared.md"), vault.join("Archive/Shared.md"))
                    .expect("move")
            }),
            ("a slug handed to another note", true, true, |vault| {
                std::fs::create_dir_all(vault.join("Archive")).expect("dir");
                std::fs::write(
                    vault.join("Archive/Overview.md"),
                    "# Overview\n\narchive body",
                )
                .expect("add")
            }),
            ("a broken link resolved", true, true, |vault| {
                std::fs::write(vault.join("Missing.md"), "# Missing\n\nnow here").expect("add")
            }),
            ("a note's modified time changed", true, true, |vault| {
                std::fs::File::options()
                    .write(true)
                    .open(vault.join("Projects/Plan.md"))
                    .expect("open")
                    .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000))
                    .expect("set modified")
            }),
            ("a layer marker added", true, true, |vault| {
                std::fs::write(vault.join("Projects/.hatchdoor-layer"), "projects").expect("marker")
            }),
            ("demoted layers no longer embedded", true, false, |vault| {
                std::fs::write(vault.join("Projects/.hatchdoor-layer"), "projects").expect("marker")
            }),
            ("demoted layers embedded again", false, true, |_| {}),
        ];
        let embedder = StubEmbedder::new(384);
        let id = vault_id("12345678-1234-4567-89ab-1234567890ab");
        for (case, embed_before, embed_after, change) in cases {
            let (vault, first) = index(&[
                (
                    "Home.md",
                    "---\ntags: [home]\n---\n# Home\n\nhome body\n\n[[Shared]] [[Missing]]",
                ),
                ("Shared.md", "# Shared\n\nshared body\n\n[[Home]]"),
                ("Projects/Overview.md", "# Overview\n\nprojects body"),
                ("Projects/Plan.md", "# Plan\n\nplan body [[Overview]]"),
                ("Notes/東京.md", "# 東京\n\n東京の天気は晴れです"),
            ]);
            if !embed_before {
                std::fs::write(vault.path().join("Projects/.hatchdoor-layer"), "projects")
                    .expect("marker");
            }
            let first = if embed_before {
                first
            } else {
                VaultIndex::build(vault.path()).expect("index with marker")
            };
            let directory = tempdir().expect("tempdir");
            let cache =
                SqliteCache::open(directory.path().join("cache.sqlite3"), 384).expect("open cache");
            cache
                .replace_vault_snapshot_with_embed_layers(id, &first, &embedder, embed_before)
                .expect("first publication");

            change(vault.path());
            let changed = VaultIndex::build(vault.path()).expect("rebuild index");
            cache
                .replace_vault_snapshot_with_embed_layers(id, &changed, &embedder, embed_after)
                .expect("republish");
            // The reference is the build's own output for the changed Vault,
            // read straight from a candidate, not through publication.
            let scratch = SqliteCache::in_memory(384).expect("open scratch candidate");
            scratch
                .replace_with_options(
                    &changed,
                    &embedder,
                    BuildHandles::default(),
                    embed_after,
                    &BuildOptions::default(),
                )
                .expect("build from scratch");

            assert_eq!(
                generation_dump(&cache, Some(id)),
                generation_dump(&scratch, None),
                "{case}: the republished generation differs from a scratch build"
            );
            assert_eq!(
                cache.snapshot_status(id).expect("status"),
                FRESH_AND_SEARCHABLE,
                "{case}"
            );
            let keyword_rows = {
                let conn = cache.read().expect("read connection");
                let mut statement = conn
                    .prepare("SELECT content, keyword_text FROM vault_chunks WHERE vault_id = ?1")
                    .expect("prepare keyword rows");
                statement
                    .query_map(params![id.to_string()], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                    })
                    .expect("query keyword rows")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("read keyword rows")
            };
            assert!(
                keyword_rows.iter().any(|(_, keyword)| keyword.is_some()),
                "{case}: the fixture must hold a chunk with its own keyword text"
            );
            for (content, keyword) in keyword_rows {
                assert_eq!(
                    keyword,
                    crate::cache::keyword::keyword_index_text(&content),
                    "{case}: a chunk's keyword text must be derived from its content"
                );
            }
            // `rank = 1` makes FTS5 compare an external-content index with
            // its content; without it, only the index's own structure is
            // checked.
            let conn = cache.connection().expect("write connection");
            for table in ["vault_chunk_fts", "vault_note_fts"] {
                conn.execute(
                    &format!("INSERT INTO {table}({table}, rank) VALUES ('integrity-check', 1)"),
                    [],
                )
                .unwrap_or_else(|error| panic!("{case}: {table} is inconsistent: {error}"));
            }
            drop(conn);

            // And every read and search answers as it would on a cache that
            // published the changed Vault in one go.
            let fresh = SqliteCache::in_memory(384).expect("open fresh cache");
            fresh
                .replace_vault_snapshot_with_embed_layers(id, &changed, &embedder, embed_after)
                .expect("publish into a fresh cache");
            let read = |cache: &SqliteCache| {
                cache
                    .read_vault_snapshot(id, NoteBodies::Load)
                    .expect("read snapshot")
                    .expect("snapshot participates")
            };
            assert_eq!(read(&cache), read(&fresh), "{case}: snapshot reads differ");
            for query in ["body", "shared", "東京", "plan overview"] {
                assert_eq!(
                    keyword_hits(&cache, id, query),
                    keyword_hits(&fresh, id, query),
                    "{case}: keyword search for {query:?} differs"
                );
            }
            assert_eq!(
                semantic_hits(&cache, id, &embedder),
                semantic_hits(&fresh, id, &embedder),
                "{case}: semantic search differs"
            );
        }
    }
}
