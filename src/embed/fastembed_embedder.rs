use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fastembed::{
    EmbeddingModel, InitOptions, InitOptionsUserDefined, OutputKey, Pooling, TextEmbedding,
    TokenizerFiles, UserDefinedEmbeddingModel,
};
use hf_hub::api::sync::{ApiBuilder, ApiRepo};

use super::Embedder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocumentFormat {
    HatchdoorContextual,
    GemmaRetrievalV1,
}

pub struct FastembedEmbedder {
    // FastEmbed 5 dropped Rayon; `TextEmbedding::embed` now takes `&mut self`.
    // The `Embedder` contract is `&self` behind a shared `Arc`, so serialize
    // inference through a Mutex rather than leaking `&mut` up the trait.
    model: Mutex<TextEmbedding>,
    dim: usize,
    max_length: usize,
    id: &'static str,
    doc_prefix: &'static str,
    query_prefix: &'static str,
    document_format: DocumentFormat,
    identity_suffix: &'static str,
    /// The model repository's commit, when the load pins one. Part of the
    /// identity, so vectors from another revision are rebuilt, not mixed in
    /// (#643).
    revision: Option<&'static str>,
}

impl FastembedEmbedder {
    fn load(
        model: EmbeddingModel,
        dim: usize,
        max_length: usize,
        id: &'static str,
        doc_prefix: &'static str,
        query_prefix: &'static str,
    ) -> Result<Self, String> {
        Self::load_in(
            model,
            dim,
            max_length,
            id,
            doc_prefix,
            query_prefix,
            fastembed::get_cache_dir().into(),
        )
    }

    fn load_in(
        model: EmbeddingModel,
        dim: usize,
        max_length: usize,
        id: &'static str,
        doc_prefix: &'static str,
        query_prefix: &'static str,
        cache_dir: PathBuf,
    ) -> Result<Self, String> {
        let model = TextEmbedding::try_new(
            InitOptions::new(model)
                .with_max_length(max_length)
                .with_cache_dir(cache_dir)
                .with_show_download_progress(false),
        )
        .map_err(|e| format!("failed to load embedding model {id}: {e}"))?;
        Ok(Self {
            model: Mutex::new(model),
            dim,
            max_length,
            id,
            doc_prefix,
            query_prefix,
            document_format: DocumentFormat::HatchdoorContextual,
            identity_suffix: "",
            revision: None,
        })
    }

