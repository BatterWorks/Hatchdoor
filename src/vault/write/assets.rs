use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use crate::cache::parse::{content_hash, for_non_code_line, parse_fence_marker};
use crate::vault::markdown_links::{
    LinkDestination, decode_destination, definition_destination, encode_link_path,
    inline_destination, note_dir, percent_decode,
};
use crate::vault::paths::split_wikilink_asset_body;
use crate::vault::types::{NoteEntry, VaultIndex};

use super::asset_reach::AssetReach;
use super::fs_ops::{bounded_vault_path, read_existing_note};
use super::paths::{
    ensure_existing_path_inside_root, is_markdown_path, is_trashed_path,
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
    let mut named = Vec::new();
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
        named.push(source_relative);
    }
    // Every other form the app shows a file in only adds to those (#905).
    named.extend(
        AssetReach::new(vault_root, index, &[])
            .files_named_in(&content, note_dir(&moved_entry.relative_path)),
    );

    // A root note's own folder is the whole Vault, so the folder rule alone
    // would send every asset it references along with it, including ones
    // other notes still embed (#701). For a root note only, an asset another
    // note uses stays where it is.
    let used_elsewhere = own_folder_prefix.is_empty().then(|| {
        AssetsUsedElsewhere::collect(vault_root, index, &moved_entry.slug, baseline_rewrites)
    });

    let mut moves: Vec<AssetMove> = Vec::new();
    for source_relative in named {
        let source_asset = vault_root.join(&source_relative);
        // One file is one move, however many ways the note spells it (#873).
        if moves.iter().any(|asset| asset.source == source_asset) {
            continue;
        }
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
        // reference follows it from the destination instead. Scattering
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
            source: source_asset,
            destination: destination_asset,
        });
    }

    let reach = AssetReach::new(vault_root, index, &moves);
    let mut rewrites = Vec::new();
    if !moves.is_empty() {
        rewrites = asset_reference_rewrite_plan(
            &reach,
            index,
            |entry| entry.slug == moved_entry.slug,
            baseline_rewrites,
            unrewritable,
        );
    }
    // The moving note's own references are read from the folder it leaves and
    // have to work from the one it goes to. The rewrite is keyed to the note's
    // destination path: by the time rewrites are applied, the note itself has
    // already moved there. The backlink planner keys the note's own self-link
    // rewrite to that same path (#254), and the merge keeps only the last
    // entry per path, so this composes onto whatever is already planned for
    // the note instead of appending a rewrite that would discard it.
    let base = planned_base(destination_note, baseline_rewrites).unwrap_or_else(|| RewriteBase {
        // No plan yet for the note: its body is the one already read
        // above, from the source path the move will carry to
        // `destination_note` untouched, so that read is also the on-disk
        // original this rewrite must commit against.
        original_hash: content_hash(&content),
        content: content.clone(),
        utf8: true,
    });
    let rewritten = reach.follow(
        &base.content,
        note_dir(&moved_entry.relative_path),
        &vault_relative_dir(vault_root, destination_dir).unwrap_or_default(),
    );
    if rewritten != base.content {
        rewrites.push(TextRewrite {
            path: destination_note.to_path_buf(),
            original_hash: base.original_hash,
            content: rewritten,
        });
    }
    Ok((moves, rewrites))
}

