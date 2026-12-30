//! An external search model (ADR-56): a server the operator names in the
//! environment that speaks the OpenAI embeddings call, `POST <url>/embeddings`
//! with `model` and `input`. Hatchdoor sends it note text and search queries
//! and checks every answer before it stores or compares a vector.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

use super::Embedder;

/// Texts sent in one request. Batches stay within one note, so most notes
/// fit in one request.
const REQUEST_BATCH: usize = 32;

/// How long one request may take before it counts as a server that cannot
/// be reached. Generous: a CPU-only server embedding a batch of 32 long
/// chunks can take this long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// The largest answer read. 32 vectors of 4,096 numbers as JSON text are
/// about 3 MB.
const RESPONSE_LIMIT_BYTES: u64 = 64 * 1024 * 1024;

/// How long a connection to the server may take before the server counts
/// as unreachable, so a host that is switched off fails a search in seconds
/// rather than at the request timeout.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The text the first contact embeds to learn the model's dimension.
const PROBE_TEXT: &str = "Hatchdoor search model check";

/// Why a call to the server failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// The server could not be reached, or said it is busy or failing on its
    /// own side (408, 429, 502, 503, 504): worth waiting for.
    Unreachable,
    /// The server refuses these settings (401, 403, 404, 405), does not
    /// speak the embeddings call, or now answers for another model: every
    /// input fails the same way until a setting changes.
    Settings,
    /// The server refused or mangled this input only.
    Input,
}

thread_local! {
    /// The last failed call's reason on this thread, read right after the
    /// call by the same thread (an Index build), so concurrent searches
    /// cannot change what the build sees.
    static LAST_FAILURE: std::cell::Cell<Option<Failure>> = const { std::cell::Cell::new(None) };
}

/// What the operator named in the environment. The key is kept out of
/// `Debug`, the identity and every message.
#[derive(Clone, PartialEq, Eq)]
pub struct ExternalSearchModel {
    url: String,
    name: String,
    api_key: Option<String>,
    query_prefix: String,
    document_prefix: String,
}

impl std::fmt::Debug for ExternalSearchModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalSearchModel")
            .field("url", &self.url)
            .field("name", &self.name)
            .field("api_key", &self.api_key.as_ref().map(|_| "[set]"))
            .field("query_prefix", &self.query_prefix)
            .field("document_prefix", &self.document_prefix)
            .finish()
    }
}

impl ExternalSearchModel {
    /// `url` is the base address, with or without a trailing slash.
    pub fn new(
        url: &str,
        name: &str,
        api_key: Option<&str>,
        query_prefix: &str,
        document_prefix: &str,
    ) -> Self {
        Self {
            url: url.trim_end_matches('/').to_string(),
            name: name.to_string(),
            api_key: api_key.map(str::to_string),
            query_prefix: query_prefix.to_string(),
            document_prefix: document_prefix.to_string(),
        }
    }

    /// The base address, as the operator wrote it less any trailing slash.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The model name sent in each request.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn endpoint(&self) -> String {
        format!("{}/embeddings", self.url)
    }

    /// Everything the identity holds except the dimension: the address, the
    /// model name and both prefixes, hashed so the stored identity and the
    /// log line that reports a change carry no address, and never the key.
    fn identity_base(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        for part in [
            &self.url,
            &self.name,
            &self.query_prefix,
            &self.document_prefix,
        ] {
            hasher.update(part.as_bytes());
            hasher.update(&[0]);
        }
        let hash = hasher.finalize().to_hex();
        format!("external-openai-ctx1-{}", &hash[..16])
    }

    /// The identity stored with the cache for this model at `dimension`.
    pub fn identity(&self, dimension: usize) -> String {
        format!("{}-{dimension}", self.identity_base())
    }

    /// The dimension `stored` records, when it is this model's identity: a
    /// later start reuses it without asking the server (ADR-56 decision 9).
    pub fn dimension_from_identity(&self, stored: &str) -> Option<usize> {
        let dimension = stored
            .strip_prefix(&self.identity_base())?
            .strip_prefix('-')?;
        dimension.parse().ok().filter(|dimension| *dimension > 0)
    }

    /// `message` with the key taken out, for any text that came from the
    /// server or the HTTP client.
    fn redact(&self, message: &str) -> String {
        match &self.api_key {
            Some(key) if !key.is_empty() => message.replace(key.as_str(), "[redacted]"),
            _ => message.to_string(),
        }
    }
}

