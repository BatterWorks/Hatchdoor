use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::cache::parse::{content_hash, for_non_code_line, parse_fence_marker};
use crate::vault::markdown_links::{encode_link_path, percent_decode};
use crate::vault::paths::split_wikilink_asset_body;
use crate::vault::types::{NoteEntry, VaultIndex};

use super::fs_ops::{bounded_vault_path, read_existing_note};
use super::paths::{
    ensure_existing_path_inside_root, is_markdown_path, is_trashed_path, relative_link_target,
    resolve_reference_inside_root, same_existing_path, unique_trash_attachment_relative_path,
    vault_relative_dir,
};
use super::rewrites::{RewriteBase, non_utf8_note, planned_base, rewrite_base_or_read};
use super::types::{AssetMove, TextRewrite, UnrewritableNote, WriteError};

/// Plan which assets travel with a moving note and every reference rewrite
/// that follows from it.
///
/// Planning creates nothing: the caller creates each move's destination
/// folder once the whole operation is known to go ahead, so a refusal leaves
/// the Vault exactly as it was. A note whose reference to a travelling asset
/// cannot be rewritten is added to `unrewritable`, as
/// [`asset_reference_rewrite_plan`] describes.
pub(super) fn asset_move_plan(
    vault_root: &Path,
    index: &VaultIndex,
    moved_entry: &NoteEntry,
    destination_note: &Path,
    to_trash: bool,
    baseline_rewrites: &[TextRewrite],
    unrewritable: &mut Vec<UnrewritableNote>,
) -> Result<(Vec<AssetMove>, Vec<TextRewrite>), WriteError> {
    // Bounded like the pre-edit check that let this move start (#672).
    let content = read_existing_note(&moved_entry.path, &moved_entry.relative_path)?;
    let source_dir = moved_entry.path.parent().unwrap_or(vault_root);
    let destination_dir = destination_note.parent().unwrap_or(vault_root);
    // The note's own folder, as a prefix an asset's vault-relative path must
    // carry to count as living inside it. Empty for a note at the vault root,
    // whose folder is the whole Vault.
    let own_folder_prefix = match vault_relative_dir(vault_root, source_dir) {
        Some(relative) if relative.is_empty() => String::new(),
        Some(relative) => format!("{relative}/"),
        None => {
            return Err(WriteError::InvalidInput(
                "path cannot escape the vault".to_string(),
            ));
        }
    };
    // Every reference is resolved before anything is planned from any of them.
    // Collapsing `.` and `..` up front matters twice over: an unresolved `..`
    // both misplaces the destination (it lands relative to an unrelated
    // directory) and reaches the move primitives, which walk a path one plain
    // name at a time and refuse anything else (#225). Resolving the whole set
    // first also keeps a refusal side-effect-free, since an earlier reference
    // would otherwise have had its destination folder created by the time a
    // later one is found to point out of the Vault.
    let mut resolved = Vec::new();
    let mut seen = HashSet::new();
    for relative_asset in referenced_assets(&content) {
        if !seen.insert(relative_asset.clone()) {
            continue;
        }
        let Some(source_relative) =
            resolve_reference_inside_root(vault_root, source_dir, &relative_asset)
        else {
            return Err(WriteError::InvalidInput(format!(
                "asset reference '{}' resolves outside the vault",
                relative_asset.display()
            )));
        };
        resolved.push((relative_asset, source_relative));
    }

    // A root note's own folder is the whole Vault, so the folder rule alone
    // would send every asset it references along with it, including ones
    // other notes still embed (#701). For a root note only, an asset another
    // note uses stays where it is.
    let used_elsewhere = own_folder_prefix.is_empty().then(|| {
        AssetsUsedElsewhere::collect(vault_root, index, &moved_entry.slug, baseline_rewrites)
    });

    let mut moves: Vec<AssetMove> = Vec::new();
    let mut rewrites = Vec::new();
    // Where each travelling file goes, by its Vault-relative path rather than
    // by the way a reference spells it: `a.png` and `./a.png` are one file and
    // one move (#873).
    let mut travelling: HashMap<String, PathBuf> = HashMap::new();
    let mut stationary: HashMap<PathBuf, String> = HashMap::new();
    for (relative_asset, source_relative) in resolved {
        if travelling.contains_key(&source_relative) {
            continue;
        }
        let source_asset = vault_root.join(&source_relative);
        if !source_asset.exists() || !source_asset.is_file() {
            continue;
        }
        ensure_existing_path_inside_root(vault_root, &source_asset)?;
        if is_trashed_path(vault_root, &source_asset)? {
            continue;
        }
        // An asset travels with the note only when it already lives inside the
        // note's own folder. One kept elsewhere - the shared attachments folder
        // of the usual Obsidian layout - stays put, and the moving note's own
        // reference is repointed at it from the destination instead. Scattering
        // such a folder across the Vault on an ordinary note move was the
        // decided-against behaviour in #225.
        let used_by_another_note = used_elsewhere
            .as_ref()
            .is_some_and(|used| used.contains(&source_asset));
        let own_folder_relative = if used_by_another_note {
            None
        } else {
            source_relative.strip_prefix(&own_folder_prefix)
        };
        let Some(own_folder_relative) = own_folder_relative else {
            if let Some(target) = relative_link_target(vault_root, destination_note, &source_asset)
            {
                stationary.insert(relative_asset, target);
            }
            continue;
        };
        let destination_asset = if to_trash {
            // Trashing a note: the asset keeps its path under .hatchdoor-trash,
            // as the note does, so the trashed copy still shows it and both can
            // be carried back by hand (#873). The trash may already hold that
            // name from an earlier delete. Relocate to a unique name rather
            // than failing the delete.
            vault_root.join(unique_trash_attachment_relative_path(
                vault_root,
                &source_relative,
                &moves,
            ))
        } else {
            destination_dir.join(own_folder_relative)
        };
        // A rename keeps the note in its folder, so an asset inside that folder
        // is already sitting at the destination computed for it. That is the one
        // occupied destination which is not a collision at all: it is the same
        // file, it has nowhere to go, and the note's reference to it stays
        // valid, so no move and no rewrite are planned (#238). The test is file
        // identity rather than string equality, so a destination reached through
        // a symlink counts as in place too - the asset stays put and the
        // reference still resolves to it. A trash destination is always a fresh
        // unique path and never matches its own source.
        if same_existing_path(&source_asset, &destination_asset) {
            continue;
        }
        if !to_trash && destination_asset.exists() {
            return Err(WriteError::Conflict(format!(
                "Destination asset already exists: '{}'",
                bounded_vault_path(vault_root, &destination_asset)
            )));
        }
        moves.push(AssetMove {
            source: source_asset.clone(),
            destination: destination_asset.clone(),
        });
        travelling.insert(source_relative, destination_asset.clone());
        let mut baseline = baseline_rewrites.to_vec();
        baseline.extend(rewrites.clone());
        rewrites.extend(asset_reference_rewrite_plan(
            vault_root,
            index,
            &moved_entry.slug,
            &source_asset,
            &destination_asset,
            &baseline,
            unrewritable,
        ));
    }
    // `asset_reference_rewrite_plan` leaves the moving note out, so its own
    // references are repointed here: one to an asset outside its folder that
    // stays, and one to a travelling asset that no longer reaches it as
    // written. The rewrite is keyed to the note's destination path: by the
    // time rewrites are applied, the note itself has already moved there.
    if !stationary.is_empty() || !travelling.is_empty() {
        // The backlink planner keys the note's own self-link rewrite to that
        // same destination path (#254), and the merge keeps only the last
        // entry per path, so this composes onto whatever is already planned
        // for the note instead of appending a rewrite that would discard it.
        // The locally accumulated rewrites are consulted first, because they
        // are applied after the baseline.
        let planned = planned_base(destination_note, &rewrites)
            .or_else(|| planned_base(destination_note, baseline_rewrites));
        // No plan yet for the note: its body is the one already read above,
        // from the source path the move will carry to `destination_note`
        // untouched, so that read is also the on-disk original this rewrite
        // must commit against.
        let base = planned.unwrap_or_else(|| RewriteBase {
            original_hash: content_hash(&content),
            content: content.clone(),
            utf8: true,
        });
        let rewritten = transform_asset_references(&base.content, |target| {
            stationary
                .get(target)
                .cloned()
                .or_else(|| {
                    let destination_asset =
                        travelling_destination(vault_root, source_dir, &travelling, target)?;
                    travelling_reference(vault_root, destination_note, target, destination_asset)
                })
                .unwrap_or_else(|| target.to_string_lossy().into_owned())
        });
        if rewritten != base.content {
            rewrites.push(TextRewrite {
                path: destination_note.to_path_buf(),
                original_hash: base.original_hash,
                content: rewritten,
            });
        }
    }
    Ok((moves, rewrites))
}

