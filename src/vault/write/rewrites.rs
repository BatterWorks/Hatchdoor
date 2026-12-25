use std::path::Path;

use crate::cache::parse::content_hash;
use crate::cache::prose::content_lines;
use crate::vault::markdown_links::{
    DefinedLabels, NoteLinkEdit, NotePaths, encode_link_path, encode_property_link_path, note_dir,
    relative_note_path, rewrite_note_links,
};
use crate::vault::paths::{
    LinkForm, normalize_link_target, normalize_title, note_slug_base, split_wikilink,
    split_wikilink_asset_body, split_wikilink_note_body,
};
use crate::vault::types::{NoteEntry, VaultIndex};

use super::types::{TextRewrite, UnrewritableNote, WriteError};

/// A note's text as the index reads it: lossily when the file is not valid
/// UTF-8, in which case `utf8` is false.
pub(super) struct NoteText {
    pub(super) content: String,
    pub(super) utf8: bool,
}

/// Read a note the way the index does, or `None` when it cannot be read at
/// all.
///
/// A Vault-wide planner skips a note it cannot open, such as a dangling `.md`
/// symlink, because `build_link_graph` skips the same file: it holds no link
/// the index knows about, so there is nothing to plan for it (#360). The same
/// goes for a note over `MAX_NOTE_BYTES` or one that became a FIFO, which the
/// link graph's bounded read skips too, so a rename never reads a huge note
/// whole or waits on a pipe (#670).
///
/// A note that is not valid UTF-8 is read lossily, so the planner can still
/// tell whether it holds anything the operation would change.
pub(super) fn read_note_for_rewrite(path: &Path) -> Option<NoteText> {
    let bytes = crate::vault::read_bounded(path, crate::vault::MAX_NOTE_BYTES).ok()?;
    Some(match String::from_utf8(bytes) {
        Ok(content) => NoteText {
            content,
            utf8: true,
        },
        Err(error) => NoteText {
            content: String::from_utf8_lossy(error.as_bytes()).into_owned(),
            utf8: false,
        },
    })
}

/// Why a note that is not valid UTF-8 cannot take a planned rewrite: writing
/// it back would replace every byte that is not text.
pub(super) fn non_utf8_note(relative_path: &str) -> UnrewritableNote {
    UnrewritableNote {
        relative_path: relative_path.to_string(),
        reason: "the note is not valid UTF-8 text".to_string(),
    }
}

/// Refuse the whole operation when any planner found a note it could not
/// rewrite, naming each one once, in path order. Called before anything is
/// written, folders included.
pub(super) fn refuse_unrewritable(mut notes: Vec<UnrewritableNote>) -> Result<(), WriteError> {
    if notes.is_empty() {
        return Ok(());
    }
    notes.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    notes.dedup_by(|left, right| left.relative_path == right.relative_path);
    Err(WriteError::LinkRewriteUnsupported(notes))
}

/// Where a note is going, in the two forms a rewrite needs: the link target
/// other notes will point at, and the filesystem path its own body will be
/// read back from. They are one fact, so they travel together and a plan
/// cannot carry one without the other.
#[derive(Clone, Copy)]
pub(super) struct MovedTo<'a> {
    /// The moved note's new vault-relative path, without the `.md` extension.
    pub(super) new_target: &'a str,
    /// Where the note's body will be by the time rewrites are applied.
    pub(super) destination: &'a Path,
}

