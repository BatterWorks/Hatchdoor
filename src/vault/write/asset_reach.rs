//! Which file a reference in a note reaches, before an operation's moves and
//! after them, and what to write when the two differ (#874).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::vault::markdown_links::relative_path;
use crate::vault::paths::{LinkForm, is_servable_asset, join_vault_path};
use crate::vault::types::{AssetRelocation, VaultIndex};

use super::assets::{
    FileReference, NewReference, ReferenceSyntax, transform_asset_references,
    visit_asset_references,
};
use super::paths::in_trash;
use super::types::AssetMove;

/// The files one operation moves, and how every reference resolves before and
/// after it.
///
/// A reference is read the way the app reads it: by the index's own ladder
/// (`VaultIndex::resolve_asset`), then as a path from the note's folder, which
/// is how a file the index does not list is still shown. A file no reader
/// displays, such as a video, is also found from the Vault root. The app opens
/// a Markdown link to a PDF (#907) or a canvas (#970) alone. One to any other
/// file works only in a reader that takes it from the note's folder, and has to
/// go on doing so.
///
/// Built with no moves, it also answers which files a note references, for the
/// attachment list and the note download (#908).
pub(super) struct AssetReach<'a> {
    vault_root: &'a Path,
    canonical_root: Option<PathBuf>,
    index: &'a VaultIndex,
    moves: Vec<AssetRelocation>,
}

impl<'a> AssetReach<'a> {
    pub(super) fn new(vault_root: &'a Path, index: &'a VaultIndex, moves: &[AssetMove]) -> Self {
        let mut reach = Self {
            vault_root,
            canonical_root: fs::canonicalize(vault_root).ok(),
            index,
            moves: Vec::new(),
        };
        let relocations = moves
            .iter()
            .filter_map(|asset| {
                let written_from = vault_relative(vault_root, &asset.source)?;
                let from = reach
                    .vault_path_of(&asset.source)
                    .unwrap_or_else(|| written_from.clone());
                let to = vault_relative(vault_root, &asset.destination)?;
                // The index leaves the trash out by default, so nothing may
                // count on finding a file there by name or from the root.
                let listed = is_servable_asset(Path::new(&to))
                    && !in_trash(&to)
                    && (index.asset_paths.contains(&written_from)
                        || in_trash(&from)
                        || !is_servable_asset(Path::new(&from)));
                Some(AssetRelocation { from, to, listed })
            })
            .collect();
        reach.moves = relocations;
        reach
    }

    /// `content` with every reference that would lose its file changed to
    /// reach it, for a note that sits in `folder_before` now and in
    /// `folder_after` once the operation is done. Every other byte is kept.
    pub(super) fn follow(&self, content: &str, folder_before: &str, folder_after: &str) -> String {
        transform_asset_references(content, |reference| {
            let target = reference.target;
            if self.opens_a_note(reference, folder_before) {
                return Some(NewReference::Keep);
            }
            let (file, form) = self.reached_now(target, folder_before)?;
            Some(self.reaching(reference, form, &self.place_after(file), folder_after))
        })
    }

    /// Each file `content` references, for a note in `folder` before the moves,
    /// and where the moves leave it.
    pub(super) fn files_held_by(&self, content: &str, folder: &str) -> Vec<HeldFile> {
        let mut held: Vec<HeldFile> = Vec::new();
        visit_asset_references(content, |reference| {
            if self.opens_a_note(reference, folder) {
                return true;
            }
            let Some((file, form)) = self.reached_now(reference.target, folder) else {
                return false;
            };
            if held.iter().all(|known| known.target != reference.target) {
                held.push(HeldFile {
                    target: reference.target.to_string(),
                    form,
                    place: self.place_after(file),
                });
            }
            true
        });
        held
    }

    /// `content` with every reference to one of the files in `held` reaching it
    /// where it is once the moves are done, for a note in `folder`, and the
    /// last known place of each file that is gone. Every other byte is kept.
    pub(super) fn reconnect(
        &self,
        content: &str,
        folder: &str,
        held: &[HeldFile],
    ) -> (String, BTreeSet<String>) {
        let lost = RefCell::new(BTreeSet::new());
        let content = transform_asset_references(content, |reference| {
            if self.opens_a_note(reference, folder) {
                return Some(NewReference::Keep);
            }
            let file = held.iter().find(|file| file.target == reference.target)?;
            let place = self.place_after(file.place.clone());
            let is_there = self.moves.iter().any(|asset| asset.to == place)
                || self.vault_root.join(&place).is_file();
            if is_there {
                return Some(self.reaching(reference, file.form, &place, folder));
            }
            if self.reached_for(reference, file.form, folder).is_none() {
                lost.borrow_mut().insert(place);
            }
            Some(NewReference::Keep)
        });
        (content, lost.into_inner())
    }