/// Where the asset `reference` reaches from the moving note's old folder goes,
/// when it is one of those `travelling`. A path from the note's folder wins
/// over the same path from the Vault root, and a leading `/` means the root
/// alone, as in [`resolve_path_ladder`](crate::vault::paths::resolve_path_ladder).
fn travelling_destination<'a>(
    vault_root: &Path,
    source_dir: &Path,
    travelling: &'a HashMap<String, PathBuf>,
    reference: &Path,
) -> Option<&'a PathBuf> {
    let from_root = reference.strip_prefix("/").ok();
    if from_root.is_none()
        && let Some(beside_note) = resolve_reference_inside_root(vault_root, source_dir, reference)
        && vault_root.join(&beside_note).exists()
    {
        return travelling.get(&beside_note);
    }
    let from_root = from_root.unwrap_or(reference);
    travelling.get(&resolve_reference_inside_root(
        vault_root, vault_root, from_root,
    )?)
}

/// What the moving note must write instead of `reference` to reach an asset
/// that travelled to `destination_asset`, or `None` when the reference still
/// reaches it as written.
///
/// It usually does, because the asset keeps its place relative to the note.
/// It does not when the reference names the folder the note left
/// (`../folder/a.png`, `folder/a.png`), or when the trash already held the asset's name and
/// it was given another one there (#873).
fn travelling_reference(
    vault_root: &Path,
    destination_note: &Path,
    reference: &Path,
    destination_asset: &Path,
) -> Option<String> {
    let destination_dir = destination_note.parent().unwrap_or(vault_root);
    let reached = resolve_reference_inside_root(vault_root, destination_dir, reference)
        .map(|relative| vault_root.join(relative));
    if reached.as_deref() == Some(destination_asset) {
        return None;
    }
    relative_link_target(vault_root, destination_note, destination_asset)
}