/// Retarget every backlink to the moved note, keeping the form its author wrote.
///
/// A link written without a folder path stays bare and picks up the new title,
/// whether it named the note by title, by a title whose punctuation drifted
/// from the filename, or by slug (#256). A path-qualified link gets the new
/// full path. The bare form is only safe while the new title names exactly one note, so a
/// title another note already carries falls back to the full path: a link
/// that resolved before the move must still resolve after it (#235).
///
/// The moved note holds links to itself like any other note, and its
/// self-links follow the same rules (#254). Its rewrite is keyed to
/// [`MovedTo::destination`] rather than the note's own path, because the note
/// is moved before any rewrite is applied and one aimed at the old path could
/// not land. A delete never comes here: it leaves links as written (ADR-11).
///
/// Markdown note links (ADR-28) are rewritten in the same pass, so a file
/// holding both forms gets one rewrite: see [`retarget_markdown_link`] for
/// how a path keeps its form. A wikilink becomes one when no wikilink reaches
/// the note's new path (#982): see [`retarget_wikilink`].
///
/// A note that cannot be read is skipped, and a note that is not valid UTF-8
/// is planned over its lossy text: it is skipped when nothing in it would
/// change and added to `unrewritable` when something would (#360). The caller
/// refuses the operation with [`refuse_unrewritable`] once every planner has
/// run.
pub(super) fn backlink_rewrite_plan(
    index: &VaultIndex,
    moved_slug: &str,
    moved_to: MovedTo<'_>,
    unrewritable: &mut Vec<UnrewritableNote>,
) -> Vec<TextRewrite> {
    let new_target = moved_to.new_target;
    let entries = index.ordered_entries();
    let bare_new_target = unambiguous_bare_title(&entries, moved_slug, new_target);
    // How every path resolves once the note has moved, which is what a
    // retargeted Markdown link has to resolve under.
    let moved_from = index
        .find_by_slug(moved_slug)
        .map(|entry| entry.relative_path.as_str())
        .unwrap_or_default();
    let paths_after = index
        .note_paths
        .relocated(moved_slug, moved_from, new_target);
    // The same question for wikilinks: which note each one reaches once the
    // note has moved. Nearest-folder ties mean a move can change that for
    // links that never named the moved note (#626).
    let titles_after = index.relocated(moved_slug, new_target);
    let mut rewrites = Vec::new();
    for entry in entries {
        let source_moves = entry.slug == moved_slug;
        let rewrite_path = if source_moves {
            moved_to.destination.to_path_buf()
        } else {
            entry.path.clone()
        };
        let Some(note) = read_note_for_rewrite(&entry.path) else {
            continue;
        };
        let content = note.content;
        let folder_before = note_dir(&entry.relative_path);
        let folder_after = if source_moves {
            note_dir(new_target)
        } else {
            folder_before
        };
        // Markdown links first: a wikilink that becomes one below is written
        // for the Vault as the move leaves it, and must not be read again
        // against the Vault as it was.
        let rewritten = rewrite_note_links(&content, |link| {
            let Some((slug, form)) = index.note_paths.resolve(&link.path, folder_before) else {
                return NoteLinkEdit::Keep;
            };
            let target_moves = slug == moved_slug;
            if !target_moves && !source_moves {
                return NoteLinkEdit::Keep;
            }
            // The extension travels as the target's file spells it, so a
            // link to `Deep.MD` keeps naming `Deep.MD` (#740).
            let (target_after, extension) = if target_moves {
                (new_target, note_extension(moved_to.destination))
            } else {
                match index.find_by_slug(slug) {
                    Some(target) => (target.relative_path.as_str(), note_extension(&target.path)),
                    None => return NoteLinkEdit::Keep,
                }
            };
            retarget_markdown_link(
                &paths_after,
                &link.path,
                form,
                folder_after,
                slug,
                target_after,
                extension,
            )
        });
        let after = AfterMove {
            titles: &titles_after,
            paths: &paths_after,
            folder: folder_after,
        };
        let rewritten = transform_wikilinks(&rewritten, |link| {
            // Only a link that resolves, the way the link graph resolves it
            // from this note's folder, to exactly one note changes. One that
            // ties with a namesake was never clearly any note's, and is left
            // for whichever note it reaches afterwards (#626).
            let reached = match index.resolve_wikilink_match(link.target, folder_before) {
                Some(found) if found.unique => found.entry,
                _ => return NewWikilink::Keep,
            };
            if reached.slug != moved_slug {
                // A link to another note stays as written while it still
                // reaches that note after the move, and is pinned to its
                // full path when the move would hand it to a namesake.
                if after.wikilink_reaches(link.target, &reached.slug) {
                    return NewWikilink::Keep;
                }
                let note = NoteAfter {
                    slug: &reached.slug,
                    path: &reached.relative_path,
                    extension: note_extension(&reached.path),
                };
                return retarget_wikilink(&after, link, &note, None);
            }
            // The target resolved to the moved note through any lookup pass,
            // title or slug, so its folder path is all that decides its form.
            let bare = bare_new_target
                .as_deref()
                .filter(|_| is_bare_target(link.target));
            let note = NoteAfter {
                slug: moved_slug,
                path: new_target,
                extension: note_extension(moved_to.destination),
            };
            retarget_wikilink(&after, link, &note, bare)
        });
        if rewritten != content && !note.utf8 {
            unrewritable.push(non_utf8_note(&entry.relative_path));
        } else if rewritten != content {
            rewrites.push(TextRewrite {
                path: rewrite_path,
                // The hash of what is on disk now, for the note this rewrite
                // lands on. For the moved note's own self-link rewrite that
                // path is the destination, which the move puts these exact
                // bytes at before any rewrite is applied.
                original_hash: content_hash(&content),
                content: rewritten,
            });
        }
    }
    rewrites
}

