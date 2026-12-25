//! Undoing a delete (ADR-11, #848): what a delete has to remember, and the
//! one journaled write that takes it back.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::cache::parse::content_hash;
use crate::vault::markdown_links::note_dir;
use crate::vault::types::{NoteEntry, VaultIndex};

use super::asset_reach::{AssetReach, HeldFile};
use super::assets::asset_reference_rewrite_plan;
use super::fs_ops::read_existing_note;
use super::intent::IntentLog;
use super::notes::{
    CanvasRepair, create_destination_dirs, execute_note_mutation, slug_for_relative_path,
    touched_paths,
};
use super::rewrites::read_note_for_rewrite;
use super::types::{AssetMove, MovedFile, TextRewrite, WriteError, WriteOutcome, moved_files};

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
    /// The hashes of the texts `original_body` replaced as the text to go back
    /// to, which other records can still know the note by.
    earlier_originals: Vec<String>,
    assets: Vec<MovedAsset>,
    rewritten: Vec<RewrittenNote>,
    /// The files the note's text before the delete references, kept up to date
    /// while the note is in the trash, where no move reaches its links.
    held: Vec<HeldFile>,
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

/// Another note whose reference to a trashed asset the delete repointed, or
/// whose own undo did while that asset was in the trash.
#[derive(Debug, Clone)]
struct RewrittenNote {
    path: PathBuf,
    original: String,
    /// The hashes of the texts `original` replaced, as
    /// [`DeleteUndo::earlier_originals`] holds them.
    earlier_originals: Vec<String>,
    /// The files `original` references, kept up to date as
    /// [`DeleteUndo::held`] is.
    held: Vec<HeldFile>,
    /// The hash of the text the delete wrote.
    wrote: String,
    /// The hash of the text Hatchdoor left there last, the delete itself or the
    /// undo of another one. A note still at it has not been touched since.
    applied_hash: String,
}

impl RewrittenNote {
    fn new(path: PathBuf, original: String, held: Vec<HeldFile>, written: &str) -> Self {
        let hash = content_hash(written);
        Self {
            path,
            original,
            earlier_originals: Vec::new(),
            held,
            wrote: hash.clone(),
            applied_hash: hash,
        }
    }

    /// Whether `hash` is that of a text this record went back to, now or
    /// before.
    fn was_original(&self, hash: &str) -> bool {
        content_hash(&self.original) == hash
            || self.earlier_originals.iter().any(|earlier| earlier == hash)
    }

    /// Whether a text with this `hash` is one this record's delete led to, so
    /// whoever took it for the original should have had this one's.
    fn led_to(&self, hash: &str) -> bool {
        self.wrote == hash || self.applied_hash == hash
    }
}

