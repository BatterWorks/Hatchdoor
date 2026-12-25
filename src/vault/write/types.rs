use schemars::JsonSchema;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOutcome {
    pub slug: Option<String>,
    pub relative_path: Option<String>,
    pub content_hash: Option<String>,
    pub quality_warnings: Vec<String>,
    pub rewritten_notes: usize,
    pub moved_assets: usize,
    /// Every file this operation moved, the note's own aside.
    pub moved_files: Vec<MovedFile>,
    pub trashed_path: Option<String>,
    /// Absolute paths created, modified, or removed by this operation
    /// (primary file, rewritten backlink notes, moved assets, rename source).
    pub affected_paths: Vec<std::path::PathBuf>,
}

/// A file other than a note that a write moved, by its Vault-relative paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedFile {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, JsonSchema)]
pub struct AttachmentInfo {
    pub relative_path: String,
    pub size_bytes: u64,
    pub content_hash: String,
    /// The containing folder's layer (`None` = default surface). Additive and
    /// always present, like the `layer` field on note responses.
    pub layer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentOutcome {
    pub attachment: AttachmentInfo,
    pub rewritten_notes: usize,
    pub trashed_path: Option<String>,
    pub cleanup_warning: Option<String>,
    /// The move this operation made, if it made one.
    pub moved_files: Vec<MovedFile>,
    /// Absolute paths created, modified, or removed by this operation.
    pub affected_paths: Vec<std::path::PathBuf>,
}

/// A note that links to a note or file an operation is moving or renaming, or
/// to an attachment on its way to the trash, but whose link cannot be rewritten in place, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnrewritableNote {
    pub relative_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    Conflict(String),
    InvalidInput(String),
    /// No body heading matches the requested section. Nothing was written.
    HeadingNotFound(String),
    Io(String),
    /// Every note, in path order, whose link to a note or file that moves, an
    /// attachment going to the trash included, would have to change but cannot
    /// be rewritten. Nothing was written (#360).
    LinkRewriteUnsupported(Vec<UnrewritableNote>),
    /// A delete can no longer be undone: what it put in the trash is gone or
    /// changed. Nothing was written, and trying again cannot help (#848).
    UndoUnavailable(String),
}

impl WriteError {
    const RECOVERY_REQUIRED_PREFIX: &'static str = "recovery required: ";

    pub(crate) fn recovery_required(details: String) -> Self {
        Self::Io(format!("{}{details}", Self::RECOVERY_REQUIRED_PREFIX))
    }

    pub(crate) fn recovery_message(&self) -> Option<&str> {
        let Self::Io(message) = self else {
            return None;
        };
        message
            .strip_prefix(Self::RECOVERY_REQUIRED_PREFIX)
            .map(|_| message.as_str())
    }
}

#[derive(Debug, Clone)]
pub(super) struct TextRewrite {
    pub(super) path: PathBuf,
    /// The content hash of what was on disk at `path` when the plan first
    /// read it, which is the text `content` was derived from.
    ///
    /// It is the CAS expectation the rewrite commits against, so the check
    /// covers the whole span from plan to commit rather than the microsecond
    /// between the journal's own re-read and its rename. Without it a
    /// concurrent manual save landing part-way through a multi-note apply
    /// loop is read back as the "original" and silently replaced by text
    /// derived from the stale copy (#321).
    pub(super) original_hash: String,
    pub(super) content: String,
}

#[derive(Debug, Clone)]
pub(super) struct AssetMove {
    pub(super) source: PathBuf,
    pub(super) destination: PathBuf,
}

pub(super) fn moved_files(vault_root: &Path, moves: &[AssetMove]) -> Vec<MovedFile> {
    let relative = |path: &Path| {
        path.strip_prefix(vault_root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    };
    moves
        .iter()
        .map(|asset| MovedFile {
            from: relative(&asset.source),
            to: relative(&asset.destination),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MutationPhase {
    Note,
    Asset,
    Rewrite,
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