/// The path a Markdown note link should carry once a move has happened.
///
/// A path that still reaches the note from where the linking note will be is
/// kept exactly as written, so a rename leaves `./Other.md` or a
/// differently-cased path alone. Otherwise the author's form wins wherever it
/// still reaches the same note: a bare
/// filename stays bare, a `/`-anchored path stays anchored, a path written from
/// the Vault root stays so, and a note-relative path is recomputed from the
/// linking note's folder. Each candidate is checked against `paths_after`, the
/// index as it will be after the move, so a form that would now land on a
/// namesake falls back to the note-relative path and then the anchored one.
/// Every rewritten path ends in `extension`, the target file's own, in its
/// own case (#740).
fn retarget_markdown_link(
    paths_after: &NotePaths,
    written: &str,
    form: LinkForm,
    folder_after: &str,
    target_slug: &str,
    target_after: &str,
    extension: &str,
) -> NoteLinkEdit {
    if paths_after
        .resolve(written, folder_after)
        .is_some_and(|(slug, _)| slug == target_slug)
    {
        return NoteLinkEdit::Keep;
    }
    let note = NoteAfter {
        slug: target_slug,
        path: target_after,
        extension,
    };
    let form = if written.contains(['/', '\\']) {
        // A path that names a folder never resolves by name alone.
        form
    } else {
        LinkForm::ByName
    };
    NoteLinkEdit::Retarget(
        markdown_path(paths_after, form, folder_after, &note)
            .unwrap_or_else(|| format!("/{target_after}.{extension}")),
    )
}

/// A note as the operation leaves it.
struct NoteAfter<'a> {
    slug: &'a str,
    /// Its Vault-relative path, without the extension.
    path: &'a str,
    /// Its file's extension, in its own case (#740).
    extension: &'a str,
}

/// The path a Markdown link in a note under `folder` needs to reach `note`: in
/// `form` where that works, and otherwise from the linking note and then from
/// the Vault root. `None` when no path reaches it.
fn markdown_path(
    paths_after: &NotePaths,
    form: LinkForm,
    folder: &str,
    note: &NoteAfter<'_>,
) -> Option<String> {
    let NoteAfter {
        slug,
        path,
        extension,
    } = note;
    let relative = relative_note_path(folder, path, extension);
    let anchored = format!("/{path}.{extension}");
    let preferred = match form {
        LinkForm::ByName => format!("{}.{extension}", note_name(path)),
        LinkForm::Root => anchored.clone(),
        LinkForm::VaultRelative => format!("{path}.{extension}"),
        LinkForm::NoteRelative => relative.clone(),
    };
    [preferred, relative, anchored]
        .into_iter()
        .find(|candidate| {
            paths_after
                .resolve(candidate, folder)
                .is_some_and(|(reached, _)| reached == *slug)
        })
}

/// A note's name: the last part of its extension-free path.
fn note_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A note file's extension as its name spells it: `MD` for `Deep.MD`. Every
/// note file ends in some case of `.md`, so `md` stands in only for a path
/// that somehow does not, as in the index snapshot's own reading (#675).
fn note_extension(path: &Path) -> &str {
    path.extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| extension.eq_ignore_ascii_case("md"))
        .unwrap_or("md")
}

/// The moved note's new bare title, when no *other* note in the pre-move index
/// already carries it.
///
/// Only the moved note changes name, so the pre-move index answers the
/// post-move question. A bare title holds no `/`, so wikilink resolution reads
/// it by title alone, and a title no other note carries reaches the moved
/// note from any folder.
fn unambiguous_bare_title(
    entries: &[NoteEntry],
    moved_slug: &str,
    new_target: &str,
) -> Option<String> {
    let bare = note_name(new_target);
    let normalized = normalize_title(bare);
    let taken_by_another_note = entries
        .iter()
        .any(|entry| entry.slug != moved_slug && normalize_title(&entry.title) == normalized);
    (!taken_by_another_note).then(|| bare.to_string())
}

