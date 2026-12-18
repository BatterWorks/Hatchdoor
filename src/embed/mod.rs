#[cfg(feature = "eval")]
pub mod candle_embedder;
pub mod context;
pub mod embedder;
pub mod external;
pub mod fastembed_embedder;
pub mod hub;
pub mod matryoshka;

#[cfg(feature = "eval")]
pub use candle_embedder::{NomicV2Embedder, Qwen3Embedder};
pub use context::contextual_document;
pub use embedder::{Embedder, PENDING_IDENTITY, RuntimeEmbedder, StubEmbedder};
pub use external::{ExternalEmbedder, ExternalSearchModel, estimate_tokens};
pub use fastembed_embedder::{FastembedEmbedder, identity_without_revision};
pub use matryoshka::MatryoshkaEmbedder;