    /// Where the moves leave the file at `place`.
    fn place_after(&self, place: String) -> String {
        self.moves
            .iter()
            .find(|asset| asset.from == place)
            .map_or(place, |asset| asset.to.clone())
    }

    /// What makes `reference`, whose path had `form`, lead to `file` from
    /// `folder` once the moves are done.
    fn reaching(
        &self,
        reference: &FileReference<'_>,
        form: LinkForm,
        file: &str,
        folder: &str,
    ) -> NewReference {
        if self.reached_for(reference, form, folder).as_deref() == Some(file) {
            return NewReference::Keep;
        }
        let path = if works_from_the_folder_alone(reference, form) {
            relative_path(folder, file)
        } else {
            self.written_as(reference, form, file, folder)
        };
        if is_wikilink(reference) && !fits_a_wikilink(&path) {
            NewReference::Markdown(path)
        } else {
            NewReference::Path(path)
        }
    }

    /// The file `reference`, whose path had `form`, leads to from `folder` once
    /// the moves are done.
    fn reached_for(
        &self,
        reference: &FileReference<'_>,
        form: LinkForm,
        folder: &str,
    ) -> Option<String> {
        if works_from_the_folder_alone(reference, form) {
            beside_note(reference.target, folder).and_then(|path| self.file_at(&path, &self.moves))
        } else {
            self.reached_after(reference.target, folder)
        }
    }

    /// The Vault-relative path of every file the app shows or opens from
    /// `content`, for a note in `folder` before the moves. A file named twice
    /// can be listed twice.
    ///
    /// A file reached through a symbolic link is left out, since it cannot be
    /// moved by that path.
    pub(super) fn files_named_in(&self, content: &str, folder: &str) -> Vec<String> {
        let mut files = files_in(content, |reference| self.file_shown(reference, folder));
        files.retain(|path| self.has_no_link(path));
        files
    }

    /// The Vault-relative path of every file `content` references, for a note in
    /// `folder` before the moves. A file named twice can be listed twice.
    pub(super) fn files_referenced_in(&self, content: &str, folder: &str) -> Vec<String> {
        files_in(content, |reference| self.file_referenced(reference, folder))
    }

    /// `content` with every reference the app shows or opens a file for made a
    /// Markdown link to the path `new_path` answers for that file's
    /// Vault-relative path, for a note in `folder`. On `None` the reference
    /// stays as written.
    pub(super) fn relink(
        &self,
        content: &str,
        folder: &str,
        new_path: impl FnMut(&str) -> Option<String>,
    ) -> String {
        let new_path = RefCell::new(new_path);
        transform_asset_references(content, |reference| {
            if reference.syntax == ReferenceSyntax::Wikilink && !opens_as_a_file(reference.target) {
                return None;
            }
            let file = self.file_referenced(reference, folder)?;
            let path = (new_path.borrow_mut())(&file);
            Some(path.map_or(NewReference::Keep, NewReference::Markdown))
        })
    }

    /// The file `reference` names, as the app finds it: by the index, then from
    /// the note's folder, then, for a file the app does not display, from the
    /// Vault root. A link the app opens no file for counts from the note's
    /// folder alone.
    ///
    /// Unlike [`Self::file_shown`], which plans a move, it asks the index first
    /// and keeps a file behind a symbolic link.
    fn file_referenced(&self, reference: &FileReference<'_>, folder: &str) -> Option<String> {
        let target = reference.target;
        let from_folder_only = is_plain_markdown_link(reference)
            || (reference.syntax == ReferenceSyntax::Wikilink && !opens_as_a_file(target));
        if from_folder_only {
            return beside_note(target, folder).and_then(|path| self.file_at(&path, &[]));
        }
        self.reached(target, folder, &[]).map(|(path, _)| path)
    }