/// Whether a wikilink to a note breaks on `c` in its target: the characters that
/// end the target or the link, and what ends the line. A wikilink to a file has
/// rules of its own (`fits_a_wikilink` in `asset_reach.rs`).
fn breaks_a_note_wikilink(c: char) -> bool {
    matches!(c, '#' | '^' | '|' | '[' | ']') || c.is_control()
}

/// The Vault as the operation leaves it, seen from the folder a linking note
/// will be in.
struct AfterMove<'a> {
    titles: &'a VaultIndex,
    paths: &'a NotePaths,
    folder: &'a str,
}

impl AfterMove<'_> {
    /// Whether a wikilink to `target` reaches the note `slug`.
    fn wikilink_reaches(&self, target: &str, slug: &str) -> bool {
        self.titles
            .resolve_wikilink_from(target, self.folder)
            .is_some_and(|found| found.slug == slug)
    }

    /// `note`'s name as a slug, with what a wikilink can hold of its folder
    /// when the slug alone reaches another note. No wikilink holds the name
    /// itself, but resolution's last tier takes its slug.
    fn slug_target(&self, note: &NoteAfter<'_>, place: LinkPlace) -> Option<String> {
        let slug = note_slug_base(note_name(note.path));
        let folder = note_dir(note.path);
        let held = folder.rfind(breaks_a_note_wikilink).map_or(folder, |at| {
            folder[at..].split_once('/').map_or("", |(_, rest)| rest)
        });
        let qualified = (!held.is_empty()).then(|| format!("{held}/{slug}"));
        std::iter::once(slug).chain(qualified).find(|target| {
            self.titles
                .resolve_wikilink_match(target, self.folder)
                .is_some_and(|found| found.unique && found.entry.slug == note.slug)
                && place.holds_wikilink_to(target)
        })
    }
}

/// What makes `link` reach `note` once the move has happened.
///
/// It stays a wikilink wherever one reaches the note: `bare`, when the caller
/// allows the bare title, then the full path, then that path anchored at the
/// Vault root, which a namesake of a root-level note cannot take (#626).
///
/// Otherwise the note has a path no wikilink can carry, such as `C# tips`
/// (#982), and the link becomes a Markdown link. In two places that would cost
/// more than the link, so its target becomes the note's slug there, which only
/// Hatchdoor follows: an embed, which has no Markdown form that draws a note,
/// and a property where a Markdown link breaks the YAML. When the slug reaches
/// another note too, the embed becomes a Markdown link after all and the
/// property stays as written.
fn retarget_wikilink(
    after: &AfterMove<'_>,
    link: &Wikilink<'_>,
    note: &NoteAfter<'_>,
    bare: Option<&str>,
) -> NewWikilink {
    let anchored = format!("/{}", note.path);
    if let Some(target) = [bare, Some(note.path), Some(&anchored)]
        .into_iter()
        .flatten()
        .find(|target| {
            !target.contains(breaks_a_note_wikilink)
                && link.place.holds_wikilink_to(target)
                && after.wikilink_reaches(target, note.slug)
        })
    {
        return NewWikilink::Target(target.to_string());
    }
    if (link.embed || !link.place.takes_markdown())
        && let Some(target) = after.slug_target(note, link.place)
    {
        return NewWikilink::Target(target);
    }
    if !link.place.takes_markdown() {
        return NewWikilink::Keep;
    }
    let form = if is_bare_target(link.target) {
        LinkForm::ByName
    } else if link.target.starts_with('/') {
        LinkForm::Root
    } else {
        LinkForm::VaultRelative
    };
    match markdown_path(after.paths, form, after.folder, note) {
        Some(path) => NewWikilink::Markdown {
            path,
            name: note_name(note.path).to_string(),
        },
        // No path leads to the note, as when another one has the same path in
        // other capitals, so the link at least says which one it meant.
        None if link.place == LinkPlace::Body => NewWikilink::Target(anchored),
        None => NewWikilink::Keep,
    }
}

/// Whether this target names its note without a folder path.
///
/// A title, a title whose punctuation drifted from the filename
/// (`[[11 — Used ...]]` for a file named `11 - Used ...`) and a slug
/// (`[[some-note]]`) all read as bare links, so all of them stay one (#256,
/// reversing the slug half of #235).
fn is_bare_target(target: &str) -> bool {
    !normalize_link_target(target).contains('/')
}

/// One wikilink to a note, as the rewriter meets it.
struct Wikilink<'a> {
    target: &'a str,
    /// `![[...]]`.
    embed: bool,
    place: LinkPlace,
}

