use std::sync::{Arc, RwLock};

use tokenizers::{Tokenizer, models::wordlevel::WordLevel, pre_tokenizers::whitespace::Whitespace};

/// Identity reported by [`RuntimeEmbedder`] while no model is installed yet.
/// It names no real embedding space, so it must never be compared against a
/// stored identity as if it were one — see
/// [`crate::cache::SqliteCache::reset_if_embedder_changed`].
pub const PENDING_IDENTITY: &str = "model-setup-pending-768";

/// [`RuntimeEmbedder`]'s kinds: which model's prefixes it answers with.
const NOMIC_KIND: u8 = 1;
const GEMMA_KIND: u8 = 2;
const EXTERNAL_KIND: u8 = 3;

/// In-process text embedder. Loaded once at startup, shared via Arc.
#[allow(dead_code)]
pub trait Embedder: Send + Sync {
    /// Returns one embedding per input string, in order.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;

    /// Embedding dimensionality. Must be constant for the lifetime of the embedder.
    fn embedding_dim(&self) -> usize;

    /// Stable identity of this embedding model (name + dimension). Persisted with
    /// the cache so a model swap can be detected: reusing vectors produced by a
    /// different model would silently mix incompatible embedding spaces in one
    /// vector index. The default is deliberately opaque; real embedders override
    /// it with their model id.
    fn identity(&self) -> String {
        format!("unknown-{}", self.embedding_dim())
    }

    /// Whether this embedder can actually embed right now. Concrete embedders
    /// own a loaded model by construction and are always ready; only
    /// [`RuntimeEmbedder`] can be an empty slot, before first-run model setup
    /// completes. Callers that would otherwise build an index against a model
    /// that does not exist yet must check this first.
    fn is_ready(&self) -> bool {
        true
    }

    /// Count tokens using the exact tokenizer bundled with this embedder.
    ///
    /// Chunking calls this with `add_special_tokens` disabled; index telemetry
    /// enables it so its measurements match model inference. Keeping this
    /// behind the embedder avoids coupling application code to FastEmbed's
    /// tokenizer crate version.
    fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String>;

    /// Task-instruction prefix prepended to documents before embedding.
    /// Empty for models that don't use prefixes; required by Nomic v1.5. Owned,
    /// because an external search model's prefix is the operator's text.
    fn doc_prefix(&self) -> String {
        String::new()
    }

    /// Task-instruction prefix prepended to queries before embedding.
    fn query_prefix(&self) -> String {
        String::new()
    }

    /// The most inputs of one note an Index turn hands to one `embed` call.
    /// The built-in models take one at a time; an external search model
    /// takes a batch per request (ADR-56).
    fn preferred_batch_size(&self) -> usize {
        1
    }

    /// Whether the last call failed because the model's server could not be
    /// reached. Only an external search model has a server; a failed Index
    /// turn keeps retrying while this holds (ADR-56 decision 9).
    fn waits_for_server(&self) -> bool {
        false
    }

    /// Whether the last failed `embed` call on this thread failed for a
    /// reason every input shares (an external search model's server down or
    /// refusing the settings, or a changed model) rather than for its own
    /// input. A build stops on such a failure instead of skipping the note,
    /// since skipping every note would publish a Vault with no vectors as if
    /// it were searchable (ADR-56 decision 9). A built-in model's failure
    /// always belongs to its note.
    fn last_failure_was_server_wide(&self) -> bool {
        false
    }

    /// Whether the no-close-match rule (`search::close_match`) was measured
    /// with this model and passed. Search leaves every other model's answers
    /// unjudged. True for the built-in Gemma alone: with Nomic the rule told
    /// 12 of 20 searches in other languages than English that notes the Vault
    /// holds have no close match (#846).
    fn close_match_measured(&self) -> bool {
        false
    }

    /// Complete document-side input for contextual embeddings. Most models use
    /// Hatchdoor's canonical title + heading + body representation with an
    /// optional task prefix; models with a trained document template can
    /// override this method.
    fn document_input(&self, title: &str, heading_path: Option<&str>, body: &str) -> String {
        format!(
            "{}{}",
            self.doc_prefix(),
            crate::embed::contextual_document(title, heading_path, body)
        )
    }
}

/// A startup-safe embedder slot. The HTTP server can expose the terms/download
/// gate before a real model is loaded; protected vault routes stay unavailable
/// until [`RuntimeEmbedder::set`] installs the selected model.
pub struct RuntimeEmbedder {
    inner: RwLock<Option<Arc<dyn Embedder>>>,
    kind: std::sync::atomic::AtomicU8,
}