/// The file every Markdown link or embed and every wikilink in a note's prose
/// names. A Markdown destination is read as written and then percent-decoded,
/// as [`transform_asset_references`] reads it: that is how it writes one, so a
/// link it wrote must still be seen here on the note's next move.
pub(super) fn referenced_assets(content: &str) -> Vec<PathBuf> {
    let mut assets = Vec::new();
    for_non_code_line(content, |line| {
        visit_markdown_targets(line, &mut |target| {
            assets.extend(asset_path_from_target(target));
            let decoded = percent_decode(target);
            if decoded != target {
                assets.extend(asset_path_from_target(&decoded));
            }
        });
        visit_wiki_targets(line, &mut |target| {
            assets.extend(asset_path_from_target(target));
        });
    });
    assets
}

/// The files the Vault's other notes reference, for deciding which of a root
/// note's assets are its alone (#701).
///
/// A reference counts in every form a reader resolves: a path from the
/// note's own folder, a path from the Vault root (with or without a leading
/// `/`), and a bare name found anywhere in the Vault. A bare name the index
/// cannot resolve, such as a video's, counts for every file of that name, so
/// an unresolved form errs towards leaving an asset where it is. A Markdown
/// target counts as written and percent-decoded, and in its `<...>` form.
struct AssetsUsedElsewhere {
    files: HashSet<PathBuf>,
    bare_names: HashSet<String>,
    /// Another note could not be read, so what it references is unknown and
    /// every asset is treated as used.
    unknown: bool,
}

