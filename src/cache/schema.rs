use rusqlite::{OptionalExtension, params};
use tracing::{info, warn};

use super::SqliteCache;
use super::migrate::{can_migrate_from, migrate_to_current};
use crate::embed::{Embedder, PENDING_IDENTITY, identity_without_revision};

// Bump this when the schema structure or data-population logic changes. A
// cache on any other version is wiped and rebuilt from Markdown on startup,
// except one on a version `migrate.rs` has a step from (ADR-50).
pub(super) const SCHEMA_VERSION: &str = "14";

impl SqliteCache {
    pub fn ensure_schema(&self, embedding_dim: usize) -> Result<(), String> {
        let conn = self.connection()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|error| format!("failed to enable SQLite foreign keys: {error}"))?;

        match existing_schema_version(&conn)? {
            SchemaState::Current => {
                create_schema(&conn, embedding_dim)?;
                Ok(())
            }
            // Left as it is: the migration runs only after the model check,
            // which needs the loaded embedder (`reset_if_embedder_changed`).
            SchemaState::Behind(version) => {
                info!(
                    old = %version,
                    new = SCHEMA_VERSION,
                    "SQLite cache is behind the current schema version; migrating it once \
                     the embedding model is loaded"
                );
                Ok(())
            }
            SchemaState::VersionMismatch(version) => {
                warn!(
                    old = %version,
                    new = SCHEMA_VERSION,
                    "SQLite cache schema version mismatch; wiping cache for full rebuild"
                );
                wipe_schema(&conn)?;
                create_schema(&conn, embedding_dim)?;
                Ok(())
            }
            SchemaState::Corrupt(reason) => {
                warn!(
                    reason = %reason,
                    "SQLite cache is half-initialised (likely an interrupted first build); \
                     wiping and rebuilding from Markdown"
                );
                wipe_schema(&conn)?;
                create_schema(&conn, embedding_dim)?;
                Ok(())
            }
            SchemaState::Fresh => {
                create_schema(&conn, embedding_dim)?;
                Ok(())
            }
        }
    }

    /// If the cache already carries a *different* embedder identity than the one
    /// about to build it, wipe and recreate the schema so no vectors from the
    /// previous model survive into the new one's index (mixing embedding spaces
    /// silently ruins semantic search). A cache with no stored identity yet
    /// (fresh, or built by a version that never stamped it) is left alone — the
    /// build stamps the current identity and there is no old model to conflict.
    ///
    /// An embedder whose model has not loaded yet reports
    /// [`PENDING_IDENTITY`], which names no embedding space at all. Comparing
    /// that placeholder against a stored identity would mismatch every time and
    /// destroy a perfectly valid cache on every startup, so it is refused
    /// outright: there is no meaningful index to build without a model, and the
    /// caller is expected to defer the work until setup completes.
    pub fn reset_if_embedder_changed(&self, embedder: &dyn Embedder) -> Result<(), String> {
        let current = embedder.identity();
        if current == PENDING_IDENTITY {
            return Err(
                "embedding model setup is not complete; refusing to evaluate the cache's \
                 embedder identity against a placeholder"
                    .to_string(),
            );
        }
        if let Some(stored) = self.stored_embedder_identity()?
            && stored != current
        {
            warn!(
                old = %stored,
                new = %current,
                "embedder identity changed; rebuilding the SQLite cache from scratch"
            );
            let conn = self.connection()?;
            wipe_schema(&conn)?;
            create_schema(&conn, embedder.embedding_dim())?;
            self.close_match.forget_vaults();
            return Ok(());
        }
        // A cache is opened before the model is known, at the built-in
        // models' 768. An external search model of another size finds the
        // vector tables at the wrong size; with no identity stamped they hold
        // no vectors worth keeping (ADR-56).
        if let Some(dimension) = self.vector_dimension()?
            && dimension != embedder.embedding_dim()
        {
            warn!(
                old = dimension,
                new = embedder.embedding_dim(),
                "search model dimension differs from the cache's vector tables; rebuilding the \
                 SQLite cache from scratch"
            );
            let conn = self.connection()?;
            wipe_schema(&conn)?;
            create_schema(&conn, embedder.embedding_dim())?;
            self.close_match.forget_vaults();
            return Ok(());
        }
        self.migrate_if_behind(embedder.embedding_dim())
    }

    /// How many numbers the cache's vector tables hold per vector, read from
    /// their definition, or `None` when they do not exist yet.
    fn vector_dimension(&self) -> Result<Option<usize>, String> {
        let sql: Option<String> = self
            .connection()?
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'vault_chunk_vectors'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("read vector table definition: {error}"))?;
        Ok(sql.and_then(|sql| {
            let start = sql.find("FLOAT[")? + "FLOAT[".len();
            let end = start + sql[start..].find(']')?;
            sql[start..end].trim().parse().ok()
        }))
    }

    /// Run the model check, and so any pending migration, as soon as a model
    /// has loaded and before it serves a search. Index turns run the same
    /// check, but a search arriving before the first one would otherwise
    /// query a cache still on an older schema. Holds the model epoch, as
    /// every snapshot builder does.
    ///
    /// `files` says whether this start fetched or replaced any model file.
    /// It decides whether an index recorded before #643, under the model's
    /// identity without its revision marker, is kept (#693).
    pub fn prepare_for_embedder(
        &self,
        embedder: &dyn Embedder,
        files: ModelFiles,
    ) -> Result<(), String> {
        let _epoch = self
            .snapshot_model_epoch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.adopt_revision_marker(embedder, files)?;
        self.reset_if_embedder_changed(embedder)
    }

    /// The embedder identity the cache was built with: the shared stamp, or
    /// a published Vault's when the shared one is missing.
    pub(crate) fn stored_embedder_identity(&self) -> Result<Option<String>, String> {
        if let Some(identity) = self.get_metadata("embedder_id")? {
            return Ok(Some(identity));
        }
        self.connection()?
            .query_row(
                "SELECT value FROM vault_snapshot_metadata WHERE key = 'embedder_id' LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| format!("read Vault snapshot embedder identity: {error}"))
    }

    /// Keep an index built before #643, whose stored identity is the current
    /// one without its revision marker, when this start found the pinned
    /// model files already in place: its vectors came from those same files.
    /// Every place the cache records the identity is rewritten in one
    /// transaction, so the model check that follows finds it current. When a
    /// file was fetched or replaced, nothing proves the old vectors came from
    /// the pinned files, and the model check wipes as before (#693).
    fn adopt_revision_marker(
        &self,
        embedder: &dyn Embedder,
        files: ModelFiles,
    ) -> Result<(), String> {
        let current = embedder.identity();
        let Some(unmarked) = identity_without_revision(&current) else {
            return Ok(());
        };
        let Some(stored) = self.stored_embedder_identity()? else {
            return Ok(());
        };
        if stored != unmarked {
            return Ok(());
        }
        if files == ModelFiles::Fetched {
            warn!(
                old = %stored,
                new = %current,
                "embedder identity gained its revision marker, but model files were fetched \
                 at this start; rebuilding the SQLite cache from scratch"
            );
            return Ok(());
        }
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|error| format!("start embedder identity update: {error}"))?;
        for statement in [
            "UPDATE metadata SET value = ?1 WHERE key = 'embedder_id' AND value = ?2",
            "UPDATE vault_snapshot_metadata SET value = ?1 \
             WHERE key = 'embedder_id' AND value = ?2",
            "UPDATE vault_embedding_progress SET embedder_id = ?1 WHERE embedder_id = ?2",
        ] {
            tx.execute(statement, params![current, stored])
                .map_err(|error| format!("update embedder identity: {error}"))?;
        }
        tx.commit()
            .map_err(|error| format!("commit embedder identity update: {error}"))?;
        info!(
            old = %stored,
            new = %current,
            "embedder identity gained its revision marker and the model files were already \
             the pinned revision; kept the SQLite cache and its vectors"
        );
        Ok(())
    }

    /// Bring a cache written by an earlier schema version up to date,
    /// keeping its vectors (ADR-50). Runs only after the model check, so a
    /// migration never carries vectors from one model to another. Any failure
    /// wipes and rebuilds, and the log names the check that failed.
    fn migrate_if_behind(&self, embedding_dim: usize) -> Result<(), String> {
        let mut conn = self.connection()?;
        let SchemaState::Behind(version) = existing_schema_version(&conn)? else {
            return Ok(());
        };
        match migrate_to_current(&mut conn, &version) {
            Ok(()) => {
                info!(
                    old = %version,
                    new = SCHEMA_VERSION,
                    "migrated the SQLite cache and kept its vectors"
                );
                Ok(())
            }
            Err(failure) => {
                warn!(
                    old = %version,
                    new = SCHEMA_VERSION,
                    failure = %failure,
                    "SQLite cache migration failed; wiping cache for full rebuild"
                );
                wipe_schema(&conn)?;
                self.close_match.forget_vaults();
                create_schema(&conn, embedding_dim)
            }
        }
    }
}