/// A search model on another server. Built for one dimension, learned from
/// the server's first answer or from the identity stored with the cache.
pub struct ExternalEmbedder {
    model: ExternalSearchModel,
    dimension: usize,
    agent: ureq::Agent,
    /// Whether the last call, from any thread, failed because the server
    /// could not be reached or was busy. Cleared by the next answer.
    unreachable: AtomicBool,
}

impl ExternalEmbedder {
    /// An embedder for a model whose dimension is already known.
    pub fn with_dimension(model: ExternalSearchModel, dimension: usize) -> Self {
        Self {
            model,
            dimension,
            agent: agent(),
            unreachable: AtomicBool::new(false),
        }
    }

    /// Ask the server once to learn the model's dimension.
    pub fn connect(model: ExternalSearchModel) -> Result<Self, String> {
        Self::connect_with(model, agent())
    }

    /// [`Self::connect`], giving up after `timeout`: a later start asks the
    /// server whether the model still has the stored dimension, and must not
    /// wait long for a server that is down.
    pub fn connect_within(model: ExternalSearchModel, timeout: Duration) -> Result<Self, String> {
        Self::connect_with(model, agent_with_timeout(timeout))
    }

    fn connect_with(model: ExternalSearchModel, probe: ureq::Agent) -> Result<Self, String> {
        let vectors = request(&probe, &model, &[PROBE_TEXT.to_string()])
            .map_err(|failure| failure.message)?;
        let dimension = vectors.first().map(Vec::len).unwrap_or(0);
        if dimension == 0 {
            return Err(format!(
                "The search model at {} answered with an empty vector.",
                model.url
            ));
        }
        Ok(Self {
            model,
            dimension,
            agent: agent(),
            unreachable: AtomicBool::new(false),
        })
    }

    fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, RequestFailure> {
        let vectors = request(&self.agent, &self.model, texts)?;
        let settings = |message: String| RequestFailure {
            message,
            failure: Failure::Settings,
        };
        if vectors.len() != texts.len() {
            return Err(settings(format!(
                "The search model at {} answered {} vectors for {} texts; nothing was stored.",
                self.model.url,
                vectors.len(),
                texts.len()
            )));
        }
        vectors
            .into_iter()
            .map(|vector| {
                if vector.len() != self.dimension {
                    return Err(settings(format!(
                        "The search model at {} answered a vector of {} numbers where {} were expected; \
                         nothing was stored. A changed model needs a restart, which rebuilds the index.",
                        self.model.url,
                        vector.len(),
                        self.dimension
                    )));
                }
                normalised(vector).ok_or_else(|| RequestFailure {
                    message: format!(
                        "The search model at {} answered a vector that cannot be used (zero or not a number); \
                         nothing was stored.",
                        self.model.url
                    ),
                    failure: Failure::Input,
                })
            })
            .collect()
    }
}

impl Embedder for ExternalEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let mut vectors = Vec::with_capacity(texts.len());
        for batch in texts.chunks(REQUEST_BATCH) {
            match self.embed_batch(batch) {
                Ok(batch_vectors) => vectors.extend(batch_vectors),
                Err(failure) => {
                    self.unreachable
                        .store(failure.failure == Failure::Unreachable, Ordering::Release);
                    LAST_FAILURE.set(Some(failure.failure));
                    return Err(failure.message);
                }
            }
        }
        self.unreachable.store(false, Ordering::Release);
        LAST_FAILURE.set(None);
        Ok(vectors)
    }

    fn embedding_dim(&self) -> usize {
        self.dimension
    }

    fn identity(&self) -> String {
        self.model.identity(self.dimension)
    }

    fn token_count(&self, text: &str, add_special_tokens: bool) -> Result<usize, String> {
        Ok(estimate_tokens(text) + if add_special_tokens { 2 } else { 0 })
    }

    fn doc_prefix(&self) -> String {
        self.model.document_prefix.clone()
    }

    fn query_prefix(&self) -> String {
        self.model.query_prefix.clone()
    }

    fn preferred_batch_size(&self) -> usize {
        REQUEST_BATCH
    }

    fn waits_for_server(&self) -> bool {
        self.unreachable.load(Ordering::Acquire)
    }

    fn last_failure_was_server_wide(&self) -> bool {
        matches!(
            LAST_FAILURE.get(),
            Some(Failure::Unreachable | Failure::Settings)
        )
    }
}