    pub fn id(&self) -> &'static str {
        self.id
    }

    pub fn bge_small() -> Result<Self, String> {
        Self::load(
            EmbeddingModel::BGESmallENV15,
            384,
            512,
            "BGESmallENV15",
            "",
            "",
        )
    }

    pub fn nomic_v1_5() -> Result<Self, String> {
        // Nomic v1.5 requires task-instruction prefixes; the model is trained
        // to produce different geometries for documents vs. queries.
        Self::load(
            EmbeddingModel::NomicEmbedTextV15,
            768,
            1024,
            "NomicEmbedTextV15",
            "search_document: ",
            "search_query: ",
        )
    }

    /// Nomic v1.5 from `cache_dir`, whose `main` must name `revision`:
    /// FastEmbed takes no revision and reads `main`. FastEmbed reads `HF_HOME`
    /// ahead of `cache_dir`, which is why Hatchdoor drops `HF_HOME` at start
    /// (#643).
    pub fn nomic_v1_5_in(cache_dir: PathBuf, revision: &'static str) -> Result<Self, String> {
        let mut embedder = Self::load_in(
            EmbeddingModel::NomicEmbedTextV15,
            768,
            1024,
            "NomicEmbedTextV15",
            "search_document: ",
            "search_query: ",
            cache_dir,
        )?;
        embedder.revision = Some(revision);
        Ok(embedder)
    }

    pub fn mxbai_large() -> Result<Self, String> {
        Self::load(
            EmbeddingModel::MxbaiEmbedLargeV1,
            1024,
            512,
            "MxbaiEmbedLargeV1",
            "",
            "",
        )
    }

    /// GTE Base English v1.5 — native ONNX. English-only floor for the
    /// multilingual benchmark. No task-instruction prefixes. `max_length` is set
    /// to 1024 so the 800-token chunk sweep (plus context header) is not
    /// truncated.
    pub fn gte_base_en() -> Result<Self, String> {
        Self::load(
            EmbeddingModel::GTEBaseENV15,
            768,
            1024,
            "GTEBaseENV15",
            "",
            "",
        )
    }

    /// EmbeddingGemma 300M Q4 — multilingual 4-bit ONNX model. It has a
    /// 2,048-token input limit and supports Matryoshka truncation for the
    /// storage-efficient 256-dimensional evaluation variant.
    pub fn embedding_gemma_300m_q4() -> Result<Self, String> {
        const REPO: &str = "onnx-community/embeddinggemma-300m-ONNX";
        let repo = fastembed_repo(REPO, fastembed::get_cache_dir().into())?;
        Self::load_gemma(|file| {
            let path = repo
                .get(file)
                .map_err(|e| format!("failed to retrieve {REPO}/{file}: {e}"))?;
            std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))
        })
    }

    /// Gemma from the files of one revision's snapshot folder, read by path
    /// with no network and no lookup through a ref, so what loads is what
    /// model setup checked (#643).
    pub fn embedding_gemma_300m_q4_from(
        snapshot: &Path,
        revision: &'static str,
    ) -> Result<Self, String> {
        let mut embedder = Self::load_gemma(|file| {
            let path = snapshot.join(file);
            std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))
        })?;
        embedder.revision = Some(revision);
        Ok(embedder)
    }

    /// Loads Gemma from bytes rather than by path. Its weights sit in a second
    /// file, and given a path ONNX Runtime canonicalises that file's location
    /// once per weight block: 13,000 or more `readlink` calls a load, each a
    /// round trip to the host when the models folder is a Docker Desktop
    /// share (#469). Everything FastEmbed's enum route would set for this
    /// model is set here by hand, so the vectors are the same.
    fn load_gemma(read: impl Fn(&str) -> Result<Vec<u8>, String>) -> Result<Self, String> {
        const MAX_LENGTH: usize = 2048;

        let tokenizer_files = TokenizerFiles {
            tokenizer_file: read("tokenizer.json")?,
            config_file: read("config.json")?,
            special_tokens_map_file: read("special_tokens_map.json")?,
            tokenizer_config_file: read("tokenizer_config.json")?,
        };
        let mut user_model =
            UserDefinedEmbeddingModel::new(read("onnx/model_q4.onnx")?, tokenizer_files)
                .with_pooling(Pooling::Mean)
                // The graph names its weight file relative to itself.
                .with_external_initializer(
                    "model_q4.onnx_data".to_string(),
                    read("onnx/model_q4.onnx_data")?,
                );
        user_model.output_key = Some(OutputKey::ByName("sentence_embedding"));
        let model = TextEmbedding::try_new_from_user_defined(
            user_model,
            InitOptionsUserDefined::new().with_max_length(MAX_LENGTH),
        )
        .map_err(|e| format!("failed to load embedding model EmbeddingGemma300MQ4: {e}"))?;

        let mut embedder = Self::from_text_embedding(
            model,
            768,
            MAX_LENGTH,
            "EmbeddingGemma300MQ4",
            "",
            "task: search result | query: ",
        );
        // EmbeddingGemma's retrieval training uses different query and document
        // templates. This is intentionally a model-specific document format,
        // not merely a prefix, because the note title has its own field.
        embedder.document_format = DocumentFormat::GemmaRetrievalV1;
        // The cached vectors are incompatible with the earlier plain-context
        // Gemma experiment, even though the weights and output dimensions match.
        embedder.identity_suffix = "-gemma-retrieval-v1";
        Ok(embedder)
    }

    /// Wrap an already-constructed `TextEmbedding` (e.g. a user-defined ONNX
    /// model) so it reuses the same embed / token_count / identity path as the
    /// enum-based models.
    fn from_text_embedding(
        model: TextEmbedding,
        dim: usize,
        max_length: usize,
        id: &'static str,
        doc_prefix: &'static str,
        query_prefix: &'static str,
    ) -> Self {
        Self {
            model: Mutex::new(model),
            dim,
            max_length,
            id,
            doc_prefix,
            query_prefix,
            document_format: DocumentFormat::HatchdoorContextual,
            identity_suffix: "",
            revision: None,
        }
    }

    /// Snowflake Arctic Embed M v2.0 — midsize multilingual, a retrieval
    /// fine-tune of gte-multilingual-base. Not a native FastEmbed enum model, so
    /// it is loaded as a user-defined ONNX model: the fp32 `onnx/model.onnx` with
    /// CLS pooling (per the repo's `1_Pooling/config.json`). The model card
    /// specifies a `"query: "` prefix for queries and no document prefix.
    /// Downloads ~1.2 GB on first use.
    pub fn arctic_m_v2() -> Result<Self, String> {
        const REPO: &str = "Snowflake/snowflake-arctic-embed-m-v2.0";
        const MAX_LENGTH: usize = 1024;

        let onnx_file = super::hub::fetch_bytes(REPO, "onnx/model.onnx")?;
        let tokenizer_files = TokenizerFiles {
            tokenizer_file: super::hub::fetch_bytes(REPO, "tokenizer.json")?,
            config_file: super::hub::fetch_bytes(REPO, "config.json")?,
            special_tokens_map_file: super::hub::fetch_bytes(REPO, "special_tokens_map.json")?,
            tokenizer_config_file: super::hub::fetch_bytes(REPO, "tokenizer_config.json")?,
        };
        let user_model =
            UserDefinedEmbeddingModel::new(onnx_file, tokenizer_files).with_pooling(Pooling::Cls);
        let model = TextEmbedding::try_new_from_user_defined(
            user_model,
            InitOptionsUserDefined::new().with_max_length(MAX_LENGTH),
        )
        .map_err(|e| format!("failed to load Arctic M v2.0 user-defined model: {e}"))?;

        Ok(Self::from_text_embedding(
            model,
            768,
            MAX_LENGTH,
            "SnowflakeArcticEmbedMV2",
            "",
            "query: ",
        ))
    }
}