impl AssetsUsedElsewhere {
    fn collect(
        vault_root: &Path,
        index: &VaultIndex,
        moved_slug: &str,
        baseline_rewrites: &[TextRewrite],
    ) -> Self {
        let mut used = Self {
            files: HashSet::new(),
            bare_names: HashSet::new(),
            unknown: false,
        };
        for entry in index.ordered_entries() {
            if entry.slug == moved_slug {
                continue;
            }
            // Read as the operation will leave it, and lossily when the note
            // is not UTF-8: a reference read too eagerly only keeps an asset
            // in place.
            // A note too large or locked to read could embed anything, so it
            // keeps every asset where it is rather than lose one its link
            // still names.
            let Some(base) = rewrite_base_or_read(&entry.path, baseline_rewrites) else {
                used.unknown = true;
                continue;
            };
            let note_dir = entry.path.parent().unwrap_or(vault_root);
            let note_dir_relative = vault_relative_dir(vault_root, note_dir).unwrap_or_default();
            for_non_code_line(&base.content, |line| {
                let mut visit = |target: &str| {
                    used.record(vault_root, index, note_dir, &note_dir_relative, target);
                };
                visit_markdown_targets(line, &mut visit);
                visit_angle_markdown_targets(line, &mut visit);
                visit_wiki_targets(line, &mut visit);
            });
        }
        used
    }

    fn record(
        &mut self,
        vault_root: &Path,
        index: &VaultIndex,
        note_dir: &Path,
        note_dir_relative: &str,
        target: &str,
    ) {
        let target = target.trim();
        let target = target.split(['?', '#']).next().unwrap_or(target);
        let decoded = percent_decode(target);
        self.record_form(vault_root, index, note_dir, note_dir_relative, target);
        if decoded != target {
            self.record_form(vault_root, index, note_dir, note_dir_relative, &decoded);
        }
    }

    fn record_form(
        &mut self,
        vault_root: &Path,
        index: &VaultIndex,
        note_dir: &Path,
        note_dir_relative: &str,
        target: &str,
    ) {
        let from_root = target.strip_prefix('/');
        let mut candidates = Vec::new();
        if let Some(asset) = asset_path_from_target(from_root.unwrap_or(target)) {
            let base = if from_root.is_some() {
                vault_root
            } else {
                note_dir
            };
            candidates.extend(resolve_reference_inside_root(vault_root, base, &asset));
            if from_root.is_none() {
                candidates.extend(resolve_reference_inside_root(
                    vault_root, vault_root, &asset,
                ));
            }
        }
        let by_index = index.resolve_asset(target, note_dir_relative);
        match by_index {
            Some(hit) => candidates.push(hit.to_string()),
            None if !target.contains('/') && asset_path_from_target(target).is_some() => {
                self.bare_names.insert(target.to_lowercase());
            }
            None => {}
        }
        for candidate in candidates {
            if let Ok(file) = vault_root.join(candidate).canonicalize() {
                self.files.insert(file);
            }
        }
    }

    fn contains(&self, asset: &Path) -> bool {
        self.unknown
            || asset
                .canonicalize()
                .is_ok_and(|file| self.files.contains(&file))
            || asset
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| self.bare_names.contains(&name.to_lowercase()))
    }
}