    /// The file the app shows or opens for `reference`, by the path that leads
    /// to it.
    ///
    /// The note's folder is asked on disk first: the index can miss a file
    /// written a moment ago and answer with a namesake.
    fn file_shown(&self, reference: &FileReference<'_>, folder: &str) -> Option<String> {
        let target = reference.target;
        let exists = |path: &String| self.vault_root.join(path).is_file();
        let beside = beside_note(target, folder).filter(exists);
        if is_plain_markdown_link(reference) {
            return beside;
        }
        if reference.syntax == ReferenceSyntax::Wikilink && !opens_as_a_file(target) {
            return None;
        }
        beside
            .or_else(|| self.index.resolve_asset(target, folder).map(str::to_string))
            .or_else(|| {
                from_root(target)
                    .map(|(path, _)| path)
                    .filter(|path| !is_servable_asset(Path::new(path)) && exists(path))
            })
    }

    /// Whether the Vault-relative `path` leads to its file without a symbolic
    /// link on the way or in its last place.
    fn has_no_link(&self, path: &str) -> bool {
        self.canonical_root.as_ref().is_some_and(|root| {
            fs::canonicalize(self.vault_root.join(path)).is_ok_and(|file| file == root.join(path))
        })
    }

    /// Whether a plain wikilink opens a note rather than the file of that
    /// name.
    fn opens_a_note(&self, reference: &FileReference<'_>, folder: &str) -> bool {
        reference.syntax == ReferenceSyntax::Wikilink
            && !opens_as_a_file(reference.target)
            && self
                .index
                .resolve_wikilink_match(reference.target, folder)
                .is_some()
    }

    /// The file `target` reaches before the moves.
    ///
    /// The index can miss a file written a moment ago. One that is about to
    /// move counts all the same, or its reference would be left behind.
    fn reached_now(&self, target: &str, folder: &str) -> Option<(String, LinkForm)> {
        let moving = |path: &String| self.moves.iter().any(|asset| asset.from == *path);
        if let Some(path) = beside_note(target, folder).filter(moving) {
            return Some((path, LinkForm::NoteRelative));
        }
        self.reached(target, folder, &[]).or_else(|| {
            from_root(target)
                .and_then(|(path, form)| Some((self.file_at(&path, &[])?, form)))
                .filter(|(path, _)| moving(path))
        })
    }

    /// The file `target` reaches once every move is done.
    fn reached_after(&self, target: &str, folder: &str) -> Option<String> {
        self.reached(target, folder, &self.moves)
            .map(|(path, _)| path)
    }

    fn reached(
        &self,
        target: &str,
        folder: &str,
        moves: &[AssetRelocation],
    ) -> Option<(String, LinkForm)> {
        if let Some((path, form)) = self.index.resolve_asset_after(target, folder, moves) {
            return Some((path.to_string(), form));
        }
        if let Some(path) = beside_note(target, folder).and_then(|path| self.file_at(&path, moves))
        {
            return Some((path, LinkForm::NoteRelative));
        }
        let (path, form) = from_root(target)?;
        let file = self.file_at(&path, moves)?;
        (!is_servable_asset(Path::new(&file))).then_some((file, form))
    }

    /// The file at the Vault-relative `path` once `moves` are done.
    fn file_at(&self, path: &str, moves: &[AssetRelocation]) -> Option<String> {
        if moves.iter().any(|asset| asset.to == path) {
            return Some(path.to_string());
        }
        self.on_disk(path)
            .filter(|path| moves.iter().all(|asset| asset.from != *path))
    }

    /// The author's own form of a path to `file`, wherever that form reaches
    /// it from `folder`, and otherwise the first one that does. It is one the
    /// link can carry, unless no such path reaches the file.
    fn written_as(
        &self,
        reference: &FileReference<'_>,
        form: LinkForm,
        file: &str,
        folder: &str,
    ) -> String {
        let name = file.rsplit('/').next().unwrap_or(file).to_string();
        let relative = relative_path(folder, file);
        let anchored = format!("/{file}");
        let bare = !reference.target.contains(['/', '\\']);
        let candidates = match form {
            _ if bare => [name, relative.clone(), anchored, file.to_string()],
            LinkForm::Root => [anchored, relative.clone(), file.to_string(), name],
            LinkForm::VaultRelative => [file.to_string(), anchored, relative.clone(), name],
            LinkForm::NoteRelative | LinkForm::ByName => {
                [relative.clone(), anchored, file.to_string(), name]
            }
        };
        candidates
            .into_iter()
            .filter(|candidate| !is_wikilink(reference) || fits_a_wikilink(candidate))
            .find(|candidate| self.reached_after(candidate, folder).as_deref() == Some(file))
            .unwrap_or(relative)
    }