/// The path, from the note's own folder, that every plainly written link or
/// embed in a note's prose names. A Markdown destination counts as written and
/// percent-decoded.
///
/// It reads fewer forms than the app shows: no path from the Vault root, name
/// alone, `<...>`, link definition or suffix such as `#page=3`. The travel plan
/// adds those from [`AssetReach::files_named_in`].
fn referenced_assets(content: &str) -> Vec<PathBuf> {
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
/// an unresolved form errs towards leaving an asset where it is. Every reading
/// [`visit_asset_references`] offers counts, for the same reason.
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
            visit_asset_references(&base.content, |reference| {
                let target = reference.target;
                used.record(vault_root, index, note_dir, &note_dir_relative, target);
                false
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

/// Every rewrite the moves in `reach` ask of the notes that stay where they
/// are, leaving out those `skip` names.
///
/// A note that cannot be read is skipped. A note that is not valid UTF-8 is
/// skipped when nothing in it would change and added to `unrewritable` when
/// something would, for the caller to refuse the operation (#360).
pub(super) fn asset_reference_rewrite_plan(
    reach: &AssetReach<'_>,
    index: &VaultIndex,
    skip: impl Fn(&NoteEntry) -> bool,
    baseline_rewrites: &[TextRewrite],
    unrewritable: &mut Vec<UnrewritableNote>,
) -> Vec<TextRewrite> {
    let mut rewrites = Vec::new();
    for entry in index.ordered_entries() {
        if skip(&entry) {
            continue;
        }
        let Some(base) = rewrite_base_or_read(&entry.path, baseline_rewrites) else {
            continue;
        };
        let folder = note_dir(&entry.relative_path);
        let rewritten = reach.follow(&base.content, folder, folder);
        if rewritten == base.content {
            continue;
        }
        if base.utf8 {
            rewrites.push(TextRewrite {
                path: entry.path,
                original_hash: base.original_hash,
                content: rewritten,
            });
        } else {
            unrewritable.push(non_utf8_note(&entry.relative_path));
        }
    }
    rewrites
}

/// One reading of a file reference in a note's prose.
pub(super) struct FileReference<'a> {
    /// The path it names in this reading, with any leading `/`.
    pub(super) target: &'a str,
    pub(super) syntax: ReferenceSyntax,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReferenceSyntax {
    /// `[[file.pdf]]`.
    Wikilink,
    /// `![[file.png]]`.
    Embed,
    /// `![](file.png)`.
    MarkdownImage,
    /// `[text](file.pdf)`.
    MarkdownLink,
    /// `[label]: file.png`.
    Definition,
}

/// What to write in place of a file reference.
pub(super) enum NewReference {
    /// The reference as it is, byte for byte.
    Keep,
    /// The same kind of link, to this path. It stays byte for byte when the
    /// path is the target it already has.
    Path(String),
    /// A Markdown link to this path, whatever kind it was: a wikilink becomes
    /// one, with its alias, or else its target, for the text.
    Markdown(String),
}

/// `content` with each file reference in its prose replaced by what
/// `new_target` answers for it, `None` being a file it does not know.
///
/// A reference is offered in one reading after another until one is known:
/// without what follows the file name, such as `#page=3`, which is kept, and
/// then whole, for a file with a `#` in its name. A Markdown one is offered
/// decoded, as the app reads it, before it is offered as written. A new
/// Markdown path is written encoded, since a plain space or parenthesis would
/// end the link.
pub(super) fn transform_asset_references(
    content: &str,
    new_target: impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> String {
    let mut out = String::with_capacity(content.len());
    let mut fenced_marker: Option<(u8, usize)> = None;
    for line in content.split_inclusive('\n') {
        let line_body = line.strip_suffix('\n').unwrap_or(line);
        let line_body = line_body.strip_suffix('\r').unwrap_or(line_body);
        let line_ending = &line[line_body.len()..];
        let trimmed = line_body.trim_start();
        if let Some((marker, min_len)) = fenced_marker {
            if let Some((close_marker, close_len)) = parse_fence_marker(trimmed)
                && close_marker == marker
                && close_len >= min_len
            {
                fenced_marker = None;
            }
            out.push_str(line);
            continue;
        }
        if let Some(marker) = opens_a_fence(trimmed) {
            fenced_marker = Some(marker);
            out.push_str(line);
            continue;
        }
        let (marks, inner) = line_body.split_at(after_container_marks(line_body));
        let definition = definition_destination(inner)
            .and_then(|destination| with_new_destination(inner, &destination, &new_target))
            .map(|definition| format!("{marks}{definition}"));
        out.push_str(&definition.unwrap_or_else(|| {
            transform_non_inline_code_segments(line_body, |before, plain| {
                let markdown_rewritten = transform_markdown_references(before, plain, &new_target);
                transform_wiki_references(&markdown_rewritten, &new_target)
            })
        }));
        out.push_str(line_ending);
    }
    out
}

/// Show `visit` each file reference in the prose of `content`, in the readings
/// [`transform_asset_references`] offers, until it answers `true` for one: that
/// is the reading the reference has.
pub(super) fn visit_asset_references(content: &str, visit: impl FnMut(&FileReference<'_>) -> bool) {
    let visit = RefCell::new(visit);
    transform_asset_references(content, |reference| {
        (visit.borrow_mut())(reference).then_some(NewReference::Keep)
    });
}

/// The marker and length of the code fence `trimmed_line` opens. One that holds
/// a backtick after its backticks is inline code instead.
fn opens_a_fence(trimmed_line: &str) -> Option<(u8, usize)> {
    parse_fence_marker(trimmed_line)
        .filter(|&(marker, len)| marker != b'`' || !trimmed_line[len..].contains('`'))
}

/// Where the content of `line` begins, past the marks of the quotes, callouts
/// and list items it sits in. `findMarkdownFilePaths` in the web app's
/// `markdownLinks.ts` reads the same ones.
fn after_container_marks(line: &str) -> usize {
    let mut rest = line;
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let bullet = match digits {
            0 => rest.strip_prefix(['-', '*', '+']),
            1..=9 => rest[digits..].strip_prefix(['.', ')']),
            _ => None,
        };
        let inner = rest
            .strip_prefix(|c: char| c == '>' || c.is_whitespace())
            .or_else(|| bullet?.strip_prefix(char::is_whitespace));
        match inner {
            Some(inner) => rest = inner,
            None => return line.len() - rest.len(),
        }
    }
}

/// `line` with `transform_plain` applied to what is not inline code. It is
/// given what comes before each such part too. A run of backticks nothing on
/// the line closes is text, as the app shows it.
fn transform_non_inline_code_segments(
    line: &str,
    transform_plain: impl Fn(&str, &str) -> String,
) -> String {
    let mut out = String::with_capacity(line.len());
    let mut plain_start = 0usize;
    let mut idx = 0usize;
    while let Some(start) = line[idx..].find('`').map(|found| idx + found) {
        let backslashes = line[..start].bytes().rev().take_while(|&b| b == b'\\');
        if backslashes.count() % 2 == 1 {
            idx = start + 1;
            continue;
        }
        let run = backtick_run(&line[start..]);
        let Some(end) = closing_run_end(line, start + run, run) else {
            idx = start + run;
            continue;
        };
        out.push_str(&transform_plain(
            &line[..plain_start],
            &line[plain_start..start],
        ));
        out.push_str(&line[start..end]);
        plain_start = end;
        idx = end;
    }
    out.push_str(&transform_plain(&line[..plain_start], &line[plain_start..]));
    out
}

fn backtick_run(text: &str) -> usize {
    text.bytes().take_while(|&byte| byte == b'`').count()
}

/// Just past the next run of exactly `run` backticks from `from` on.
fn closing_run_end(line: &str, from: usize, run: usize) -> Option<usize> {
    let mut idx = from;
    while let Some(start) = line[idx..].find('`').map(|found| idx + found) {
        let found = backtick_run(&line[start..]);
        idx = start + found;
        if found == run {
            return Some(idx);
        }
    }
    None
}

/// `line` is one stretch of prose, and `before` the rest of the line up to it.
fn transform_markdown_references(
    before: &str,
    line: &str,
    new_target: &impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> String {
    let mut out = String::with_capacity(line.len());
    let mut done = 0usize;
    let mut from = 0usize;
    while let Some(start) = line[from..].find("](").map(|found| from + found + 2) {
        from = start;
        let Some(LinkDestination { span, angle }) = inline_destination(line, start) else {
            continue;
        };
        from = span.end;
        let syntax = if closes_image_text(before, &line[..start - 2]) {
            ReferenceSyntax::MarkdownImage
        } else {
            ReferenceSyntax::MarkdownLink
        };
        if let Some(path) = new_destination(&line[span.clone()], angle, syntax, new_target) {
            out.push_str(&line[done..span.start]);
            out.push_str(&path);
            done = span.end;
        }
    }
    out.push_str(&line[done..]);
    out
}

/// Whether the `]` just past `before` and `text` ends the text of an image,
/// `![text]`. Text that begins on an earlier line counts as a link's.
fn closes_image_text(before: &str, text: &str) -> bool {
    let mut bytes = text.bytes().rev().chain(before.bytes().rev());
    let mut depth = 1usize;
    while let Some(byte) = bytes.next() {
        match byte {
            b']' => depth += 1,
            b'[' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return bytes.next() == Some(b'!');
        }
    }
    false
}

/// `line`, a link definition, with the path at `destination` replaced, or
/// `None` when it stays.
fn with_new_destination(
    line: &str,
    destination: &LinkDestination,
    new_target: &impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> Option<String> {
    let LinkDestination { span, angle } = destination;
    let path = new_destination(
        &line[span.clone()],
        *angle,
        ReferenceSyntax::Definition,
        new_target,
    )?;
    Some(format!(
        "{}{path}{}",
        &line[..span.start],
        &line[span.end..]
    ))
}

/// What to write in place of the Markdown destination `raw`, suffix included.
fn new_destination(
    raw: &str,
    angle: bool,
    syntax: ReferenceSyntax,
    new_target: &impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> Option<String> {
    let (NewReference::Path(path) | NewReference::Markdown(path), suffix) =
        changed_target(raw, syntax, new_target)?
    else {
        return None;
    };
    Some(format!("{}{suffix}", encode_link_path(&path, angle)))
}

/// What `new_target` makes of the reference `raw`, and the suffix of `raw` to
/// keep behind it, or `None` when it names no file or stays as it is.
fn changed_target<'a>(
    raw: &'a str,
    syntax: ReferenceSyntax,
    new_target: &impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> Option<(NewReference, &'a str)> {
    let raw = raw.trim();
    let (path, suffix) = raw.split_at(raw.find(['?', '#']).unwrap_or(raw.len()));
    let whole = (!suffix.is_empty()).then_some((raw, ""));
    for (written, suffix) in std::iter::once((path, suffix)).chain(whole) {
        let decoded = matches!(
            syntax,
            ReferenceSyntax::MarkdownImage
                | ReferenceSyntax::MarkdownLink
                | ReferenceSyntax::Definition
        )
        .then(|| decode_destination(written));
        for target in decoded.as_deref().into_iter().chain([written]) {
            if names_a_file(target)
                && let Some(new_target) = new_target(&FileReference { target, syntax })
            {
                let stays = match &new_target {
                    NewReference::Keep => true,
                    NewReference::Path(path) => path == target,
                    NewReference::Markdown(_) => false,
                };
                return (!stays).then_some((new_target, suffix));
            }
        }
    }
    None
}

/// Whether `target` reads as a file in the Vault: a path from the note's
/// folder or, with one leading `/`, from the Vault root.
fn names_a_file(target: &str) -> bool {
    asset_path_from_target(target.strip_prefix('/').unwrap_or(target)).is_some()
}

fn transform_wiki_references(
    line: &str,
    new_target: &impl Fn(&FileReference<'_>) -> Option<NewReference>,
) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("[[") {
        let syntax = if rest[..start].ends_with('!') {
            ReferenceSyntax::Embed
        } else {
            ReferenceSyntax::Wikilink
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            out.push_str("[[");
            break;
        };
        let body = &rest[..end];
        let (target, after_target) = split_wikilink_asset_body(body);
        match changed_target(target, syntax, new_target) {
            Some((NewReference::Path(path), suffix)) => {
                out.push_str(&format!("[[{path}{suffix}{after_target}]]"));
            }
            // An embed's `!` is already out, so it comes out as an image.
            Some((NewReference::Markdown(path), suffix)) => {
                let text = alias_from_suffix(after_target).unwrap_or(target);
                out.push_str(&format!(
                    "[{}]({}{})",
                    escape_markdown_label(text),
                    encode_link_path(&path, false),
                    encode_link_suffix(suffix),
                ));
            }
            // Nothing changes, so the author's spacing around it survives, as
            // in a note link (#626): `[[ Plan v1.2 ]]` looks like a file from
            // here.
            Some((NewReference::Keep, _)) | None => out.push_str(&format!("[[{body}]]")),
        }
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

/// The display text a wikilink suffix carries, if it carries one.
///
/// `suffix` is what [`split_wikilink_asset_body`] returns after the target:
/// the alias pipe and everything past it, with the backslash that escapes the
/// pipe inside a table cell still attached (#252).
fn alias_from_suffix(suffix: &str) -> Option<&str> {
    suffix
        .strip_prefix('\\')
        .unwrap_or(suffix)
        .strip_prefix('|')
        .map(str::trim)
        .filter(|label| !label.is_empty())
}

fn escape_markdown_label(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(
            ch,
            '\\' | '`'
                | '*'
                | '_'
                | '['
                | ']'
                | '{'
                | '}'
                | '('
                | ')'
                | '#'
                | '+'
                | '.'
                | '!'
                | '|'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// A wikilink's `#page=3` as the end of a Markdown destination, which a space
/// or a parenthesis would close.
fn encode_link_suffix(suffix: &str) -> String {
    let (mark, rest) = suffix.split_at(suffix.len().min(1));
    format!("{mark}{}", encode_link_path(rest, false))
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
