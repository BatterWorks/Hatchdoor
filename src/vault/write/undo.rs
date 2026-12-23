//! Undoing a delete (ADR-11, #848): what a delete has to remember, and the
//! one journaled write that takes it back.

use std::cell::Cell;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::cache::parse::content_hash;
use crate::vault::markdown_links::{markdown_destinations, percent_decode};
use crate::vault::types::{NoteEntry, VaultIndex};

use super::assets::{asset_reference_rewrite_plan, transform_asset_references};
use super::fs_ops::read_existing_note;
use super::intent::IntentLog;
use super::notes::{
    CanvasRepair, create_destination_dirs, execute_note_mutation, slug_for_relative_path,
    touched_paths,
};
use super::paths::{relative_link_target, same_existing_path};
use super::rewrites::{merge_rewrites, read_note_for_rewrite, rewrite_base_or_read};
use super::types::{AssetMove, TextRewrite, WriteError, WriteOutcome};

/// What one delete moved and rewrote, and the text it replaced.
///
/// Paths are relative to the Vault, so a record outlives a change of the
/// Vault's folder and can never name a file outside it.
#[derive(Debug, Clone)]
pub struct DeleteUndo {
    /// The note's own file, extension included.
    note: PathBuf,
    /// The note's path without its extension, as every result names it.
    relative_path: String,
    /// Where the note went, as the delete's result names it.
    trashed_path: String,
    /// The hash of the note as the delete left it in the trash.
    trashed_hash: String,
    /// The note's text before the delete, when the delete repointed a
    /// reference inside it.
    original_body: Option<String>,
    assets: Vec<MovedAsset>,
    rewritten: Vec<RewrittenNote>,
    /// Assets of other deletes undone while this note was in the trash, where
    /// their undo could not reach a reference this note holds.
    returned_since: Vec<MovedAsset>,
}

#[derive(Debug, Clone)]
struct MovedAsset {
    original: PathBuf,
    trashed: PathBuf,
    /// What the file looked like before the move, which a move keeps, so
    /// another file under its name in the trash is told apart from it.
    looks: Option<FileLooks>,
}

type FileLooks = (u64, Option<SystemTime>);

fn file_looks(path: &Path) -> Option<FileLooks> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|metadata| !metadata.is_dir())
        .map(|metadata| (metadata.len(), metadata.modified().ok()))
}

/// Another note whose reference to a trashed asset the delete repointed.
#[derive(Debug, Clone)]
struct RewrittenNote {
    path: PathBuf,
    original: String,
    /// The hash of the text the delete wrote. A note still at it has not been
    /// touched since.
    applied_hash: String,
}

impl DeleteUndo {
    /// Capture what undoing the planned delete takes. Called before anything
    /// moves, while every original text is still on disk.
    pub(super) fn before_delete(
        vault_root: &Path,
        entry: &NoteEntry,
        content_hash_before: &str,
        trash_relative: &str,
        asset_moves: &[AssetMove],
        rewrites: &[TextRewrite],
    ) -> Result<Self, WriteError> {
        let relative = |path: &Path| path.strip_prefix(vault_root).unwrap_or(path).to_path_buf();
        let trash_path = trashed_note_path(vault_root, trash_relative);
        let mut undo = Self {
            note: relative(&entry.path),
            relative_path: entry.relative_path.clone(),
            trashed_path: trash_relative.to_string(),
            trashed_hash: content_hash_before.trim().to_string(),
            original_body: None,
            assets: asset_moves
                .iter()
                .map(|asset| MovedAsset {
                    original: relative(&asset.source),
                    trashed: relative(&asset.destination),
                    looks: file_looks(&asset.source),
                })
                .collect(),
            rewritten: Vec::new(),
            returned_since: Vec::new(),
        };
        for rewrite in rewrites {
            // The note's own rewrite is keyed to where it will be.
            if rewrite.path == trash_path {
                undo.original_body = Some(read_existing_note(&entry.path, &entry.relative_path)?);
                undo.trashed_hash = content_hash(&rewrite.content);
                continue;
            }
            let path = relative(&rewrite.path);
            undo.rewritten.push(RewrittenNote {
                original: read_existing_note(&rewrite.path, &path.to_string_lossy())?,
                path,
                applied_hash: content_hash(&rewrite.content),
            });
        }
        Ok(undo)
    }

    /// Where the delete put the note, as its result named it.
    pub fn trashed_path(&self) -> &str {
        &self.trashed_path
    }