impl Embedder for FastembedEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        self.model
            .lock()
            .map_err(|e| format!("embedder mutex poisoned: {e}"))?
            .embed(texts, None)
            .map_err(|e| format!("embed call failed: {e}"))
    }

    fn embedding_dim(&self) -> usize {
        self.dim
    }

    fn identity(&self) -> String {
        format!(
            "{}{}{}",
            embedder_identity(self.id, self.dim, self.max_length),
            self.identity_suffix,
            revision_marker(self.revision)
        )
    }

    fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String> {
        self.model
            .lock()
            .map_err(|e| format!("embedder mutex poisoned: {e}"))?
            .tokenizer
            .encode(text, add_special_tokens)
            .map(|encoding| encoding.get_ids().len())
            .map_err(|error| format!("failed tokenizing text: {error}"))
    }

    fn close_match_measured(&self) -> bool {
        self.document_format == DocumentFormat::GemmaRetrievalV1
    }

    fn doc_prefix(&self) -> String {
        self.doc_prefix.to_string()
    }

    fn query_prefix(&self) -> String {
        self.query_prefix.to_string()
    }

    fn document_input(&self, title: &str, heading_path: Option<&str>, body: &str) -> String {
        match self.document_format {
            DocumentFormat::HatchdoorContextual => format!(
                "{}{}",
                self.doc_prefix,
                crate::embed::contextual_document(title, heading_path, body)
            ),
            DocumentFormat::GemmaRetrievalV1 => gemma_retrieval_document(title, heading_path, body),
        }
    }
}