fn agent() -> ureq::Agent {
    agent_with_timeout(REQUEST_TIMEOUT)
}

fn agent_with_timeout(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(timeout))
        .timeout_connect(Some(CONNECT_TIMEOUT.min(timeout)))
        .http_status_as_error(false)
        .user_agent(concat!("Hatchdoor/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

struct RequestFailure {
    message: String,
    failure: Failure,
}

#[derive(Deserialize)]
struct EmbeddingsAnswer {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    #[serde(default)]
    index: Option<usize>,
    embedding: Vec<f32>,
}

/// One `POST <url>/embeddings`, the vectors in input order, not yet checked
/// against the request.
fn request(
    agent: &ureq::Agent,
    model: &ExternalSearchModel,
    texts: &[String],
) -> Result<Vec<Vec<f32>>, RequestFailure> {
    let body = serde_json::json!({ "model": model.name, "input": texts });
    let mut call = agent.post(model.endpoint());
    if let Some(key) = model.api_key.as_deref().filter(|key| !key.is_empty()) {
        call = call.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = call.send_json(&body).map_err(|error| RequestFailure {
        message: model.redact(&format!(
            "Can't reach the search model at {}: {error}",
            model.url
        )),
        failure: Failure::Unreachable,
    })?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let text = response
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .unwrap_or_default();
        let excerpt: String = text.chars().take(300).collect();
        return Err(RequestFailure {
            message: model.redact(&format!(
                "The search model at {} answered HTTP {status}: {}",
                model.url,
                excerpt.trim()
            )),
            failure: match status {
                408 | 429 | 502 | 503 | 504 => Failure::Unreachable,
                401 | 403 | 404 | 405 => Failure::Settings,
                _ => Failure::Input,
            },
        });
    }
    let answer: EmbeddingsAnswer = response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT_BYTES)
        .read_json()
        .map_err(|error| RequestFailure {
            message: model.redact(&format!(
                "The search model at {} answered something that is not an embeddings answer: {error}",
                model.url
            )),
            failure: Failure::Settings,
        })?;
    let mut items = answer.data;
    if items.iter().all(|item| item.index.is_some()) {
        items.sort_by_key(|item| item.index);
    }
    Ok(items.into_iter().map(|item| item.embedding).collect())
}

/// `vector` scaled to length 1, or `None` when it has no length or holds a
/// number that is not finite.
fn normalised(mut vector: Vec<f32>) -> Option<Vec<f32>> {
    if vector.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let norm = vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt();
    if norm == 0.0 || !norm.is_finite() {
        return None;
    }
    for value in &mut vector {
        *value = (f64::from(*value) / norm) as f32;
    }
    Some(vector)
}

/// A stand-in for the model's own tokenizer, which Hatchdoor does not have
/// for an external search model. It leans high, so chunks lean short: it
/// must never count fewer tokens than the Gemma tokenizer does on English,
/// French, Chinese, Japanese, Arabic, emoji, base64 or hash text (ADR-56
/// decision 7).
///
/// A run of ASCII letters that reads as a word, all lower case or with only
/// its first letter capitalised, counts one token per three letters, rounded
/// up; any other run of letters (base64, identifiers, capitals) counts one
/// per letter. Every ASCII digit, punctuation mark and line break counts one;
/// spaces and tabs count nothing; a letter outside ASCII counts one; anything
/// else outside ASCII (emoji, symbols) counts one per UTF-8 byte, the most a
/// byte-fallback tokenizer can spend on it.
pub fn estimate_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut run = String::new();
    for character in text.chars() {
        if character.is_ascii_alphabetic() {
            run.push(character);
            continue;
        }
        tokens += letter_run_tokens(&run);
        run.clear();
        tokens += if character == ' ' || character == '\t' {
            0
        } else if character.is_ascii() || character.is_alphabetic() {
            1
        } else {
            character.len_utf8()
        };
    }
    tokens + letter_run_tokens(&run)
}