    /// Where the note was, without its extension.
    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }

    /// The note's file in the trash, relative to the Vault, for a sentence.
    fn trashed_file(&self) -> String {
        format!("{}.md", self.trashed_path)
    }

    /// Whether both records name a same file in the trash. Only the later of
    /// two such deletes can still find its own file there.
    fn shares_trash_with(&self, other: &Self) -> bool {
        self.trashed_path == other.trashed_path
            || self.assets.iter().any(|asset| {
                other
                    .assets
                    .iter()
                    .any(|earlier| earlier.trashed == asset.trashed)
            })
    }
}

/// How many deletes one Vault remembers. The app only offers the latest; the
/// rest cover other tabs and people on the same server.
const REMEMBERED_DELETES: usize = 20;

/// The deletes one Vault can still take back, newest last, held in memory
/// only: a restart forgets them (ADR-11).
#[derive(Debug, Default)]
pub struct RecentDeletes {
    records: Mutex<VecDeque<Arc<DeleteUndo>>>,
}

impl RecentDeletes {
    fn records(&self) -> MutexGuard<'_, VecDeque<Arc<DeleteUndo>>> {
        // Every change below leaves the list whole, so a panic elsewhere
        // while it was held says nothing against it.
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remember a delete, forgetting the oldest one past the limit and any
    /// whose place in the trash this one took.
    pub(crate) fn remember(&self, undo: DeleteUndo) {
        let mut records = self.records();
        records.retain(|earlier| !earlier.shares_trash_with(&undo));
        while records.len() >= REMEMBERED_DELETES {
            records.pop_front();
        }
        records.push_back(Arc::new(undo));
    }

    /// The delete that put a note at `trashed_path`, as its result named it.
    pub(crate) fn find(&self, trashed_path: &str) -> Option<Arc<DeleteUndo>> {
        self.records()
            .iter()
            .find(|undo| undo.trashed_path == trashed_path)
            .cloned()
    }

    /// Drop a delete that has been undone, and tell the others which assets
    /// left the trash with it: a note deleted after this one can still hold a
    /// reference to the trashed copy.
    pub(crate) fn mark_undone(&self, trashed_path: &str) {
        let mut records = self.records();
        let Some(position) = records
            .iter()
            .position(|undo| undo.trashed_path == trashed_path)
        else {
            return;
        };
        let Some(undone) = records.remove(position) else {
            return;
        };
        for other in records.iter_mut().filter(|_| !undone.assets.is_empty()) {
            Arc::make_mut(other)
                .returned_since
                .extend(undone.assets.iter().cloned());
        }
    }
}

pub(super) fn trashed_note_path(vault_root: &Path, trash_relative: &str) -> PathBuf {
    vault_root.join(format!("{trash_relative}.md"))
}

/// Put a deleted note back at its old path with the assets that went with it,
/// and restore the references the delete repointed.
///
/// A note nobody touched since gets the exact text it had. In one edited
/// since, only the references to the returning assets change, and one that
/// cannot be rewritten is left alone and named in the outcome's warnings.
///
/// Everything is checked before anything is written. An occupied old path is
/// a [`WriteError::Conflict`], which can be tried again once it is free;
/// a trashed file that is gone or changed is
/// [`WriteError::UndoUnavailable`]. Nothing is ever overwritten to make room.
pub fn undo_delete_note(
    vault_root: &Path,
    index: &VaultIndex,
    undo: &DeleteUndo,
    intent_log: Option<&IntentLog>,
) -> Result<WriteOutcome, WriteError> {
    let note_path = vault_root.join(&undo.note);
    let trash_path = trashed_note_path(vault_root, &undo.trashed_path);
    let asset_moves: Vec<AssetMove> = undo
        .assets
        .iter()
        .map(|asset| AssetMove {
            source: vault_root.join(&asset.trashed),
            destination: vault_root.join(&asset.original),
        })
        .collect();

    ensure_still_in_trash(vault_root, undo, &trash_path, &asset_moves)?;
    ensure_old_paths_free(vault_root, undo, &note_path, &asset_moves)?;

    // The trash is normally not indexed. Where it is, the note about to leave
    // it is not another note.
    let trashed_slug = index
        .ordered_entries()
        .into_iter()
        .find(|entry| entry.path == trash_path)
        .map(|entry| entry.slug);
    let (mut rewrites, mut warnings) = reference_restore_plan(
        vault_root,
        index,
        undo,
        trashed_slug.as_deref().unwrap_or(""),
        &asset_moves,
    );
    match restored_body(vault_root, undo, &note_path, &trash_path) {
        RestoredBody::AsTrashed => {}
        RestoredBody::Rewritten(content) => rewrites.push(TextRewrite {
            path: note_path.clone(),
            original_hash: undo.trashed_hash.clone(),
            content,
        }),
        RestoredBody::Unrewritable => warnings.push(left_alone_warning(&undo.relative_path)),
    }

    create_destination_dirs(vault_root, &note_path, "note", &asset_moves)?;
    let mutation = execute_note_mutation(
        vault_root,
        intent_log,
        "undo delete note",
        &trash_path,
        &undo.relative_path,
        &note_path,
        &undo.trashed_hash,
        &asset_moves,
        rewrites,
        // The delete left every canvas as written, so their cards find the
        // note again by themselves (ADR-53).
        CanvasRepair::Leave,
        &mut |_| Ok(()),
    )?;

    let (rewritten_notes, affected_paths) =
        touched_paths(mutation.rewritten, &trash_path, &note_path, &asset_moves);
    Ok(WriteOutcome {
        slug: Some(slug_for_relative_path(
            index,
            &undo.relative_path,
            &note_path,
            trashed_slug.as_deref(),
        )),
        relative_path: Some(undo.relative_path.clone()),
        content_hash: Some(content_hash(&mutation.moved_content)),
        quality_warnings: warnings,
        rewritten_notes,
        moved_assets: asset_moves.len(),
        trashed_path: None,
        affected_paths,
    })
}