impl DeleteUndo {
    /// Capture what undoing the planned delete takes. Called before anything
    /// moves, while every original text is still on disk.
    pub(super) fn before_delete(
        vault_root: &Path,
        index: &VaultIndex,
        entry: &NoteEntry,
        content_hash_before: &str,
        trash_relative: &str,
        asset_moves: &[AssetMove],
        rewrites: &[TextRewrite],
    ) -> Result<Self, WriteError> {
        let relative = |path: &Path| path.strip_prefix(vault_root).unwrap_or(path).to_path_buf();
        let trash_path = trashed_note_path(vault_root, trash_relative);
        let reach = AssetReach::new(vault_root, index, asset_moves);
        let body = read_existing_note(&entry.path, &entry.relative_path)?;
        let mut undo = Self {
            note: relative(&entry.path),
            relative_path: entry.relative_path.clone(),
            trashed_path: trash_relative.to_string(),
            trashed_hash: content_hash_before.trim().to_string(),
            original_body: None,
            earlier_originals: Vec::new(),
            assets: asset_moves
                .iter()
                .map(|asset| MovedAsset {
                    original: relative(&asset.source),
                    trashed: relative(&asset.destination),
                    looks: file_looks(&asset.source),
                })
                .collect(),
            rewritten: Vec::new(),
            held: reach.files_held_by(&body, note_dir(&entry.relative_path)),
        };
        for rewrite in rewrites {
            // The note's own rewrite is keyed to where it will be.
            if rewrite.path == trash_path {
                undo.original_body = Some(body.clone());
                undo.trashed_hash = content_hash(&rewrite.content);
                continue;
            }
            let path = relative(&rewrite.path);
            let original = read_existing_note(&rewrite.path, &path.to_string_lossy())?;
            let held = reach.files_held_by(&original, &folder_of(&path));
            undo.rewritten
                .push(RewrittenNote::new(path, original, held, &rewrite.content));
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

    /// The hash of the note's text before the delete.
    fn original_hash(&self) -> String {
        self.original_body
            .as_deref()
            .map_or_else(|| self.trashed_hash.clone(), content_hash)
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

/// The folder of the note at the Vault-relative `path`, as a link reads it.
fn folder_of(path: &Path) -> String {
    path.parent()
        .unwrap_or(Path::new(""))
        .to_string_lossy()
        .into_owned()
}

/// What an undo leaves for the deletes still remembered, for
/// [`RecentDeletes::mark_undone`].
#[derive(Debug)]
pub struct UndoneDelete {
    /// Every note whose text it wrote.
    written: Vec<WrittenNote>,
    /// The note that came back, when a link in its text had to change.
    changed: Option<RewrittenNote>,
}

/// The hashes of a note's text before and after a write.
#[derive(Debug)]
struct WrittenNote {
    path: PathBuf,
    /// More than one for the note that comes back, which other records can
    /// know by a text this one no longer goes back to.
    was: Vec<String>,
    is: String,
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

    /// Follow the files a write moved: a note in the trash can reference them,
    /// and its links are not rewritten there.
    pub(crate) fn follow_moves(&self, moves: &[MovedFile]) {
        if moves.is_empty() {
            return;
        }
        for record in self.records().iter_mut() {
            let record = Arc::make_mut(record);
            let rewritten = record.rewritten.iter_mut().flat_map(|note| &mut note.held);
            for file in record.held.iter_mut().chain(rewritten) {
                if let Some(moved) = moves.iter().find(|moved| moved.from == file.place) {
                    file.place.clone_from(&moved.to);
                }
            }
        }
    }

    /// Drop a delete that has been undone, and settle with the others what the
    /// two had to do with each other, so that undoing both gives every note its
    /// own text back whichever comes first. The files that returned are for
    /// [`Self::follow_moves`].
    pub(crate) fn mark_undone(&self, trashed_path: &str, undone: UndoneDelete) {
        let mut records = self.records();
        let Some(position) = records
            .iter()
            .position(|undo| undo.trashed_path == trashed_path)
        else {
            return;
        };
        let Some(record) = records.remove(position) else {
            return;
        };
        for other in records.iter_mut() {
            // Both repointed a note that is still there. The other's undo then
            // has to know the text this one left, and to go past what this one
            // had written.
            for written in &undone.written {
                let own = record.rewritten.iter().find(|note| {
                    note.path == written.path && written.was.contains(&note.applied_hash)
                });
                let known = Arc::make_mut(other)
                    .rewritten
                    .iter_mut()
                    .find(|note| note.path == written.path);
                if let Some(known) = known
                    && (written.was.contains(&known.applied_hash)
                        || own.is_some_and(|own| own.was_original(&known.applied_hash)))
                {
                    known.applied_hash.clone_from(&written.is);
                }
            }
            for own in &record.rewritten {
                let later = other.rewritten.iter().position(|note| {
                    note.path == own.path && own.led_to(&content_hash(&note.original))
                });
                if let Some(later) = later {
                    let later = &mut Arc::make_mut(other).rewritten[later];
                    later.earlier_originals.push(content_hash(&later.original));
                    later.original.clone_from(&own.original);
                    later.held.clone_from(&own.held);
                }
            }
            // Deleted after this delete repointed it: it takes back the text it
            // had before both.
            let repointed = record
                .rewritten
                .iter()
                .find(|note| note.path == other.note && note.led_to(&other.original_hash()));
            if let Some(note) = repointed {
                let other = Arc::make_mut(other);
                let replaced = other.original_hash();
                other.earlier_originals.push(replaced);
                other.original_body = Some(note.original.clone());
                other.held.clone_from(&note.held);
            }
            // Deleted before the other one, and back with a link into the trash
            // that the other undo takes out again.
            if let Some(note) = &undone.changed
                && other.rewritten.iter().all(|known| known.path != note.path)
                && other.assets.iter().any(|asset| {
                    note.held
                        .iter()
                        .any(|file| Path::new(&file.place) == asset.trashed)
                })
            {
                Arc::make_mut(other).rewritten.push(note.clone());
            }
        }
    }
}

pub(super) fn trashed_note_path(vault_root: &Path, trash_relative: &str) -> PathBuf {
    vault_root.join(format!("{trash_relative}.md"))
}

/// Put a deleted note back at its old path with the assets that went with it,
/// and restore the references the delete repointed. The second value is for
/// [`RecentDeletes::mark_undone`].
///
/// A note nobody touched since gets the exact text it had, but for a link that
/// would no longer reach its file, which moved or lost its name to another: that
/// one is changed to reach it where it is now (#970). For the note that comes
/// back, the outcome's warnings name a file that is gone. In a note
/// edited since, only the references to the returning assets change, and one
/// that cannot be rewritten is left alone and named in the warnings too.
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
) -> Result<(WriteOutcome, UndoneDelete), WriteError> {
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
    let reach = AssetReach::new(vault_root, index, &asset_moves);
    let (mut rewrites, mut warnings) = reference_restore_plan(
        vault_root,
        index,
        &reach,
        undo,
        trashed_slug.as_deref().unwrap_or(""),
        &asset_moves,
    );
    let mut changed = None;
    if let Some(trashed) = read_note_for_rewrite(&trash_path) {
        let original = undo.original_body.as_ref().unwrap_or(&trashed.content);
        let folder = note_dir(&undo.relative_path);
        let (body, lost) = reach.reconnect(original, folder, &undo.held);
        warnings.extend(
            lost.iter()
                .map(|file| lost_file_warning(&undo.relative_path, file)),
        );
        if body != trashed.content && !trashed.utf8 {
            warnings.push(left_alone_warning(&undo.relative_path));
        } else {
            changed = (body != *original).then(|| {
                RewrittenNote::new(
                    undo.note.clone(),
                    original.clone(),
                    undo.held.clone(),
                    &body,
                )
            });
            if body != trashed.content {
                rewrites.push(TextRewrite {
                    path: note_path.clone(),
                    original_hash: undo.trashed_hash.clone(),
                    content: body,
                });
            }
        }
    }

    let written = rewrites
        .iter()
        .map(|rewrite| WrittenNote {
            path: rewrite
                .path
                .strip_prefix(vault_root)
                .unwrap_or(&rewrite.path)
                .to_path_buf(),
            // The note that comes back is known to others by the text it had.
            was: if rewrite.path == note_path {
                let mut was = undo.earlier_originals.clone();
                was.push(undo.original_hash());
                was
            } else {
                vec![rewrite.original_hash.clone()]
            },
            is: content_hash(&rewrite.content),
        })
        .collect();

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
    let outcome = WriteOutcome {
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
        moved_files: moved_files(vault_root, &asset_moves),
        trashed_path: None,
        affected_paths,
    };
    Ok((outcome, UndoneDelete { written, changed }))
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

fn lost_file_warning(note: &str, file: &str) -> String {
    format!("'{note}' is back, but a link in it leads nowhere: '{file}' is gone.")
}

fn left_alone_warning(note: &str) -> String {
    format!(
        "'{note}' was left as it is: a link in it to a restored file, or to one of the same name, could not be updated."
    )
}

/// Point every reference to a returning asset back at its old place, and say
/// which notes had to be left alone.
fn reference_restore_plan(
    vault_root: &Path,
    index: &VaultIndex,
    reach: &AssetReach<'_>,
    undo: &DeleteUndo,
    trashed_slug: &str,
    asset_moves: &[AssetMove],
) -> (Vec<TextRewrite>, Vec<String>) {
    let mut unreadable = BTreeSet::new();
    let mut rewrites = Vec::new();
    // A note that gets its earlier text back is left out of the pass below,
    // which would read that text against the Vault as it is now, with the files
    // still in the trash.
    let mut restored = HashSet::new();
    for note in &undo.rewritten {
        let path = vault_root.join(&note.path);
        match read_note_for_rewrite(&path) {
            Some(text) if content_hash(&text.content) == note.applied_hash => {
                restored.insert(path.clone());
                rewrites.push(TextRewrite {
                    path,
                    original_hash: note.applied_hash.clone(),
                    content: reach
                        .reconnect(&note.original, &folder_of(&note.path), &note.held)
                        .0,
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
    if !asset_moves.is_empty() {
        rewrites.extend(asset_reference_rewrite_plan(
            reach,
            index,
            |entry| entry.slug == trashed_slug || restored.contains(&entry.path),
            &[],
            &mut unrewritable,
        ));
    }
    let left_alone: BTreeSet<String> = unrewritable
        .into_iter()
        .map(|note| note.relative_path)
        .collect();

    let warnings = left_alone
        .into_iter()
        .map(|note| left_alone_warning(&note))
        .chain(unreadable.into_iter().map(|note| {
            format!("'{note}' was left as it is: it could not be read, so check its links to the restored files.")
        }))
        .collect();
    (rewrites, warnings)
}