/// Repoint every other note's reference to `source_asset` at
/// `destination_asset`.
///
/// A note that cannot be read is skipped. A note that is not valid UTF-8 is
/// skipped when it holds no reference to the asset and added to
/// `unrewritable` when it does, for the caller to refuse the operation
/// (#360).
pub(super) fn asset_reference_rewrite_plan(
    vault_root: &Path,
    index: &VaultIndex,
    moved_slug: &str,
    source_asset: &Path,
    destination_asset: &Path,
    baseline_rewrites: &[TextRewrite],
    unrewritable: &mut Vec<UnrewritableNote>,
) -> Vec<TextRewrite> {
    let mut rewrites = Vec::new();
    for entry in index.ordered_entries() {
        if entry.slug == moved_slug {
            continue;
        }
        let Some(base) = rewrite_base_or_read(&entry.path, baseline_rewrites) else {
            continue;
        };
        let content = base.content;
        let rewritten = transform_asset_references(&content, |target| {
            let note_dir = entry.path.parent().unwrap_or(vault_root);
            let resolved = note_dir.join(target);
            if target.is_absolute() || !same_existing_path(&resolved, source_asset) {
                return target.to_string_lossy().into_owned();
            }
            relative_link_target(vault_root, &entry.path, destination_asset)
                .unwrap_or_else(|| target.to_string_lossy().into_owned())
        });
        if rewritten != content && !base.utf8 {
            unrewritable.push(non_utf8_note(&entry.relative_path));
        } else if rewritten != content {
            rewrites.push(TextRewrite {
                path: entry.path,
                original_hash: base.original_hash,
                content: rewritten,
            });
        }
    }
    rewrites
}

/// `content` with each file reference in its prose replaced by what
/// `transform_target` answers for it, which is the path as given to leave the
/// reference alone.
///
/// A path from the Vault root keeps its leading `/`. A Markdown destination is
/// offered as written and then percent-decoded, and a new one is written
/// encoded, since a plain space or parenthesis in it would end the link.
pub(super) fn transform_asset_references<F>(content: &str, transform_target: F) -> String
where
    F: Fn(&Path) -> String,
{
    let mut out = String::with_capacity(content.len());
    let mut fenced_marker: Option<(u8, usize)> = None;
    for line in content.split_inclusive('\n') {
        let (line_body, line_ending) = line
            .strip_suffix('\n')
            .map(|body| (body, "\n"))
            .unwrap_or((line, ""));
        let trimmed = line_body.trim_start();
        if let Some((marker, min_len)) = fenced_marker {
            if let Some((close_marker, close_len)) = parse_fence_marker(trimmed)
                && close_marker == marker
                && close_len >= min_len
            {
                fenced_marker = None;
            }
            out.push_str(line_body);
            out.push_str(line_ending);
            continue;
        }
        if let Some(marker) = parse_fence_marker(trimmed) {
            fenced_marker = Some(marker);
            out.push_str(line_body);
            out.push_str(line_ending);
            continue;
        }
        out.push_str(&transform_asset_references_in_line(
            line_body,
            &transform_target,
        ));
        out.push_str(line_ending);
    }
    out
}

fn transform_asset_references_in_line<F>(line: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    transform_non_inline_code_segments(line, |plain| {
        transform_asset_references_in_plain_line(plain, transform_target)
    })
}

fn transform_asset_references_in_plain_line<F>(line: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    let markdown_rewritten = transform_markdown_asset_references_in_line(line, transform_target);
    transform_wiki_asset_references_in_line(&markdown_rewritten, transform_target)
}

fn transform_non_inline_code_segments<F>(line: &str, transform_plain: F) -> String
where
    F: Fn(&str) -> String,
{
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut plain = String::new();
    let mut idx = 0usize;
    let mut inline_marker_len = 0usize;
    while idx < chars.len() {
        if chars[idx] == '`' {
            if inline_marker_len == 0 && !plain.is_empty() {
                out.push_str(&transform_plain(&plain));
                plain.clear();
            }
            let mut marker_len = 1usize;
            while idx + marker_len < chars.len() && chars[idx + marker_len] == '`' {
                marker_len += 1;
            }
            for _ in 0..marker_len {
                out.push('`');
            }
            if inline_marker_len == 0 {
                inline_marker_len = marker_len;
            } else if marker_len == inline_marker_len {
                inline_marker_len = 0;
            }
            idx += marker_len;
            continue;
        }
        if inline_marker_len == 0 {
            plain.push(chars[idx]);
        } else {
            out.push(chars[idx]);
        }
        idx += 1;
    }
    if !plain.is_empty() {
        out.push_str(&transform_plain(&plain));
    }
    out
}