/// The repo handle for a Gemma load outside model setup (evaluation and the
/// embedder tests): `cache_dir` itself, never `HF_HOME`, downloading through
/// `HF_ENDPOINT` what is not cached. Model setup loads Gemma from its checked
/// snapshot instead (`embedding_gemma_300m_q4_from`, #643).
fn fastembed_repo(repo_id: &str, cache_dir: PathBuf) -> Result<ApiRepo, String> {
    let endpoint =
        std::env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://huggingface.co".to_string());
    let api = ApiBuilder::new()
        .with_cache_dir(cache_dir)
        .with_endpoint(endpoint)
        .with_progress(false)
        .build()
        .map_err(|e| format!("hf-hub api init: {e}"))?;
    Ok(api.model(repo_id.to_string()))
}

fn gemma_retrieval_document(title: &str, heading_path: Option<&str>, body: &str) -> String {
    let title = if title.trim().is_empty() {
        "none"
    } else {
        title
    };
    let text = match heading_path {
        Some(path) if !path.is_empty() => format!("Section: {path}\n\n{body}"),
        _ => body.to_string(),
    };
    format!("title: {title} | text: {text}")
}

/// Persisted cache identity for a FastEmbed model. Every field that changes the
/// produced vectors is encoded so a mismatch forces a full rebuild rather than
/// mixing incompatible embeddings in one index:
/// - model id and dimension: the embedding space itself;
/// - max sequence length: truncation point;
/// - `fastembed-v5`: the FastEmbed/ONNX Runtime generation;
/// - `ctx1`: the document contract (title + heading header, see
///   `contextual_document` in the cache populate path).
fn embedder_identity(id: &str, dim: usize, max_length: usize) -> String {
    format!("{id}-{dim}-max{max_length}-fastembed-v5-ctx1")
}

/// The pinned commit's first 12 characters, last in the identity, so a model
/// that moves to another revision rebuilds its vectors (#643).
fn revision_marker(revision: Option<&str>) -> String {
    revision
        .map(|revision| format!("-rev-{}", &revision[..revision.len().min(12)]))
        .unwrap_or_default()
}

/// `identity` without the revision marker it ends with, or `None` when it
/// ends with none. An index built before #643 recorded this shorter form for
/// the same model, so the cache can recognise it (#693).
pub fn identity_without_revision(identity: &str) -> Option<&str> {
    let (unmarked, revision) = identity.rsplit_once("-rev-")?;
    let is_marker = !revision.is_empty()
        && revision.len() <= 12
        && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_marker.then_some(unmarked)
}

#[cfg(test)]
mod identity_tests {
    use super::{
        embedder_identity, gemma_retrieval_document, identity_without_revision, revision_marker,
    };

    #[test]
    fn identity_marks_the_contextual_embedding_contract() {
        // The `-ctx1` marker records that documents are embedded with a
        // title/heading header. Bumping it forces a one-time cache rebuild so
        // vectors from the pre-context contract are never reused.
        assert_eq!(
            embedder_identity("NomicEmbedTextV15", 768, 2048),
            "NomicEmbedTextV15-768-max2048-fastembed-v5-ctx1"
        );
    }

    #[test]
    fn identity_ends_with_the_pinned_revision() {
        assert_eq!(
            format!(
                "{}{}",
                embedder_identity("NomicEmbedTextV15", 768, 1024),
                revision_marker(Some("e9b6763023c676ca8431644204f50c2b100d9aab"))
            ),
            "NomicEmbedTextV15-768-max1024-fastembed-v5-ctx1-rev-e9b6763023c6"
        );
        assert_eq!(revision_marker(None), "");
    }