/// Whether the model files a start loaded were all in place before it, or
/// some had to be fetched or replaced (#693).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelFiles {
    /// Every file already matched its shipped digest and nothing moved.
    AlreadyPinned,
    /// At least one file was downloaded, or the cache was pointed at the
    /// pinned revision, at this start.
    Fetched,
}

/// The state of an existing cache database, as read at startup.
enum SchemaState {
    /// No cache objects yet — a first-time build.
    Fresh,
    /// Fully initialised and on the current schema version.
    Current,
    /// Fully initialised and on an earlier version `migrate.rs` has a step
    /// from, which migrates (ADR-50).
    Behind(String),
    /// Fully initialised but on an older/newer schema version → rebuild.
    VersionMismatch(String),
    /// Half-initialised (objects but no metadata, or metadata but no
    /// schema_version) — typically an interrupted first build → rebuild.
    Corrupt(String),
}

fn existing_schema_version(conn: &rusqlite::Connection) -> Result<SchemaState, String> {
    let metadata_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'metadata')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| format!("failed checking SQLite metadata table: {error}"))?;

    if !metadata_exists {
        let object_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table', 'index', 'trigger', 'view') AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| format!("failed checking SQLite cache objects: {error}"))?;
        if object_count == 0 {
            return Ok(SchemaState::Fresh);
        }
        // Objects but no metadata table: the cache was rebuildable from Markdown
        // anyway, so recover by wiping rather than bricking startup.
        return Ok(SchemaState::Corrupt(
            "cache objects exist but the metadata table is missing".to_string(),
        ));
    }

    let version = conn
        .query_row(
            "SELECT value FROM metadata WHERE key = 'schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("failed reading SQLite cache schema version: {error}"))?;

    match version {
        Some(version) if version == SCHEMA_VERSION => Ok(SchemaState::Current),
        Some(version) if can_migrate_from(&version) => Ok(SchemaState::Behind(version)),
        Some(version) => Ok(SchemaState::VersionMismatch(version)),
        None => Ok(SchemaState::Corrupt(
            "metadata table exists but schema_version row is missing".to_string(),
        )),
    }
}