fn transform_markdown_asset_references_in_line<F>(line: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        out.push_str(&rest[..start + 2]);
        rest = &rest[start + 2..];
        let Some(end) = rest.find(')') else {
            out.push_str(rest);
            return out;
        };
        let body = &rest[..end];
        out.push_str(&transform_markdown_asset_body(body, transform_target));
        out.push(')');
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn transform_markdown_asset_body<F>(body: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    let leading = body.len() - body.trim_start().len();
    let trimmed_start = &body[leading..];
    let target_len = trimmed_start
        .find(char::is_whitespace)
        .unwrap_or(trimmed_start.len());
    let target = &trimmed_start[..target_len];
    let decoded = percent_decode(target);
    let new_target = changed_target(target, transform_target)
        .or_else(|| changed_target(&decoded, transform_target));
    let Some(new_target) = new_target else {
        return body.to_string();
    };
    format!(
        "{}{}{}",
        &body[..leading],
        encode_link_path(&new_target, false),
        &trimmed_start[target_len..]
    )
}

/// What `transform_target` makes of the file reference `target`, or `None`
/// when `target` names no file or stays as it is.
fn changed_target<F>(target: &str, transform_target: &F) -> Option<String>
where
    F: Fn(&Path) -> String,
{
    let asset = match target.trim().strip_prefix('/') {
        Some(from_root) => Path::new("/").join(asset_path_from_target(from_root)?),
        None => asset_path_from_target(target)?,
    };
    Some(transform_target(&asset)).filter(|new_target| asset != Path::new(new_target))
}

fn transform_wiki_asset_references_in_line<F>(line: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start + 2]);
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            out.push_str(rest);
            return out;
        };
        let body = &rest[..end];
        out.push_str(&transform_wiki_asset_body(body, transform_target));
        out.push_str("]]");
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

fn transform_wiki_asset_body<F>(body: &str, transform_target: &F) -> String
where
    F: Fn(&Path) -> String,
{
    let (target, suffix) = split_wikilink_asset_body(body);
    match changed_target(target, transform_target) {
        Some(new_target) => format!("{new_target}{suffix}"),
        // Nothing changes, so the author's spacing around it survives, as in
        // a note link (#626): `[[ Plan v1.2 ]]` looks like a file from here.
        None => body.to_string(),
    }
}

fn visit_markdown_targets(line: &str, visit: &mut impl FnMut(&str)) {
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find(')') else {
            break;
        };
        visit(rest[..end].split_whitespace().next().unwrap_or("").trim());
        rest = &rest[end + 1..];
    }
}

/// The `[text](<path with spaces>)` form CommonMark allows, which
/// [`visit_markdown_targets`] cuts at the first space.
fn visit_angle_markdown_targets(line: &str, visit: &mut impl FnMut(&str)) {
    let mut rest = line;
    while let Some(start) = rest.find("](<") {
        rest = &rest[start + 3..];
        let Some(end) = rest.find('>') else {
            break;
        };
        visit(&rest[..end]);
        rest = &rest[end + 1..];
    }
}

fn visit_wiki_targets(line: &str, visit: &mut impl FnMut(&str)) {
    let mut rest = line;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            break;
        };
        let (target, _) = split_wikilink_asset_body(&rest[..end]);
        visit(target);
        rest = &rest[end + 2..];
    }
}