    #[test]
    fn the_revision_marker_comes_off_only_at_the_end() {
        assert_eq!(
            identity_without_revision(
                "EmbeddingGemma300MQ4-768-max2048-fastembed-v5-ctx1-gemma-retrieval-v1-rev-5090578d9565"
            ),
            Some("EmbeddingGemma300MQ4-768-max2048-fastembed-v5-ctx1-gemma-retrieval-v1")
        );
        assert_eq!(
            identity_without_revision(
                "NomicEmbedTextV15-768-max2048-fastembed-v5-ctx1-rev-e9b6763023c6"
            ),
            Some("NomicEmbedTextV15-768-max2048-fastembed-v5-ctx1")
        );
        for unmarked in [
            "NomicEmbedTextV15-768-max2048-fastembed-v5-ctx1",
            "stub-384",
            "model-rev-5090578d9565-mrl256",
            "model-rev-",
            "model-rev-not-hex",
            "model-rev-5090578d9565bb",
        ] {
            assert_eq!(identity_without_revision(unmarked), None, "{unmarked}");
        }
    }

    #[test]
    fn gemma_retrieval_document_uses_official_title_text_template() {
        assert_eq!(
            gemma_retrieval_document("Runbook", Some("Backups > Restore"), "Stop first."),
            "title: Runbook | text: Section: Backups > Restore\n\nStop first."
        );
    }
}

#[cfg(all(test, feature = "embedder-tests"))]
mod tests {
    use super::*;

    /// Held while a test loads a model. Cargo runs these tests in parallel, and
    /// on a cold cache two loads of one model race for the same download:
    /// `hf-hub` gives up on a held file lock after five seconds, long before a
    /// large weight file arrives (#510).
    static MODEL_LOAD: Mutex<()> = Mutex::new(());

    fn model_load_lock() -> std::sync::MutexGuard<'static, ()> {
        // A test that panics mid-load must not fail the others.
        MODEL_LOAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn bge_small_has_384_dim_and_correct_id() {
        let e = {
            let _loading = model_load_lock();
            FastembedEmbedder::bge_small().expect("load")
        };
        assert_eq!(e.embedding_dim(), 384);
        assert_eq!(e.id(), "BGESmallENV15");
    }

    #[test]
    fn nomic_v1_5_has_768_dim_and_correct_id() {
        let e = {
            let _loading = model_load_lock();
            FastembedEmbedder::nomic_v1_5().expect("load")
        };
        assert_eq!(e.embedding_dim(), 768);
        assert_eq!(e.id(), "NomicEmbedTextV15");
    }

    #[test]
    fn mxbai_large_has_1024_dim_and_correct_id() {
        let e = {
            let _loading = model_load_lock();
            FastembedEmbedder::mxbai_large().expect("load")
        };
        assert_eq!(e.embedding_dim(), 1024);
        assert_eq!(e.id(), "MxbaiEmbedLargeV1");
    }

    #[test]
    fn gemma_keeps_its_identity() {
        let e = {
            let _loading = model_load_lock();
            FastembedEmbedder::embedding_gemma_300m_q4().expect("load")
        };
        assert_eq!(e.embedding_dim(), 768);
        assert_eq!(
            e.identity(),
            "EmbeddingGemma300MQ4-768-max2048-fastembed-v5-ctx1-gemma-retrieval-v1"
        );
    }