    /// The file at the Vault-relative `path`, by the place it has in the
    /// Vault. A link to a moving file stands for that file, since it leads
    /// nowhere once the file has gone.
    fn on_disk(&self, path: &str) -> Option<String> {
        let path = self.vault_root.join(path);
        if !path.is_file() {
            return None;
        }
        let place = self.vault_path_of(&path)?;
        let leads_to = fs::canonicalize(&path)
            .ok()
            .and_then(|file| vault_relative(self.canonical_root.as_deref()?, &file));
        Some(match leads_to {
            Some(file)
                if self.moves.iter().any(|asset| asset.from == file)
                    && self.moves.iter().all(|asset| asset.from != place) =>
            {
                file
            }
            _ => place,
        })
    }

    /// The Vault-relative path of `path` with every linked folder on the way
    /// followed, but not a link in its last place: that one is a file of its
    /// own.
    fn vault_path_of(&self, path: &Path) -> Option<String> {
        let folder = fs::canonicalize(path.parent()?).ok()?;
        vault_relative(
            self.canonical_root.as_deref()?,
            &folder.join(path.file_name()?),
        )
    }
}

/// A file a note references, remembered so that the note can go on reaching it.
#[derive(Debug, Clone)]
pub(super) struct HeldFile {
    /// The path as the note names it, without a suffix such as `#page=3`.
    target: String,
    form: LinkForm,
    /// Where the file is, relative to the Vault.
    pub(super) place: String,
}

/// Whether `reference` has to work in a reader that takes it from the note's
/// folder, since the app looks no file up for it.
fn works_from_the_folder_alone(reference: &FileReference<'_>, form: LinkForm) -> bool {
    is_plain_markdown_link(reference) && form == LinkForm::NoteRelative
}

fn is_wikilink(reference: &FileReference<'_>) -> bool {
    matches!(
        reference.syntax,
        ReferenceSyntax::Wikilink | ReferenceSyntax::Embed
    )
}

/// Whether a wikilink to `path` names all of it. A reader takes `#` and `?` for
/// the end of the path, the link itself ends at `|`, `]` and the end of the
/// line, and white space around the path is dropped.
fn fits_a_wikilink(path: &str) -> bool {
    !path.contains(|c: char| matches!(c, '#' | '?' | '|' | ']') || c.is_control())
        && path.trim() == path
}

/// Every file `look_up` answers for the references in `content`, in order.
fn files_in(content: &str, look_up: impl Fn(&FileReference<'_>) -> Option<String>) -> Vec<String> {
    let mut files = Vec::new();
    visit_asset_references(content, |reference| {
        let file = look_up(reference);
        let known = file.is_some();
        files.extend(file);
        known
    });
    files
}

/// Whether `reference` is a Markdown link the app does not look a file up for:
/// it does so only for a PDF or a canvas (`FileLink` in the web app's
/// `NoteFiles.tsx`).
fn is_plain_markdown_link(reference: &FileReference<'_>) -> bool {
    reference.syntax == ReferenceSyntax::MarkdownLink && !opens_as_a_file(reference.target)
}

/// Whether the app opens a plain link to `target` as a file: only a PDF or a
/// canvas.
fn opens_as_a_file(target: &str) -> bool {
    let name = target.to_ascii_lowercase();
    name.ends_with(".pdf") || name.ends_with(".canvas")
}

/// `target` as a path from the note's own folder. A leading `/` names the
/// Vault root, and never that folder.
fn beside_note(target: &str, folder: &str) -> Option<String> {
    (!target.starts_with('/'))
        .then(|| join_vault_path(folder, target))
        .flatten()
}

/// `target` as a path from the Vault root, with or without a leading `/`.
fn from_root(target: &str) -> Option<(String, LinkForm)> {
    let form = if target.starts_with('/') {
        LinkForm::Root
    } else {
        LinkForm::VaultRelative
    };
    Some((join_vault_path("", target)?, form))
}

fn vault_relative(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root).ok()?.to_str().map(str::to_string)
}