/// What to write in place of a wikilink.
enum NewWikilink {
    /// The link as it is, byte for byte.
    Keep,
    /// The same link, to this target.
    Target(String),
    /// A Markdown link to this path, `.md` included, with the wikilink's alias
    /// or else `name` for its text.
    Markdown { path: String, name: String },
}

fn transform_wikilinks(content: &str, new_link: impl Fn(&Wikilink<'_>) -> NewWikilink) -> String {
    let labels = DefinedLabels::of(content);
    let mut out = String::with_capacity(content.len());
    for line in content_lines(content) {
        if line.prose.is_some() {
            transform_wikilinks_in_line(
                line.text,
                line.in_properties,
                &new_link,
                &labels,
                &mut out,
            );
        } else {
            out.push_str(line.text);
        }
        out.push_str(line.ending);
    }
    out
}

fn transform_wikilinks_in_line(
    line: &str,
    in_properties: bool,
    new_link: &impl Fn(&Wikilink<'_>) -> NewWikilink,
    labels: &DefinedLabels<'_>,
    out: &mut String,
) {
    let mut done = 0usize;
    let mut idx = 0usize;
    let mut inline_marker_len = 0usize;
    let mut last_link_end = None;
    while let Some(found) = line[idx..].find(['`', '[']) {
        idx += found;
        let rest = &line[idx..];
        if rest.starts_with('`') {
            let marker_len = rest.bytes().take_while(|&byte| byte == b'`').count();
            if inline_marker_len == 0 {
                inline_marker_len = marker_len;
            } else if marker_len == inline_marker_len {
                inline_marker_len = 0;
            }
            idx += marker_len;
            continue;
        }
        let body = rest
            .strip_prefix("[[")
            .filter(|_| inline_marker_len == 0)
            .and_then(|rest| split_wikilink(rest).ok())
            .map(|(body, _)| body);
        let Some(body) = body else {
            idx += 1;
            continue;
        };
        let embed = line[done..idx].ends_with('!');
        let start = idx - usize::from(embed);
        idx += body.len() + "[[]]".len();
        let behind_a_link = last_link_end == Some(start);
        last_link_end = Some(idx);
        let place = LinkPlace::of(in_properties, &line[..start], &line[idx..]);
        let (target, suffix) = split_wikilink_note_body(body);
        if target.is_empty() {
            continue;
        }
        let link = Wikilink {
            target,
            embed,
            place,
        };
        let replacement = match new_link(&link) {
            // Nothing changes, so nothing is rebuilt: the author's spacing and
            // escapes survive byte for byte (#626).
            NewWikilink::Keep => continue,
            NewWikilink::Target(new_target) if new_target == target => continue,
            NewWikilink::Target(new_target) => {
                // The split trims `target`, so it starts at the body's first
                // non-whitespace character. Splicing there swaps the target
                // alone and keeps the whitespace around it, an escaped pipe and
                // the alias or anchor after it.
                let at = body.len() - body.trim_start().len();
                format!(
                    "{}[[{}{new_target}{}]]",
                    if embed { "!" } else { "" },
                    &body[..at],
                    &body[at + target.len()..]
                )
            }
            NewWikilink::Markdown { path, name } => {
                let (anchor, alias) = split_wikilink_asset_body(suffix);
                // `[[Note^id]]` names a block as `[[Note#^id]]` does, and a
                // Markdown destination knows only the second form.
                let anchor = if anchor.starts_with('^') {
                    format!("#{anchor}")
                } else {
                    anchor.to_string()
                };
                let text = alias_from_suffix(alias).map_or(name, |alias| place.read(alias));
                let written = markdown_link(&text, &path, &anchor, place);
                if !behind_a_link && needs_space_before(&line[..start], &written, place, labels) {
                    format!(" {written}")
                } else {
                    written
                }
            }
        };
        out.push_str(&line[done..start]);
        out.push_str(&replacement);
        done = idx;
    }
    out.push_str(&line[done..]);
}

/// Where a link stands, which decides how it can be written: the frontmatter
/// block is YAML, and a note whose block does not parse loses its tags and
/// properties.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LinkPlace {
    Body,
    /// A whole property value between two of these quotes, as in
    /// `up: "[[Note]]"`.
    QuotedValue(char),
    /// Anywhere else in the frontmatter block, in a value of any kind.
    Property,
}

impl LinkPlace {
    /// The place of a link with `before` and `after` around it on its line.
    pub(super) fn of(in_properties: bool, before: &str, after: &str) -> Self {
        if !in_properties {
            return Self::Body;
        }
        ['"', '\'']
            .into_iter()
            .find(|&quote| {
                before.strip_suffix(quote).is_some_and(|before| {
                    // An odd quote before it may still be open, which makes
                    // this one part of that value's text.
                    ['"', '\'']
                        .iter()
                        .all(|&q| before.matches(q).count() % 2 == 0)
                        && ends_before_a_value(before)
                }) && after.strip_prefix(quote).is_some_and(|rest| {
                    let rest = rest.trim_start();
                    rest.is_empty() || rest.starts_with([',', ']', '}', '#'])
                })
            })
            .map_or(Self::Property, Self::QuotedValue)
    }

    /// Whether the YAML survives a Markdown link here. Outside quotes its
    /// brackets open a list and a ` #` in its text opens a comment.
    pub(super) fn takes_markdown(self) -> bool {
        self != Self::Property
    }

    /// Whether the YAML survives `target` written here as it is, which in
    /// [`Self::Property`] means in a value of any kind.
    pub(super) fn holds_wikilink_to(self, target: &str) -> bool {
        match self {
            Self::Body => true,
            Self::QuotedValue('"') => !target.contains(['"', '\\']),
            Self::QuotedValue(quote) => !target.contains(quote),
            Self::Property => {
                !target.contains(['"', '\'', '\\', '{', '}'])
                    && !target.contains(": ")
                    && !target.contains(" #")
            }
        }
    }

    /// `written`, a part of the link that stands here, as YAML reads it.
    pub(super) fn read(self, written: &str) -> String {
        let Self::QuotedValue(quote) = self else {
            return written.to_string();
        };
        serde_yaml_ng::from_str(&format!("{quote}{written}{quote}"))
            .unwrap_or_else(|_| written.to_string())
    }
}

/// Whether a YAML value can begin right after `before`, the start of a line in
/// the frontmatter block: after a key, after the dashes of a list, or in a list
/// between brackets.
fn ends_before_a_value(before: &str) -> bool {
    let before = before.trim_end();
    let line = before.trim_start_matches([' ', '\t', '-']);
    if line.is_empty() || line.ends_with(':') {
        return true;
    }
    let value = line
        .split_once(": ")
        .map_or(line, |(_, value)| value.trim_start());
    line.ends_with(['[', '{', ',']) && value.starts_with(['[', '{', '"', '\''])
}

/// A Markdown link that stands in for a wikilink. `suffix` is the wikilink's
/// `#Heading`, or empty.
///
/// `suffix` is as written, and `text` as YAML reads it ([`LinkPlace::read`]). In
/// a quoted value a backslash would be YAML's, so the text goes without the
/// characters that need one.
pub(super) fn markdown_link(text: &str, path: &str, suffix: &str, place: LinkPlace) -> String {
    let LinkPlace::QuotedValue(quote) = place else {
        return format!(
            "[{}]({}{})",
            escape_markdown_label(text),
            encode_link_path(path, false),
            encode_link_suffix(suffix, encode_link_path)
        );
    };
    let escaped_quote = if quote == '"' { "\\\"" } else { "''" };
    let text = text
        .replace(['\\', '`', '[', ']'], "")
        .replace(|c: char| c.is_control(), " ")
        .replace(quote, escaped_quote);
    format!(
        "[{}]({}{})",
        // A leading `^` would make it a footnote.
        text.trim_start_matches('^'),
        encode_property_link_path(path, false),
        encode_link_suffix(&place.read(suffix), encode_property_link_path)
    )
}

/// Whether a space has to go between `before` and `link`, a Markdown link that
/// takes the place of a wikilink there, because the two would read as something
/// else (#997). `[1][x](..)` is a reference to `x` in a note that defines `x`,
/// and in one that defines `1` it leaves `[1]` no link. `before` ends no link of
/// its own. When its bracket opens further back than it goes, any label counts.
pub(super) fn needs_space_before(
    before: &str,
    link: &str,
    place: LinkPlace,
    labels: &DefinedLabels<'_>,
) -> bool {
    let Some(bracket) = before.strip_suffix(']') else {
        return false;
    };
    if place != LinkPlace::Body {
        return false;
    }
    let text = link
        .strip_prefix('[')
        .and_then(|link| link.split_once("]("))
        .map(|(text, _)| text);
    text.is_some_and(|text| labels.contain(text))
        || match bracket.rsplit_once('[') {
            Some((_, label)) => labels.contain(label),
            None => labels.any(),
        }
}

/// The display text a wikilink suffix carries, if it carries one.
///
/// `suffix` is what [`split_wikilink_asset_body`] returns after the target:
/// the alias pipe and everything past it, with the backslash that escapes the
/// pipe inside a table cell still attached (#252).
pub(super) fn alias_from_suffix(suffix: &str) -> Option<&str> {
    suffix
        .strip_prefix('\\')
        .unwrap_or(suffix)
        .strip_prefix('|')
        .map(str::trim)
        .filter(|label| !label.is_empty())
}

/// `input` as the text of a Markdown link. A `^` at its start would make it a
/// footnote.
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
                | '^'
                | '~'
                | '<'
                | '$'
        ) {
            escaped.push('\\');
        }
        // A line break would end the link.
        escaped.push(if ch.is_control() { ' ' } else { ch });
    }
    escaped
}