fn asset_path_from_target(target: &str) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty()
        || target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with('#')
        || Path::new(target).is_absolute()
    {
        return None;
    }
    let path = Path::new(target);
    if path.components().any(|component| {
        !matches!(
            component,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    }) {
        return None;
    }
    // Any file that is not Markdown counts (#247). A Vault is a plain folder
    // the operator also edits in Obsidian, so it routinely holds video, audio,
    // data and archives; while this list named nine image-ish types, every
    // other file was invisible to the note-move planner and to
    // `list_note_attachments`, which is how a video got left behind with a
    // dead reference and nothing reported it.
    //
    // An extension is still required. It is what separates a file reference
    // from a wikilink to a note, and every caller then checks the file exists
    // before planning anything, which is what keeps a note titled
    // `Q3 2026 v1.2` - apparent extension `2` - out of the asset plan.
    path.extension()?;
    if is_markdown_path(path) {
        return None;
    }
    Some(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// #225: `..` in a reference is the planner's problem, not the filesystem's.
    /// The move primitives walk a path one plain name at a time and reject any
    /// other component, so a plan carrying `..` is a plan that cannot execute.
    #[test]
    fn planned_asset_moves_never_carry_a_parent_component() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        fs::create_dir_all(root.join("_system")).unwrap();
        fs::write(root.join("_system/shared.png"), "img").unwrap();
        fs::create_dir_all(root.join("folder-x/media")).unwrap();
        fs::write(root.join("folder-x/media/own.png"), "img").unwrap();
        fs::write(
            root.join("folder-x/Note.md"),
            "![](../_system/shared.png)\n![](./media/own.png)\n",
        )
        .unwrap();

        let index = VaultIndex::build(root).expect("index");
        let entry = index
            .ordered_entries()
            .into_iter()
            .find(|e| e.slug == "note")
            .expect("note entry");

        let (moves, rewrites) = asset_move_plan(
            root,
            &index,
            &entry,
            // A different depth, so the reference to the asset left behind
            // genuinely has to change: a same-depth move would recompute the
            // identical `../_system/shared.png` and prove nothing.
            &root.join("deeper/nest/Note.md"),
            false,
            &[],
            &mut Vec::new(),
        )
        .expect("plan must succeed");

        assert_eq!(
            moves.len(),
            1,
            "only the asset inside the note's own folder travels"
        );
        for asset_move in &moves {
            for path in [&asset_move.source, &asset_move.destination] {
                assert!(
                    !path
                        .components()
                        .any(|component| component == Component::ParentDir),
                    "planned path must be free of '..': {}",
                    path.display()
                );
            }
        }
        assert!(
            rewrites
                .iter()
                .any(|rewrite| rewrite.path == root.join("deeper/nest/Note.md")),
            "the moving note's own reference to the asset left behind must be rewritten"
        );
    }

    #[test]
    fn trashing_an_asset_whose_name_already_exists_in_trash_picks_a_unique_name() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path();

        // A note referencing an attachment, and the attachment itself.
        fs::write(
            root.join("Note.md"),
            "# Note\n![img](Attachments/foo.png)\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("Attachments")).unwrap();
        fs::write(root.join("Attachments/foo.png"), "img").unwrap();

        // A previous delete already trashed an asset of the same relative path.
        fs::create_dir_all(root.join(".hatchdoor-trash/Attachments")).unwrap();
        fs::write(root.join(".hatchdoor-trash/Attachments/foo.png"), "older").unwrap();

        let index = VaultIndex::build(root).expect("index");
        let entry = index
            .ordered_entries()
            .into_iter()
            .find(|e| e.slug == "note")
            .expect("note entry");
        let trash_note = root.join(".hatchdoor-trash/Note.md");

        // Deleting to trash must not fail just because the asset name already
        // exists in trash; it should relocate to a unique name instead.
        let (moves, _rewrites) = asset_move_plan(
            root,
            &index,
            &entry,
            &trash_note,
            true,
            &[],
            &mut Vec::new(),
        )
        .expect("plan must succeed");
        assert_eq!(moves.len(), 1);
        assert_eq!(
            moves[0].destination,
            root.join(".hatchdoor-trash/Attachments/foo-2.png"),
            "colliding trashed asset should get a unique suffix"
        );
    }
}