fn wipe_schema(conn: &rusqlite::Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        DROP TABLE IF EXISTS chunk_vectors_demoted;
        DROP TABLE IF EXISTS chunk_vectors;
        DROP TABLE IF EXISTS vault_chunk_vectors_demoted;
        DROP TABLE IF EXISTS vault_chunk_vectors;
        DROP TRIGGER IF EXISTS vault_chunk_fts_au;
        DROP TRIGGER IF EXISTS vault_chunk_fts_ad;
        DROP TRIGGER IF EXISTS vault_chunk_fts_ai;
        DROP TABLE IF EXISTS vault_chunk_fts;
        DROP VIEW IF EXISTS vault_chunk_keyword_source;
        DROP TABLE IF EXISTS vault_chunks;
        DROP TABLE IF EXISTS vault_headings;
        DROP TABLE IF EXISTS vault_tags;
        DROP TABLE IF EXISTS vault_note_links;
        DROP TABLE IF EXISTS vault_note_fts;
        DROP TABLE IF EXISTS vault_notes;
        DROP TABLE IF EXISTS vault_snapshot_metadata;
        DROP TABLE IF EXISTS vault_snapshots;
        DROP TABLE IF EXISTS vault_embedding_progress;
        DROP TABLE IF EXISTS vault_keys;
        DROP TABLE IF EXISTS vault_vector_migration_default;
        DROP TABLE IF EXISTS vault_vector_migration_demoted;
        DROP TRIGGER IF EXISTS chunk_fts_au;
        DROP TRIGGER IF EXISTS chunk_fts_ad;
        DROP TRIGGER IF EXISTS chunk_fts_ai;
        DROP TABLE IF EXISTS chunk_fts;
        DROP TABLE IF EXISTS chunks;
        DROP TABLE IF EXISTS headings;
        DROP TABLE IF EXISTS tags;
        DROP TABLE IF EXISTS note_links;
        DROP TABLE IF EXISTS note_fts;
        DROP TABLE IF EXISTS notes;
        DROP TABLE IF EXISTS metadata;
        "#,
    )
    .map_err(|e| format!("failed to wipe stale SQLite cache: {e}"))
}