/// A wikilink's `#page=3` or `#Heading` as the end of a Markdown destination,
/// which a space or a parenthesis would close.
fn encode_link_suffix(suffix: &str, encode: impl Fn(&str, bool) -> String) -> String {
    let (mark, rest) = suffix.split_at(suffix.len().min(1));
    format!("{mark}{}", encode(rest, false))
}

/// Fold two plans into one rewrite per path, keeping the later content.
///
/// The *earlier* entry's `original_hash` is kept, because the later planner
/// composed its content onto the earlier plan's text rather than onto disk:
/// the one thing both are derived from is what was on disk when the first of
/// them read it, and that is the hash the commit must check against.
pub(super) fn merge_rewrites(left: Vec<TextRewrite>, right: Vec<TextRewrite>) -> Vec<TextRewrite> {
    let mut merged: Vec<TextRewrite> = Vec::new();
    for rewrite in left.into_iter().chain(right) {
        if let Some(existing) = merged
            .iter_mut()
            .find(|existing| existing.path == rewrite.path)
        {
            existing.content = rewrite.content;
        } else {
            merged.push(rewrite);
        }
    }
    merged
}

/// The text a later planner composes onto for `path`, and the on-disk hash
/// whatever it plans must still commit against.
///
/// The two travel together because they come apart in exactly the case that
/// matters: `content` may be an earlier plan's output, while `original_hash`
/// always describes what is on disk. A rewrite built from this must carry
/// this hash forward, never one taken of `content`.
pub(super) struct RewriteBase {
    pub(super) content: String,
    pub(super) original_hash: String,
    /// False when `content` is a lossy reading of a note that is not valid
    /// UTF-8, which no rewrite may be built from (#360).
    pub(super) utf8: bool,
}