fn letter_run_tokens(run: &str) -> usize {
    let reads_as_word = run
        .chars()
        .skip(1)
        .all(|letter| letter.is_ascii_lowercase());
    if reads_as_word {
        run.len().div_ceil(3)
    } else {
        run.len()
    }
}

/// A fake OpenAI-compatible embeddings server for tests across the crate.
#[cfg(test)]
pub(crate) mod fake_server {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// One request the fake server received.
    #[derive(Clone, Debug)]
    pub(crate) struct Received {
        pub path: String,
        pub authorization: Option<String>,
        pub body: serde_json::Value,
    }

    pub(crate) type Answer = Box<dyn Fn(&serde_json::Value) -> (u16, String) + Send + Sync>;

    /// A fake OpenAI-compatible server on a loopback port, answering each
    /// request with `answer`.
    pub(crate) struct FakeServer {
        pub url: String,
        received: Arc<Mutex<Vec<Received>>>,
    }

    impl FakeServer {
        pub(crate) fn start(answer: Answer) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let url = format!("http://{}/v1", listener.local_addr().unwrap());
            let received = Arc::new(Mutex::new(Vec::new()));
            let log = received.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    let mut length = 0;
                    let mut authorization = None;
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        let header = header.trim_end();
                        if header.is_empty() {
                            break;
                        }
                        let (name, value) = header.split_once(':').unwrap();
                        match name.to_ascii_lowercase().as_str() {
                            "content-length" => length = value.trim().parse().unwrap(),
                            "authorization" => authorization = Some(value.trim().to_string()),
                            _ => {}
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let (status, text) = answer(&body);
                    log.lock().unwrap().push(Received {
                        path,
                        authorization,
                        body,
                    });
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                }
            });
            Self { url, received }
        }

        /// Answers every input with `vector`, reversing the order of the
        /// items while giving each its index, as a server may.
        pub(crate) fn answering(vector: Vec<f32>) -> Self {
            Self::start(Box::new(move |body| {
                let count = body["input"].as_array().map_or(0, Vec::len);
                let data: Vec<_> = (0..count)
                    .rev()
                    .map(|index| {
                        let mut v = vector.clone();
                        v[0] += index as f32;
                        serde_json::json!({ "object": "embedding", "index": index, "embedding": v })
                    })
                    .collect();
                (
                    200,
                    serde_json::json!({ "object": "list", "data": data }).to_string(),
                )
            }))
        }

        pub(crate) fn received(&self) -> Vec<Received> {
            self.received.lock().unwrap().clone()
        }
    }

    /// An address nothing listens on.
    pub(crate) fn closed_address() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        drop(listener);
        format!("http://{address}/v1")
    }
}

#[cfg(test)]
mod tests {
    use super::fake_server::{FakeServer, closed_address};
    use super::*;

    fn model(url: &str) -> ExternalSearchModel {
        ExternalSearchModel::new(
            url,
            "nomic-embed-text",
            Some("sk-secret-key-123"),
            "search_query: ",
            "search_document: ",
        )
    }

    #[test]
    fn requests_carry_the_name_the_key_and_a_batch_of_texts() {
        let server = FakeServer::answering(vec![3.0, 4.0]);
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);
        let texts: Vec<String> = (0..40).map(|i| format!("text {i}")).collect();

        let vectors = embedder.embed(&texts).expect("embed");