    /// The stand-in count an external search model's chunks are cut with
    /// must never count fewer tokens than the Gemma tokenizer, so a chunk
    /// never runs longer than a built-in chunk would (ADR-56 decision 7).
    #[test]
    fn stand_in_count_is_never_below_the_gemma_tokenizer() {
        let e = {
            let _loading = model_load_lock();
            FastembedEmbedder::embedding_gemma_300m_q4().expect("load")
        };
        let samples = [
            (
                "English",
                "Restore the nightly backup before you upgrade the database. If the restore \
                 fails, check the snapshot's checksum (sha256: 9f86d081884c7d65) and retry \
                 with `restic restore latest --target /srv/data`. Version 2.10.3 changed this.",
            ),
            (
                "French",
                "Avant la mise à jour, restaurez la sauvegarde de la nuit. Si la restauration \
                 échoue, vérifiez l'empreinte de l'instantané et réessayez : c'est déjà arrivé \
                 deux fois cette année, à cause d'un disque défectueux.",
            ),
            (
                "Chinese",
                "在升级数据库之前，请先恢复每晚的备份。如果恢复失败，请检查快照的校验和，然后重试。\
                 今年已经发生过两次，原因是硬盘有故障。",
            ),
            (
                "Japanese",
                "データベースをアップグレードする前に、毎晩のバックアップを復元してください。\
                 復元に失敗した場合は、スナップショットのチェックサムを確認してから再試行します。",
            ),
            (
                "Arabic",
                "قبل ترقية قاعدة البيانات، استعد النسخة الاحتياطية الليلية. إذا فشلت الاستعادة، \
                 فتحقق من المجموع الاختباري للّقطة ثم أعد المحاولة.",
            ),
            (
                "Base64 and hashes",
                "aGVsbG8gd29ybGQgdGhpcyBpcyBiYXNlNjQ= qZ7xKpL3mWvTnR8sYbEhJcUdFgAo 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 \
                 kRtVwXyZpQmNbLcJhGfDsAeUiOy",
            ),
            (
                "Emoji",
                "Backup done ✅ 🎉🎉 restore ok 👍🏽 next: 🧪 tests, 🚀 deploy, 🦀🐍🐘 stacks, 👨‍👩‍👧 family photos 📸",
            ),
        ];
        for (language, text) in samples {
            for special in [false, true] {
                let gemma = e.token_count(text, special).expect("count");
                let stand_in =
                    crate::embed::ExternalSearchModel::new("http://x/v1", "m", None, "", "");
                let stand_in = crate::embed::ExternalEmbedder::with_dimension(stand_in, 768)
                    .token_count(text, special)
                    .expect("count");
                assert!(
                    stand_in >= gemma,
                    "{language} (special tokens {special}): stand-in {stand_in} < Gemma {gemma}"
                );
                eprintln!("{language} special={special}: stand-in {stand_in}, Gemma {gemma}");
            }
        }
    }

    #[test]
    fn gemma_vectors_match_the_fastembed_enum_load() {
        // The reference is FastEmbed's own enum route, which hands ONNX Runtime
        // the model by path. Stored vectors were produced through it, so the
        // production load must agree or an existing index goes stale (#469).
        let loading = model_load_lock();
        let reference = FastembedEmbedder::load_in(
            EmbeddingModel::EmbeddingGemma300MQ4,
            768,
            2048,
            "EmbeddingGemma300MQ4",
            "",
            "task: search result | query: ",
            fastembed::get_cache_dir().into(),
        )
        .expect("reference load");
        let e = FastembedEmbedder::embedding_gemma_300m_q4().expect("load");
        drop(loading);

        let texts = vec![
            e.document_input(
                "Runbook",
                Some("Backups > Restore"),
                "Stop the service first.",
            ),
            format!("{}how do I restore a backup", e.query_prefix()),
            // Longer than the 2,048-token limit, so truncation is compared too.
            e.document_input("Long", None, &"restore the backup ".repeat(1200)),
        ];
        let expected = reference.embed(&texts).expect("reference embed");
        let actual = e.embed(&texts).expect("embed");

        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(actual.len(), 768);
            for (a, b) in actual.iter().zip(expected) {
                assert!((a - b).abs() < 1e-5, "vector component drifted: {a} vs {b}");
            }
        }
        assert_eq!(
            e.token_count(&texts[0], true).expect("token count"),
            reference.token_count(&texts[0], true).expect("token count")
        );
    }
}