/// The base a plan already holds for `path`, if any rewrite targets it.
///
/// A later planner composes onto this rather than appending a second rewrite,
/// because [`merge_rewrites`] keeps only the last entry per path and a second
/// one would discard the first.
pub(super) fn planned_base(path: &Path, rewrites: &[TextRewrite]) -> Option<RewriteBase> {
    // Content from the last entry for the path, because that is what a later
    // planner must compose onto. Hash from the *first*, because that is the
    // one taken from disk; a later entry only inherited it, and taking it
    // from the first keeps the rule true however the slice was assembled.
    let content = rewrites
        .iter()
        .rev()
        .find(|rewrite| rewrite.path == path)?
        .content
        .clone();
    let original_hash = rewrites
        .iter()
        .find(|rewrite| rewrite.path == path)?
        .original_hash
        .clone();
    // A planner never plans a rewrite of a note that is not UTF-8, so any
    // planned content is.
    Some(RewriteBase {
        content,
        original_hash,
        utf8: true,
    })
}

/// The base a later planner composes onto for `path`: the planned one when
/// there is one, otherwise the note as [`read_note_for_rewrite`] reads it, or `None`
/// when it cannot be read at all.
pub(super) fn rewrite_base_or_read(path: &Path, rewrites: &[TextRewrite]) -> Option<RewriteBase> {
    if let Some(base) = planned_base(path, rewrites) {
        return Some(base);
    }
    let note = read_note_for_rewrite(path)?;
    Some(RewriteBase {
        original_hash: content_hash(&note.content),
        content: note.content,
        utf8: note.utf8,
    })
}