        assert_eq!(vectors.len(), 40);
        let received = server.received();
        assert_eq!(received.len(), 2, "40 texts go in two requests of up to 32");
        assert_eq!(received[0].path, "/v1/embeddings");
        assert_eq!(
            received[0].authorization.as_deref(),
            Some("Bearer sk-secret-key-123")
        );
        assert_eq!(received[0].body["model"], "nomic-embed-text");
        assert_eq!(received[0].body["input"].as_array().unwrap().len(), 32);
        assert_eq!(received[1].body["input"][7], "text 39");
    }

    #[test]
    fn no_key_sends_no_authorization() {
        let server = FakeServer::answering(vec![1.0, 0.0]);
        let model = ExternalSearchModel::new(&format!("{}/", server.url), "m", None, "", "");
        ExternalEmbedder::with_dimension(model, 2)
            .embed(&["a".to_string()])
            .expect("embed");
        let received = server.received();
        assert_eq!(received[0].path, "/v1/embeddings");
        assert_eq!(received[0].authorization, None);
    }

    #[test]
    fn prefixes_are_the_configured_ones_and_reach_the_server() {
        let server = FakeServer::answering(vec![1.0, 0.0]);
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);
        assert_eq!(embedder.query_prefix(), "search_query: ");
        assert_eq!(embedder.doc_prefix(), "search_document: ");
        let document = embedder.document_input("Runbook", Some("Restore"), "Stop first.");
        assert!(document.starts_with("search_document: "), "{document}");

        embedder
            .embed(&[
                format!("{}backups", embedder.query_prefix()),
                document.clone(),
            ])
            .expect("embed");

        let input = &server.received()[0].body["input"];
        assert_eq!(input[0], "search_query: backups");
        assert_eq!(input[1], document.as_str());
    }

    #[test]
    fn vectors_come_back_in_input_order_with_length_one() {
        let server = FakeServer::answering(vec![3.0, 4.0]);
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);

        let vectors = embedder
            .embed(&["first".to_string(), "second".to_string()])
            .expect("embed");

        // [3, 4] / 5 for the first input, [4, 4] / sqrt(32) for the second.
        assert!((vectors[0][0] - 0.6).abs() < 1e-6, "{vectors:?}");
        assert!((vectors[0][1] - 0.8).abs() < 1e-6, "{vectors:?}");
        assert!(
            (vectors[1][0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6,
            "{vectors:?}"
        );
        for vector in &vectors {
            let length: f32 = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((length - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_wrong_count_or_dimension_is_refused() {
        let short = FakeServer::start(Box::new(|_| {
            (
                200,
                r#"{"data":[{"index":0,"embedding":[1.0,0.0]}]}"#.to_string(),
            )
        }));
        let error = ExternalEmbedder::with_dimension(model(&short.url), 2)
            .embed(&["a".to_string(), "b".to_string()])
            .unwrap_err();
        assert!(error.contains("1 vectors for 2 texts"), "{error}");

        let wide = FakeServer::answering(vec![1.0, 0.0, 0.0]);
        let error = ExternalEmbedder::with_dimension(model(&wide.url), 2)
            .embed(&["a".to_string()])
            .unwrap_err();
        assert!(error.contains("3 numbers where 2"), "{error}");

        let zero = FakeServer::answering(vec![0.0, 0.0]);
        let embedder = ExternalEmbedder::with_dimension(model(&zero.url), 2);
        // The fake adds the index to the first number, so input 0 stays zero.
        assert!(embedder.embed(&["a".to_string()]).is_err());
    }

    #[test]
    fn connecting_learns_the_dimension() {
        let server = FakeServer::answering(vec![1.0; 5]);
        let embedder = ExternalEmbedder::connect(model(&server.url)).expect("connect");
        assert_eq!(embedder.embedding_dim(), 5);
        assert_eq!(embedder.identity(), model(&server.url).identity(5));
    }

    #[test]
    fn an_unreachable_server_is_named_and_the_key_never_appears() {
        let url = closed_address();
        let embedder = ExternalEmbedder::with_dimension(model(&url), 2);
        assert!(!embedder.waits_for_server());

        let error = embedder.embed(&["a".to_string()]).unwrap_err();

        assert!(
            error.contains(&format!("Can't reach the search model at {url}")),
            "{error}"
        );
        assert!(!error.contains("sk-secret-key-123"), "{error}");
        assert!(embedder.waits_for_server());
        let error = ExternalEmbedder::connect(model(&url)).err().unwrap();
        assert!(error.contains(&url), "{error}");
    }

    #[test]
    fn a_refusal_is_reported_without_the_key_and_is_not_waited_for() {
        let server = FakeServer::start(Box::new(|_| {
            (
                401,
                r#"{"error":"Incorrect API key provided: sk-secret-key-123"}"#.to_string(),
            )
        }));
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);
        let error = embedder.embed(&["a".to_string()]).unwrap_err();
        assert!(error.contains("HTTP 401"), "{error}");
        assert!(!error.contains("sk-secret-key-123"), "{error}");
        assert!(!embedder.waits_for_server());
        assert!(embedder.last_failure_was_server_wide());

        let busy = FakeServer::start(Box::new(|_| (503, "loading".to_string())));
        let embedder = ExternalEmbedder::with_dimension(model(&busy.url), 2);
        assert!(embedder.embed(&["a".to_string()]).is_err());
        assert!(embedder.waits_for_server());
        assert!(embedder.last_failure_was_server_wide());
    }

    #[test]
    fn a_refused_input_belongs_to_that_input_alone() {
        let server = FakeServer::start(Box::new(|body| {
            if body["input"][0] == "too long" {
                (500, "input is too large to process".to_string())
            } else {
                (
                    200,
                    r#"{"data":[{"index":0,"embedding":[1.0,0.0]}]}"#.to_string(),
                )
            }
        }));
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);

        assert!(embedder.embed(&["too long".to_string()]).is_err());
        assert!(!embedder.last_failure_was_server_wide());
        assert!(!embedder.waits_for_server());
        embedder.embed(&["fine".to_string()]).expect("embed");
        assert!(!embedder.last_failure_was_server_wide());
    }

    #[test]
    fn a_changed_dimension_is_server_wide() {
        let server = FakeServer::answering(vec![1.0, 0.0, 0.0]);
        let embedder = ExternalEmbedder::with_dimension(model(&server.url), 2);
        assert!(embedder.embed(&["a".to_string()]).is_err());
        assert!(embedder.last_failure_was_server_wide());
        assert!(!embedder.waits_for_server());
    }

    #[test]
    fn the_identity_holds_address_name_prefixes_and_dimension_but_not_the_key() {
        let base = ExternalSearchModel::new("http://a:1/v1", "m", Some("k1"), "q", "d");
        let identity = base.identity(768);
        assert!(identity.starts_with("external-openai-ctx1-"), "{identity}");
        assert!(identity.ends_with("-768"), "{identity}");
        assert!(!identity.contains("http"), "{identity}");

        let same_but_key = ExternalSearchModel::new("http://a:1/v1/", "m", Some("k2"), "q", "d");
        assert_eq!(same_but_key.identity(768), identity);
        for other in [
            ExternalSearchModel::new("http://b:1/v1", "m", None, "q", "d"),
            ExternalSearchModel::new("http://a:1/v1", "n", None, "q", "d"),
            ExternalSearchModel::new("http://a:1/v1", "m", None, "", "d"),
            ExternalSearchModel::new("http://a:1/v1", "m", None, "q", ""),
        ] {
            assert_ne!(other.identity(768), identity, "{other:?}");
        }
        assert_ne!(base.identity(1024), identity);

        assert_eq!(base.dimension_from_identity(&identity), Some(768));
        assert_eq!(
            base.dimension_from_identity(&base.identity(1024)),
            Some(1024)
        );
        let other = ExternalSearchModel::new("http://b:1/v1", "m", None, "q", "d");
        assert_eq!(other.dimension_from_identity(&identity), None);
        assert_eq!(
            base.dimension_from_identity("NomicEmbedTextV15-768-max1024-fastembed-v5-ctx1"),
            None
        );
    }

    #[test]
    fn debug_never_shows_the_key() {
        let shown = format!("{:?}", model("http://a:1/v1"));
        assert!(!shown.contains("sk-secret-key-123"), "{shown}");
        assert!(shown.contains("[set]"), "{shown}");
    }

    #[test]
    fn the_stand_in_count_follows_its_rules() {
        assert_eq!(estimate_tokens(""), 0);
        // "Hello" 2, "," 1, "world" 2, "!" 1.
        assert_eq!(estimate_tokens("Hello, world!"), 6);
        assert_eq!(estimate_tokens("2026"), 4);
        assert_eq!(estimate_tokens("été"), 3);
        assert_eq!(estimate_tokens("東京"), 2);
        assert_eq!(estimate_tokens("🙂"), 4);
        assert_eq!(estimate_tokens("a\nb"), 3);
        assert_eq!(estimate_tokens("Hatchdoor"), 3);
        assert_eq!(estimate_tokens("aGVsbG8"), 7);
        assert_eq!(estimate_tokens("NASA"), 4);
    }
}