/// The keyword index over `vault_chunks` and the triggers that keep it in
/// step (#634). It reads `keyword_text` where a chunk has one, through the
/// `vault_chunk_keyword_source` view, so text with no CJK, kana, Hangul or
/// Thai is not stored twice. The tokenizer keeps Thai vowel and tone marks
/// inside a token; only Thai text contains them.
pub(super) fn vault_chunk_keyword_index_sql() -> String {
    format!(
        r#"
        CREATE VIEW IF NOT EXISTS vault_chunk_keyword_source AS
            SELECT id, vault_id, COALESCE(keyword_text, content) AS keyword_text
            FROM vault_chunks;

        CREATE VIRTUAL TABLE IF NOT EXISTS vault_chunk_fts USING fts5(
            vault_id UNINDEXED,
            keyword_text,
            content='vault_chunk_keyword_source',
            content_rowid='id',
            tokenize='unicode61 remove_diacritics 2 tokenchars ''{thai_marks}'''
        );

        CREATE TRIGGER IF NOT EXISTS vault_chunk_fts_ai AFTER INSERT ON vault_chunks BEGIN
            INSERT INTO vault_chunk_fts(rowid, vault_id, keyword_text)
                VALUES (new.id, new.vault_id, COALESCE(new.keyword_text, new.content));
        END;

        CREATE TRIGGER IF NOT EXISTS vault_chunk_fts_ad AFTER DELETE ON vault_chunks BEGIN
            INSERT INTO vault_chunk_fts(vault_chunk_fts, rowid, vault_id, keyword_text)
                VALUES ('delete', old.id, old.vault_id, COALESCE(old.keyword_text, old.content));
        END;

        CREATE TRIGGER IF NOT EXISTS vault_chunk_fts_au AFTER UPDATE ON vault_chunks BEGIN
            INSERT INTO vault_chunk_fts(vault_chunk_fts, rowid, vault_id, keyword_text)
                VALUES ('delete', old.id, old.vault_id, COALESCE(old.keyword_text, old.content));
            INSERT INTO vault_chunk_fts(rowid, vault_id, keyword_text)
                VALUES (new.id, new.vault_id, COALESCE(new.keyword_text, new.content));
        END;
        "#,
        thai_marks = super::keyword::THAI_MARKS,
    )
}

