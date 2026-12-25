use std::collections::{HashMap, HashSet};

use crate::cache::parse::for_non_code_line;

use super::link_style::LinkFormCounts;
use super::markdown_links::{local_image_count, note_dir, note_link_destinations};
use super::paths::split_wikilink_note_body;
use super::types::{NoteEntry, VaultIndex};

pub fn build_link_graph(
    index: &VaultIndex,
) -> (HashMap<String, Vec<String>>, HashMap<String, Vec<String>>) {
    let mut outgoing_by_slug: HashMap<String, Vec<String>> = HashMap::new();
    let mut backlinks_by_slug: HashMap<String, Vec<String>> = HashMap::new();
    let by_slug = &index.by_slug;

    for slug in &index.ordered_slugs {
        outgoing_by_slug.insert(slug.clone(), Vec::new());
        backlinks_by_slug.insert(slug.clone(), Vec::new());
    }

    for slug in &index.ordered_slugs {
        let Some(note) = by_slug.get(slug) else {
            continue;
        };

        // Bounded and non-blocking (#636): the path may have become a FIFO
        // since the walk, and a note over the bound adds no links.
        let Ok(content) = super::read_note_text(&note.path) else {
            continue;
        };

        let mut seen = HashSet::new();
        let mut outgoing = Vec::new();

        // Both forms of note link count alike (ADR-28), each through its own
        // resolver: a wikilink names a title, a Markdown link a path relative
        // to the note it was written in.
        let (wikilink_targets, _) = extract_wikilink_targets(&content);
        let folder = note_dir(&note.relative_path);
        let wikilinks = wikilink_targets.into_iter().filter_map(|target| {
            index
                .resolve_wikilink_from(&target, folder)
                .map(|entry| entry.slug.clone())
        });
        let markdown_links = note_link_destinations(&content)
            .into_iter()
            .filter_map(|destination| index.resolve_note_link(destination, folder))
            .map(|entry| entry.slug.clone());

        for resolved_slug in wikilinks.chain(markdown_links) {
            if resolved_slug == note.slug || !seen.insert(resolved_slug.clone()) {
                continue;
            }

            outgoing.push(resolved_slug.clone());
            backlinks_by_slug
                .entry(resolved_slug)
                .or_default()
                .push(note.slug.clone());
        }

        outgoing_by_slug.insert(note.slug.clone(), outgoing);
    }

    for links in outgoing_by_slug.values_mut() {
        sort_slug_links(links, by_slug);
    }
    for links in backlinks_by_slug.values_mut() {
        links.sort();
        links.dedup();
        sort_slug_links(links, by_slug);
    }

    (outgoing_by_slug, backlinks_by_slug)
}

impl VaultIndex {
    /// Missing or ambiguous note targets, preserving their written spelling.
    /// Uses the graph's scanners and resolvers without changing its edges.
    ///
    /// An embed counts when its name reads as a note's (#848), since the embed
    /// of a deleted note stays behind like any link to it. One that names a
    /// file by its extension is an attachment, which this does not look up.
    pub(crate) fn unresolved_note_targets(&self, content: &str, folder: &str) -> Vec<String> {
        let (wiki, embeds) = extract_wikilink_targets(content);
        let note_embeds = embeds.into_iter().filter(|target| reads_as_note(target));
        let mut targets: Vec<String> = wiki
            .into_iter()
            .chain(note_embeds)
            .filter(|target| {
                self.resolve_wikilink_match(target, folder)
                    .is_none_or(|found| !found.unique)
            })
            .collect();
        targets.extend(
            note_link_destinations(content)
                .into_iter()
                .filter(|destination| self.resolve_note_link(destination, folder).is_none())
                .map(str::to_owned),
        );
        targets.sort();
        targets.dedup();
        targets
    }
}

/// How many note links and attachment embeds one note writes in each form,
/// for its Vault's link style (ADR-33). Reads them the way the link graph
/// does: wikilinks and `![[...]]` embeds against Markdown note links and
/// local `![](...)` images, none of them inside code.
pub(crate) fn note_link_forms(content: &str) -> LinkFormCounts {
    let (wikilink_targets, wikilink_embeds) = extract_wikilink_targets(content);
    LinkFormCounts {
        wikilinks: wikilink_targets.len() + wikilink_embeds.len(),
        markdown: note_link_destinations(content).len() + local_image_count(content),
    }
}

fn sort_slug_links(links: &mut [String], by_slug: &HashMap<String, NoteEntry>) {
    links.sort_by(|left, right| {
        let left_path = by_slug
            .get(left)
            .map(|entry| entry.relative_path.as_str())
            .unwrap_or("");
        let right_path = by_slug
            .get(right)
            .map(|entry| entry.relative_path.as_str())
            .unwrap_or("");
        left_path.cmp(right_path)
    });
}

/// Whether an embed's target names a note: it ends in `.md` or in nothing
/// that looks like a file extension. The web app draws a missing embed by the
/// same rule (`isNoteEmbedTarget` in `wikilinks.ts`).
fn reads_as_note(target: &str) -> bool {
    let name = target.rsplit(['/', '\\']).next().unwrap_or(target);
    if name.is_empty() {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, extension)) => {
            extension.eq_ignore_ascii_case("md")
                || extension.is_empty()
                || !extension.chars().all(|ch| ch.is_ascii_alphanumeric())
        }
        None => true,
    }
}

/// The target of every note wikilink, and of every `![[...]]` embed.
fn extract_wikilink_targets(content: &str) -> (Vec<String>, Vec<String>) {
    let mut targets = Vec::new();
    let mut embeds = Vec::new();
    for_non_code_line(content, |line| {
        extract_line_wikilink_targets(line, &mut targets, &mut embeds);
    });
    (targets, embeds)
}

fn extract_line_wikilink_targets(line: &str, targets: &mut Vec<String>, embeds: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut idx = 0usize;

    while idx + 1 < bytes.len() {
        if bytes[idx] != b'[' || bytes[idx + 1] != b'[' {
            idx += 1;
            continue;
        }

        let is_embed = idx > 0 && bytes[idx - 1] == b'!';
        let Some(end) = line[idx + 2..].find(']').map(|at| idx + 2 + at) else {
            break;
        };
        // No name holds a `]`: `[[1](Note.md)]` is a Markdown link between
        // brackets, which the page draws as one (#997).
        if bytes.get(end + 1) != Some(&b']') {
            idx = end + 1;
            continue;
        }

        let body = &line[idx + 2..end];
        let (target, _) = split_wikilink_note_body(body);
        if is_embed {
            embeds.push(target.to_string());
        } else if !target.is_empty() {
            targets.push(target.to_string());
        }

        idx = end + 2;
    }
}