/// Refuse when what the delete put in the trash is no longer there as it left
/// it.
fn ensure_still_in_trash(
    vault_root: &Path,
    undo: &DeleteUndo,
    trash_path: &Path,
    asset_moves: &[AssetMove],
) -> Result<(), WriteError> {
    let trashed_note = undo.trashed_file();
    if !is_regular_file(trash_path) {
        return Err(WriteError::UndoUnavailable(format!(
            "This delete can no longer be undone: '{trashed_note}' is not in the trash any more."
        )));
    }
    if content_hash(&read_existing_note(trash_path, &trashed_note)?) != undo.trashed_hash {
        return Err(WriteError::UndoUnavailable(format!(
            "This delete can no longer be undone: '{trashed_note}' was changed in the trash. \
             The note is still there."
        )));
    }
    for (moved, asset) in undo.assets.iter().zip(asset_moves) {
        let what_happened = match file_looks(&asset.source) {
            None => "is not in the trash any more",
            looks if looks != moved.looks => "was changed in the trash",
            Some(_) => continue,
        };
        return Err(WriteError::UndoUnavailable(format!(
            "This delete can no longer be undone: '{}' {what_happened}. \
             The note is still in the trash at '{trashed_note}'.",
            shown(vault_root, &asset.source)
        )));
    }
    Ok(())
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn shown(vault_root: &Path, path: &Path) -> String {
    path.strip_prefix(vault_root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Refuse when anything sits where the note or one of its assets was.
fn ensure_old_paths_free(
    vault_root: &Path,
    undo: &DeleteUndo,
    note_path: &Path,
    asset_moves: &[AssetMove],
) -> Result<(), WriteError> {
    // `Report.MD` beside a returning `Report.md` would be a twin the index
    // hides (#637), so either counts as taken.
    let twin = vault_root.join(crate::vault::note_file_name(
        vault_root,
        &undo.relative_path,
    ));
    let taken = occupant(vault_root, note_path)
        .or_else(|| occupant(vault_root, &twin))
        .or_else(|| {
            asset_moves
                .iter()
                .find_map(|asset| occupant(vault_root, &asset.destination))
        });
    match taken {
        None => Ok(()),
        Some(path) => Err(WriteError::Conflict(format!(
            "Nothing was changed: something else is at '{}' now. \
             The deleted note is still in the trash at '{}'.",
            shown(vault_root, &path),
            undo.trashed_file()
        ))),
    }
}

/// What keeps a file from being created at `path`: something already there,
/// or a parent that is not a folder.
fn occupant(vault_root: &Path, path: &Path) -> Option<PathBuf> {
    if fs::symlink_metadata(path).is_ok() {
        return Some(path.to_path_buf());
    }
    path.ancestors()
        .skip(1)
        .take_while(|ancestor| *ancestor != vault_root)
        .find(|ancestor| fs::symlink_metadata(ancestor).is_ok())
        .filter(|ancestor| !ancestor.is_dir())
        .map(Path::to_path_buf)
}

enum RestoredBody {
    /// The trashed text is already the one to put back.
    AsTrashed,
    Rewritten(String),
    /// It needs a change, and the file is not valid UTF-8 to make it in.
    Unrewritable,
}

/// The note's own text as it goes back: the one it had before the delete,
/// with a reference to an asset that left the trash meanwhile following it.
fn restored_body(
    vault_root: &Path,
    undo: &DeleteUndo,
    note_path: &Path,
    trash_path: &Path,
) -> RestoredBody {
    let Some(trashed) = read_note_for_rewrite(trash_path) else {
        return RestoredBody::AsTrashed;
    };
    let mut body = undo
        .original_body
        .clone()
        .unwrap_or_else(|| trashed.content.clone());
    let note_dir = note_path.parent().unwrap_or(vault_root);
    for asset in &undo.returned_since {
        let trashed_asset = vault_root.join(&asset.trashed);
        let original_asset = vault_root.join(&asset.original);
        if fs::symlink_metadata(&trashed_asset).is_ok()
            || fs::symlink_metadata(&original_asset).is_err()
        {
            continue;
        }
        body = transform_asset_references(&body, |target| {
            // Nothing is left at the trashed path to compare files by.
            (without_dots(&note_dir.join(target)) == trashed_asset)
                .then(|| relative_link_target(vault_root, note_path, &original_asset))
                .flatten()
                .unwrap_or_else(|| target.to_string_lossy().into_owned())
        });
    }
    if body == trashed.content {
        RestoredBody::AsTrashed
    } else if trashed.utf8 {
        RestoredBody::Rewritten(body)
    } else {
        RestoredBody::Unrewritable
    }
}

/// `path` with every `.` and `..` worked out from its text alone.
fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            other => plain.push(other),
        }
    }
    plain
}