/// The per-Vault vector tables. `vault_key` is an INTEGER metadata column, so
/// a KNN query filters by Vault inside sqlite-vec and stays on the KNN plan.
/// It must never be TEXT: sqlite-vec leaks the SQL it formats to write or
/// delete every text metadata value longer than 12 bytes
/// (asg017/sqlite-vec#265), and publication rewrites the vectors of every
/// note that changed (#600).
pub(super) fn vault_vector_tables_sql(embedding_dim: usize) -> String {
    format!(
        r#"
        CREATE VIRTUAL TABLE IF NOT EXISTS vault_chunk_vectors USING vec0(
            chunk_id INTEGER PRIMARY KEY,
            embedding FLOAT[{embedding_dim}],
            vault_key INTEGER
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS vault_chunk_vectors_demoted USING vec0(
            chunk_id INTEGER PRIMARY KEY,
            embedding FLOAT[{embedding_dim}],
            layer TEXT PARTITION KEY,
            vault_key INTEGER
        );
        "#
    )
}

fn create_schema(conn: &rusqlite::Connection, embedding_dim: usize) -> Result<(), String> {
    let sql = format!(
        r#"
        PRAGMA foreign_keys = ON;

        -- Wrap schema creation in a transaction so it is all-or-nothing: an
        -- interrupted build rolls back to an empty database (a clean "fresh"
        -- state next startup) instead of a half-created one.
        BEGIN;

        CREATE TABLE IF NOT EXISTS metadata (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS notes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            slug TEXT NOT NULL UNIQUE,
            title TEXT NOT NULL,
            relative_path TEXT NOT NULL UNIQUE,
            absolute_path TEXT NOT NULL,
            content TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            layer TEXT,
            aliases_json TEXT NOT NULL DEFAULT '[]',
            frontmatter_json TEXT NOT NULL DEFAULT '{{}}',
            mtime_ns INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            indexed_at INTEGER NOT NULL
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS note_fts USING fts5(
            title,
            relative_path,
            content,
            slug UNINDEXED,
            tokenize = 'unicode61 remove_diacritics 2'
        );

        CREATE TABLE IF NOT EXISTS note_links (
            source_slug TEXT NOT NULL REFERENCES notes(slug) ON DELETE CASCADE ON UPDATE CASCADE,
            target_slug TEXT NOT NULL REFERENCES notes(slug) ON DELETE CASCADE ON UPDATE CASCADE,
            PRIMARY KEY (source_slug, target_slug)
        );

        CREATE TABLE IF NOT EXISTS tags (
            note_slug TEXT NOT NULL REFERENCES notes(slug) ON DELETE CASCADE ON UPDATE CASCADE,
            tag TEXT NOT NULL,
            PRIMARY KEY (note_slug, tag)
        );

        CREATE INDEX IF NOT EXISTS idx_note_links_target_slug
            ON note_links(target_slug);
        CREATE INDEX IF NOT EXISTS idx_tags_tag
            ON tags(tag);

        CREATE TABLE IF NOT EXISTS chunks (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            note_slug    TEXT    NOT NULL REFERENCES notes(slug) ON DELETE CASCADE ON UPDATE CASCADE,
            ordinal      INTEGER NOT NULL,
            heading_path TEXT,
            content      TEXT    NOT NULL,
            byte_start   INTEGER NOT NULL,
            byte_end     INTEGER NOT NULL,
            content_hash TEXT    NOT NULL,
            tags         TEXT,
            aliases      TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_chunks_note_slug ON chunks(note_slug);
        CREATE INDEX IF NOT EXISTS idx_chunks_content_hash ON chunks(content_hash);

        CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
            content,
            content='chunks',
            content_rowid='id',
            tokenize='unicode61 remove_diacritics 2'
        );

        CREATE TRIGGER IF NOT EXISTS chunk_fts_ai AFTER INSERT ON chunks BEGIN
            INSERT INTO chunk_fts(rowid, content) VALUES (new.id, new.content);
        END;

        CREATE TRIGGER IF NOT EXISTS chunk_fts_ad AFTER DELETE ON chunks BEGIN
            INSERT INTO chunk_fts(chunk_fts, rowid, content) VALUES ('delete', old.id, old.content);
        END;

        CREATE TRIGGER IF NOT EXISTS chunk_fts_au AFTER UPDATE ON chunks BEGIN
            INSERT INTO chunk_fts(chunk_fts, rowid, content) VALUES ('delete', old.id, old.content);
            INSERT INTO chunk_fts(rowid, content) VALUES (new.id, new.content);
        END;

        CREATE VIRTUAL TABLE IF NOT EXISTS chunk_vectors USING vec0(
            chunk_id  INTEGER PRIMARY KEY,
            embedding FLOAT[{dim}]
        );

        -- Demoted-layer chunk vectors live in a SEPARATE vec0 table from the
        -- default surface so that default search stays an unfiltered KNN against
        -- `chunk_vectors` (the proven fast path) and never scans a demoted vector.
        -- `layer` is a vec0 PARTITION KEY: a per-layer KNN
        -- (`... WHERE embedding MATCH ? AND k = ? AND layer = ?`) is pushed down to
        -- the matching partition and stays on the KNN plan, so layer separation
        -- never falls back to the Rust full-scan path. One table (not one per
        -- layer) keeps the DDL fixed regardless of the vault's layer names.
        CREATE VIRTUAL TABLE IF NOT EXISTS chunk_vectors_demoted USING vec0(
            chunk_id  INTEGER PRIMARY KEY,
            embedding FLOAT[{dim}],
            layer     TEXT PARTITION KEY
        );

        -- A Vault snapshot is published atomically. These tables deliberately
        -- sit beside the legacy single-Vault cache while the draft backend
        -- packets replace its callers; no implicit or default Vault ID exists.
        CREATE TABLE IF NOT EXISTS vault_snapshots (
            vault_id TEXT PRIMARY KEY,
            participating INTEGER NOT NULL CHECK (participating IN (0, 1)),
            freshness TEXT NOT NULL CHECK (freshness IN ('fresh', 'stale')),
            searchable INTEGER NOT NULL CHECK (searchable IN (0, 1))
        );

        CREATE TABLE IF NOT EXISTS vault_snapshot_metadata (
            vault_id TEXT NOT NULL REFERENCES vault_snapshots(vault_id) ON DELETE CASCADE,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (vault_id, key)
        );

        CREATE TABLE IF NOT EXISTS vault_notes (
            vault_id TEXT NOT NULL REFERENCES vault_snapshots(vault_id) ON DELETE CASCADE,
            slug TEXT NOT NULL,
            title TEXT NOT NULL,
            relative_path TEXT NOT NULL,
            absolute_path TEXT NOT NULL,
            content TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            layer TEXT,
            aliases_json TEXT NOT NULL,
            frontmatter_json TEXT NOT NULL,
            mtime_ns INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            indexed_at INTEGER NOT NULL,
            PRIMARY KEY (vault_id, slug),
            UNIQUE (vault_id, relative_path)
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS vault_note_fts USING fts5(
            vault_id UNINDEXED,
            title,
            relative_path,
            content,
            slug UNINDEXED,
            tokenize = 'unicode61 remove_diacritics 2'
        );

        CREATE TABLE IF NOT EXISTS vault_note_links (
            vault_id TEXT NOT NULL,
            source_slug TEXT NOT NULL,
            target_slug TEXT NOT NULL,
            PRIMARY KEY (vault_id, source_slug, target_slug),
            FOREIGN KEY (vault_id, source_slug)
                REFERENCES vault_notes(vault_id, slug) ON DELETE CASCADE ON UPDATE CASCADE,
            FOREIGN KEY (vault_id, target_slug)
                REFERENCES vault_notes(vault_id, slug) ON DELETE CASCADE ON UPDATE CASCADE
        );

        CREATE TABLE IF NOT EXISTS vault_tags (
            vault_id TEXT NOT NULL,
            note_slug TEXT NOT NULL,
            tag TEXT NOT NULL,
            PRIMARY KEY (vault_id, note_slug, tag),
            FOREIGN KEY (vault_id, note_slug)
                REFERENCES vault_notes(vault_id, slug) ON DELETE CASCADE ON UPDATE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_vault_note_links_target
            ON vault_note_links(vault_id, target_slug);
        CREATE INDEX IF NOT EXISTS idx_vault_tags_tag
            ON vault_tags(vault_id, tag);

        CREATE TABLE IF NOT EXISTS vault_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            vault_id TEXT NOT NULL,
            note_slug TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            heading_path TEXT,
            content TEXT NOT NULL,
            byte_start INTEGER NOT NULL,
            byte_end INTEGER NOT NULL,
            content_hash TEXT NOT NULL,
            tags TEXT,
            aliases TEXT,
            -- What the keyword index reads in place of `content`, or NULL
            -- when that is `content` itself (`keyword::keyword_index_text`).
            keyword_text TEXT,
            FOREIGN KEY (vault_id, note_slug)
                REFERENCES vault_notes(vault_id, slug) ON DELETE CASCADE ON UPDATE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_vault_chunks_note
            ON vault_chunks(vault_id, note_slug);
        CREATE INDEX IF NOT EXISTS idx_vault_chunks_content_hash
            ON vault_chunks(vault_id, content_hash);

        {keyword_index}

        -- The integer each Vault's vectors are filed under. Kept apart from
        -- `vault_snapshots`, whose row goes when a Vault is disconnected, so
        -- a Vault keeps its key for the life of the cache.
        CREATE TABLE IF NOT EXISTS vault_keys (
            vault_key INTEGER PRIMARY KEY,
            vault_id TEXT NOT NULL UNIQUE
        );

        {vector_tables}

        -- Vectors an Index turn has embedded but not yet published (ADR-35),
        -- saved as the turn goes so an interrupted turn resumes instead of
        -- re-embedding from zero. Never searched: search reads only the
        -- published `vault_chunk_vectors` tables. Keyed by the hash of the
        -- embedded input, the same key published vectors are reused by. No
        -- foreign key to `vault_snapshots`: a Vault saves progress before its
        -- first publication creates that row. Created with IF NOT EXISTS, so
        -- an existing cache gains it without a schema bump and the full
        -- re-embed that would cost.
        CREATE TABLE IF NOT EXISTS vault_embedding_progress (
            vault_id TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            embedder_id TEXT NOT NULL,
            embed_layers INTEGER NOT NULL CHECK (embed_layers IN (0, 1)),
            embedding BLOB NOT NULL,
            embedding_millis INTEGER NOT NULL,
            PRIMARY KEY (vault_id, content_hash)
        );

        INSERT INTO metadata(key, value)
        VALUES ('schema_version', '{version}')
        ON CONFLICT(key) DO NOTHING;

        COMMIT;
        "#,
        dim = embedding_dim,
        vector_tables = vault_vector_tables_sql(embedding_dim),
        keyword_index = vault_chunk_keyword_index_sql(),
        version = SCHEMA_VERSION
    );
    conn.execute_batch(&sql)
        .map_err(|error| format!("failed to initialise SQLite cache schema: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::cache::SqliteCache;
    use crate::embed::{RuntimeEmbedder, StubEmbedder};

    /// Regression: startup queued index work before first-run model setup had
    /// installed the embedder, so the identity check compared a real stored
    /// identity against the pending placeholder, mismatched, and wiped the
    /// cache. Every restart paid a full reindex.
    #[test]
    fn pending_embedder_identity_never_wipes_a_valid_cache() {
        let cache = SqliteCache::in_memory(384).expect("open");
        cache
            .set_metadata("embedder_id", "stub-384")
            .expect("stamp a real identity from a previous build");

        let error = cache
            .reset_if_embedder_changed(&RuntimeEmbedder::new())
            .expect_err("an unloaded model must be refused, not treated as a model swap");
        assert!(
            error.contains("setup is not complete"),
            "unexpected error: {error}"
        );

        assert_eq!(
            cache.get_metadata("embedder_id").expect("get").as_deref(),
            Some("stub-384"),
            "the cache must survive the refusal intact"
        );
        let chunks: i64 = cache
            .connection()
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'chunks'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(chunks, 1, "the schema must not have been wiped");
    }

    #[test]
    fn a_model_of_another_size_gets_vector_tables_of_its_size() {
        let cache = SqliteCache::in_memory(768).expect("open");
        assert_eq!(cache.vector_dimension().expect("read"), Some(768));

        cache
            .reset_if_embedder_changed(&StubEmbedder::new(1024))
            .expect("prepare");

        assert_eq!(cache.vector_dimension().expect("read"), Some(1024));
    }

    #[test]
    fn a_model_of_the_same_size_keeps_the_cache() {
        let cache = SqliteCache::in_memory(768).expect("open");
        cache.set_metadata("marker", "kept").expect("mark");

        cache
            .reset_if_embedder_changed(&StubEmbedder::new(768))
            .expect("prepare");

        assert_eq!(
            cache.get_metadata("marker").expect("get").as_deref(),
            Some("kept")
        );
    }

    #[test]
    fn a_change_of_external_search_model_rebuilds_at_the_new_size() {
        let cache = SqliteCache::in_memory(768).expect("open");
        let first = crate::embed::ExternalSearchModel::new("http://a/v1", "m", None, "", "");
        cache
            .set_metadata("embedder_id", &first.identity(768))
            .expect("stamp");
        let second = crate::embed::ExternalEmbedder::with_dimension(
            crate::embed::ExternalSearchModel::new("http://a/v1", "other", None, "", ""),
            384,
        );

        cache.reset_if_embedder_changed(&second).expect("prepare");

        assert_eq!(cache.get_metadata("embedder_id").expect("get"), None);
        assert_eq!(cache.vector_dimension().expect("read"), Some(384));
    }

    #[test]
    fn a_genuine_embedder_swap_still_wipes_the_cache() {
        let cache = SqliteCache::in_memory(384).expect("open");
        cache
            .set_metadata("embedder_id", "some-other-model-384")
            .expect("stamp");

        cache
            .reset_if_embedder_changed(&StubEmbedder::new(384))
            .expect("a loaded model with a different identity is a real swap");

        assert_eq!(
            cache.get_metadata("embedder_id").expect("get"),
            None,
            "wiping must clear the previous model's identity along with its vectors"
        );
    }

    #[test]
    fn interrupted_schema_init_rebuilds_instead_of_bricking_startup() {
        // Simulate a crash during first-time init: the metadata table exists but
        // the final schema_version INSERT never committed. On restart this must
        // wipe-and-rebuild, not fail startup forever (which needed a human to
        // delete the cache DB).
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("cache.sqlite3");
        {
            let cache = SqliteCache::open(&path, 384).expect("initial open");
            let conn = cache.connection().expect("conn");
            conn.execute("DELETE FROM metadata WHERE key = 'schema_version'", [])
                .expect("drop schema_version to mimic interrupted init");
        }

        let cache = SqliteCache::open(&path, 384)
            .expect("reopen must rebuild the half-initialised cache, not brick startup");
        let version: Option<String> = cache.get_metadata("schema_version").expect("get");
        assert_eq!(version.as_deref(), Some(super::SCHEMA_VERSION));
    }

    #[test]
    fn fresh_cache_creates_chunks_and_chunk_vectors_tables() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");

        let chunks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'chunks'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(chunks, 1, "chunks table must exist");

        let chunk_vectors: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'chunk_vectors'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(chunk_vectors, 1, "chunk_vectors virtual table must exist");
    }

    #[test]
    fn fresh_cache_records_current_schema_version() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        let version: String = conn
            .query_row(
                "SELECT value FROM metadata WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(version, super::SCHEMA_VERSION);
    }

    #[test]
    fn fresh_cache_creates_chunk_fts_virtual_table() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'chunk_fts'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(count, 1, "chunk_fts virtual table must exist");
    }

    #[test]
    fn chunk_fts_insert_trigger_syncs_new_chunk_rows() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        conn.execute(
            "INSERT INTO notes(slug, title, relative_path, absolute_path, content, content_hash, mtime_ns, size_bytes, indexed_at) \
             VALUES ('n1','N1','n1.md','/tmp/n1.md','','h',0,0,0)",
            [],
        ).expect("insert note");
        conn.execute(
            "INSERT INTO chunks(note_slug, ordinal, heading_path, content, byte_start, byte_end, content_hash) \
             VALUES ('n1', 0, NULL, 'hello world', 0, 11, 'h0')",
            [],
        ).expect("insert chunk");
        let hits: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chunk_fts WHERE chunk_fts MATCH 'hello'",
                [],
                |row| row.get(0),
            )
            .expect("fts query");
        assert_eq!(hits, 1);
    }

    #[test]
    fn schema_creates_chunk_vectors_with_requested_dim() {
        let cache = SqliteCache::in_memory_with_dim(768).expect("open cache");
        let conn = cache.connection().expect("connection");
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'chunk_vectors'",
                [],
                |row| row.get(0),
            )
            .expect("query sql");
        assert!(
            sql.contains("FLOAT[768]"),
            "expected FLOAT[768] in schema, got: {sql}"
        );
    }

    #[test]
    fn vault_derived_search_rows_carry_their_vault_identity() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        let mut statement = conn
            .prepare("SELECT name FROM pragma_table_info('vault_chunk_fts')")
            .expect("prepare FTS columns");
        let columns = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query FTS columns")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("read FTS columns");
        assert!(
            columns.iter().any(|column| column == "vault_id"),
            "derived FTS rows must remain Vault-qualified"
        );

        for table in ["vault_chunk_vectors", "vault_chunk_vectors_demoted"] {
            let sql: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .expect("vector table DDL");
            assert!(
                sql.contains("vault_key INTEGER"),
                "{table} must retain Vault identity alongside each vector"
            );
        }
    }

    /// sqlite-vec leaks the SQL it formats for every write and delete of a
    /// text metadata value longer than 12 bytes (asg017/sqlite-vec#265, #600).
    /// It gives each text metadata column a `_metadatatextNN` shadow table, so
    /// their absence proves no vec0 table has one. Text stays allowed as a
    /// partition key or a `+` auxiliary column, which take other paths.
    #[test]
    fn no_vector_table_has_a_text_metadata_column() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        let vector_tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE sql LIKE '%USING vec0%'",
                [],
                |row| row.get(0),
            )
            .expect("count vec0 tables");
        assert_eq!(vector_tables, 4, "the guard must see every vec0 table");
        let mut statement = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE name LIKE '%\\_metadatatext%' ESCAPE '\\'",
            )
            .expect("prepare");
        let text_metadata = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("read");
        assert!(
            text_metadata.is_empty(),
            "vec0 text metadata leaks memory on every write; found {text_metadata:?}"
        );
    }

    #[test]
    fn fresh_cache_has_no_headings_tables() {
        let cache = SqliteCache::in_memory(384).expect("open");
        let conn = cache.connection().expect("conn");
        let headings: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('headings', 'vault_headings')",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(headings, 0);
    }
}