impl RuntimeEmbedder {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(None),
            kind: std::sync::atomic::AtomicU8::new(0),
        }
    }

    pub fn set(&self, embedder: Arc<dyn Embedder>, gemma: bool) {
        *self.inner.write().expect("runtime embedder poisoned") = Some(embedder);
        self.kind.store(
            if gemma { GEMMA_KIND } else { NOMIC_KIND },
            std::sync::atomic::Ordering::Release,
        );
    }

    /// Install an external search model (ADR-56). Its prefixes are its own,
    /// read from the model rather than from a built-in model's constants.
    pub fn set_external(&self, embedder: Arc<dyn Embedder>) {
        *self.inner.write().expect("runtime embedder poisoned") = Some(embedder);
        self.kind
            .store(EXTERNAL_KIND, std::sync::atomic::Ordering::Release);
    }

    fn active(&self) -> Result<Arc<dyn Embedder>, String> {
        self.inner
            .read()
            .expect("runtime embedder poisoned")
            .clone()
            .ok_or_else(|| "embedding model setup is not complete".to_string())
    }
}

impl Default for RuntimeEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

impl Embedder for RuntimeEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.active()?.embed(texts)
    }

    /// The installed model's dimension; 768, the built-in models' own,
    /// until one is installed.
    fn embedding_dim(&self) -> usize {
        self.active()
            .map(|embedder| embedder.embedding_dim())
            .unwrap_or(768)
    }

    fn is_ready(&self) -> bool {
        self.active().is_ok()
    }

    fn identity(&self) -> String {
        self.active()
            .map(|embedder| embedder.identity())
            .unwrap_or_else(|_| PENDING_IDENTITY.to_string())
    }

    fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String> {
        self.active()?.token_count(text, add_special_tokens)
    }

    fn doc_prefix(&self) -> String {
        match self.kind.load(std::sync::atomic::Ordering::Acquire) {
            NOMIC_KIND => "search_document: ".to_string(),
            EXTERNAL_KIND => self.active().map(|e| e.doc_prefix()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn query_prefix(&self) -> String {
        match self.kind.load(std::sync::atomic::Ordering::Acquire) {
            NOMIC_KIND => "search_query: ".to_string(),
            GEMMA_KIND => "task: search result | query: ".to_string(),
            EXTERNAL_KIND => self.active().map(|e| e.query_prefix()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn preferred_batch_size(&self) -> usize {
        self.active()
            .map(|embedder| embedder.preferred_batch_size())
            .unwrap_or(1)
    }

    fn waits_for_server(&self) -> bool {
        self.active()
            .is_ok_and(|embedder| embedder.waits_for_server())
    }

    fn last_failure_was_server_wide(&self) -> bool {
        self.active()
            .is_ok_and(|embedder| embedder.last_failure_was_server_wide())
    }

    fn close_match_measured(&self) -> bool {
        self.active()
            .is_ok_and(|embedder| embedder.close_match_measured())
    }

    fn document_input(&self, title: &str, heading_path: Option<&str>, body: &str) -> String {
        self.active()
            .map(|embedder| embedder.document_input(title, heading_path, body))
            .unwrap_or_else(|_| crate::embed::contextual_document(title, heading_path, body))
    }
}

/// Deterministic test embedder. Hashes each input to a fixed-dim vector so
/// tests can assert exact output without loading a real model.
#[allow(dead_code)]
pub struct StubEmbedder {
    dim: usize,
    tokenizer: Tokenizer,
}

impl StubEmbedder {
    #[allow(dead_code)]
    pub fn new(dim: usize) -> Self {
        use ahash::AHashMap;
        // WordLevel requires the unk token to be present in the vocab map.
        let mut vocab: AHashMap<String, u32> = AHashMap::new();
        vocab.insert("[UNK]".to_string(), 0);
        let model = WordLevel::builder()
            .vocab(vocab)
            .unk_token("[UNK]".to_string())
            .build()
            .expect("wordlevel model");
        let mut tokenizer = Tokenizer::new(model);
        tokenizer.with_pre_tokenizer(Some(Whitespace {}));
        Self { dim, tokenizer }
    }
}

impl Embedder for StubEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts.iter().map(|t| hash_to_vector(t, self.dim)).collect())
    }

    fn embedding_dim(&self) -> usize {
        self.dim
    }

    fn identity(&self) -> String {
        format!("stub-{}", self.dim)
    }

    fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String> {
        self.tokenizer
            .encode(text, add_special_tokens)
            .map(|encoding| encoding.get_ids().len())
            .map_err(|error| format!("failed tokenizing text: {error}"))
    }
}

#[allow(dead_code)]
fn hash_to_vector(input: &str, dim: usize) -> Vec<f32> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(input.as_bytes());
    let mut output = hasher.finalize_xof();

    let mut vector = Vec::with_capacity(dim);
    let mut bytes = [0u8; 4];
    for _ in 0..dim {
        output.fill(&mut bytes);
        let v = (u32::from_le_bytes(bytes) as f64 / u32::MAX as f64) * 2.0 - 1.0;
        vector.push(v as f32);
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
    for v in &mut vector {
        *v /= norm;
    }
    vector
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_embedder_produces_fixed_dim_vectors() {
        let embedder = StubEmbedder::new(384);
        let vectors = embedder
            .embed(&["hello".to_string(), "world".to_string()])
            .expect("embed");
        assert_eq!(vectors.len(), 2);
        assert_eq!(vectors[0].len(), 384);
        assert_eq!(vectors[1].len(), 384);
    }

    #[test]
    fn stub_embedder_is_deterministic_for_identical_input() {
        let embedder = StubEmbedder::new(384);
        let a = embedder.embed(&["hello".to_string()]).expect("embed");
        let b = embedder.embed(&["hello".to_string()]).expect("embed");
        assert_eq!(a, b);
    }

    #[test]
    fn stub_embedder_distinguishes_different_inputs() {
        let embedder = StubEmbedder::new(384);
        let a = embedder.embed(&["hello".to_string()]).expect("embed");
        let b = embedder.embed(&["world".to_string()]).expect("embed");
        assert_ne!(a, b);
    }

    #[test]
    fn stub_embedder_reports_its_dim() {
        let embedder = StubEmbedder::new(384);
        assert_eq!(embedder.embedding_dim(), 384);
    }

    #[test]
    fn stub_tokenizer_counts_whitespace_tokens() {
        let embedder = StubEmbedder::new(384);
        assert_eq!(
            embedder
                .token_count("hello world foo", false)
                .expect("encode"),
            3
        );
    }

    #[test]
    fn runtime_embedder_refuses_work_until_a_model_is_selected() {
        let runtime = RuntimeEmbedder::new();
        assert!(runtime.embed(&["hello".to_string()]).is_err());
        runtime.set(Arc::new(StubEmbedder::new(768)), false);
        assert_eq!(runtime.embed(&["hello".to_string()]).unwrap()[0].len(), 768);
        assert_eq!(runtime.query_prefix(), "search_query: ");
    }

    #[test]
    fn runtime_embedder_passes_on_whether_close_matches_were_measured() {
        struct Measured;
        impl Embedder for Measured {
            fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
                StubEmbedder::new(768).embed(texts)
            }
            fn embedding_dim(&self) -> usize {
                768
            }
            fn token_count(&self, text: &str, special: bool) -> Result<usize, String> {
                StubEmbedder::new(768).token_count(text, special)
            }
            fn close_match_measured(&self) -> bool {
                true
            }
        }
        let runtime = RuntimeEmbedder::new();
        assert!(!runtime.close_match_measured(), "no model yet");
        runtime.set(Arc::new(StubEmbedder::new(768)), false);
        assert!(!runtime.close_match_measured());
        runtime.set(Arc::new(Measured), true);
        assert!(runtime.close_match_measured());
    }

    #[test]
    fn runtime_embedder_reports_the_installed_models_dimension_and_prefixes() {
        let runtime = RuntimeEmbedder::new();
        assert_eq!(runtime.embedding_dim(), 768);
        assert_eq!(runtime.preferred_batch_size(), 1);

        let gemma = RuntimeEmbedder::new();
        gemma.set(Arc::new(StubEmbedder::new(768)), true);
        assert_eq!(gemma.query_prefix(), "task: search result | query: ");
        assert_eq!(gemma.doc_prefix(), "");

        let external = crate::embed::ExternalSearchModel::new(
            "http://127.0.0.1:9/v1",
            "m",
            None,
            "q: ",
            "d: ",
        );
        runtime.set_external(Arc::new(crate::embed::ExternalEmbedder::with_dimension(
            external, 1024,
        )));
        assert_eq!(runtime.embedding_dim(), 1024);
        assert_eq!(runtime.query_prefix(), "q: ");
        assert_eq!(runtime.doc_prefix(), "d: ");
        assert_eq!(runtime.preferred_batch_size(), 32);
        assert!(!runtime.waits_for_server());
    }
}