fn left_alone_warning(note: &str) -> String {
    format!("'{note}' was left as it is: it still points at the trashed copy of a restored file.")
}

/// Whether a link or embed in `content` still names one of `trashed_assets`,
/// in a form the rewrite does not read, such as one typed with `%20` since.
/// Text that only mentions the path, in a code block for one, does not count.
fn still_names_trashed_asset(
    vault_root: &Path,
    note_dir: &Path,
    content: &str,
    trashed_assets: &[AssetMove],
) -> bool {
    let found = Cell::new(false);
    let check = |written: &str| {
        let decoded = percent_decode(written);
        let names_one = [written, decoded.as_str()].iter().any(|target| {
            [note_dir, vault_root].iter().any(|folder| {
                let named = folder.join(target);
                trashed_assets
                    .iter()
                    .any(|asset| same_existing_path(&named, &asset.source))
            })
        });
        found.set(found.get() || names_one);
    };
    transform_asset_references(content, |target| {
        let written = target.to_string_lossy().into_owned();
        check(&written);
        written
    });
    for destination in markdown_destinations(content) {
        check(destination);
    }
    found.get()
}

/// Point every reference to a returning asset back at its old place, and say
/// which notes had to be left alone.
fn reference_restore_plan(
    vault_root: &Path,
    index: &VaultIndex,
    undo: &DeleteUndo,
    trashed_slug: &str,
    asset_moves: &[AssetMove],
) -> (Vec<TextRewrite>, Vec<String>) {
    let mut unreadable = BTreeSet::new();
    let mut rewrites = Vec::new();
    for note in &undo.rewritten {
        let path = vault_root.join(&note.path);
        match read_note_for_rewrite(&path) {
            Some(text) if content_hash(&text.content) == note.applied_hash => {
                rewrites.push(TextRewrite {
                    path,
                    original_hash: note.applied_hash.clone(),
                    content: note.original.clone(),
                });
            }
            // Edited since: the pass below changes its references alone.
            Some(_) => {}
            None if fs::symlink_metadata(&path).is_ok() => {
                unreadable.insert(shown(vault_root, &path));
            }
            // Deleted or moved since. A moved one is in the index the pass
            // below reads.
            None => {}
        }
    }

    let mut unrewritable = Vec::new();
    for asset in asset_moves {
        let planned = asset_reference_rewrite_plan(
            vault_root,
            index,
            trashed_slug,
            &asset.source,
            &asset.destination,
            &rewrites,
            &mut unrewritable,
        );
        rewrites = merge_rewrites(rewrites, planned);
    }

    let mut left_alone: BTreeSet<String> = unrewritable
        .into_iter()
        .map(|note| note.relative_path)
        .collect();
    if !asset_moves.is_empty() {
        for entry in index.ordered_entries() {
            if entry.slug == trashed_slug {
                continue;
            }
            let Some(text) = rewrite_base_or_read(&entry.path, &rewrites) else {
                continue;
            };
            let note_dir = entry.path.parent().unwrap_or(vault_root);
            if still_names_trashed_asset(vault_root, note_dir, &text.content, asset_moves) {
                left_alone.insert(entry.relative_path);
            }
        }
    }

    let warnings = left_alone
        .into_iter()
        .map(|note| left_alone_warning(&note))
        .chain(unreadable.into_iter().map(|note| {
            format!("'{note}' was left as it is: it could not be read, so check its links to the restored files.")
        }))
        .collect();
    (rewrites, warnings)
}
