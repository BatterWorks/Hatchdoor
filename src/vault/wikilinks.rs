//! The wikilinks and embeds of a note, `[[Note]]` and `![[file.png]]`, found the
//! way the page finds them.
//!
//! The link graph and every rewriter of wikilinks read them here, so what counts
//! as one and what a rename is willing to edit cannot drift apart. The web app's
//! own reader (`frontend/src/components/note-page/wikilinks.ts`) is held to the
//! same cases, `wikilinks.cases.json` beside it. Math and HTML are not known
//! here: a wikilink in them counts.

use std::ops::Range;

use crate::cache::prose::content_lines;

use super::markdown_links::{code_spans, wikilink_end};

/// One wikilink or embed as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WrittenWikilink<'a> {
    /// What stands between the brackets.
    pub(crate) body: &'a str,
    /// From the first `[` to the last `]`, in the note.
    pub(crate) span: Range<usize>,
    /// Whether a `!` stands before it.
    pub(crate) embed: bool,
    /// The line it stands on, in the note, without the line's ending.
    pub(crate) line: Range<usize>,
    /// Whether that line belongs to the frontmatter block.
    pub(crate) in_properties: bool,
}

/// Every wikilink and embed of `content` outside code, in order. A backtick hides
/// one only when another closes the code it opens (#1004).
pub(crate) fn wikilinks(content: &str) -> Vec<WrittenWikilink<'_>> {
    let mut found = Vec::new();
    if !content.contains("[[") {
        return found;
    }
    let code = code_spans(content);
    for line in content_lines(content) {
        if line.prose.is_none() {
            continue;
        }
        let end = line.offset + line.text.len();
        let mut from = line.offset;
        while let Some(at) = content[from..end].find("[[") {
            let start = from + at;
            let Some(past) = wikilink_end(content.as_bytes(), start) else {
                from = start + 1;
                continue;
            };
            from = past;
            let before = code.partition_point(|span| span.start <= start);
            if before == 0 || code[before - 1].end <= start {
                found.push(WrittenWikilink {
                    body: &content[start + 2..past - 2],
                    span: start..past,
                    embed: content[line.offset..start].ends_with('!'),
                    line: line.offset..end,
                    in_properties: line.in_properties,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page's own parser gives each answer, in `wikilinks.test.ts`.
    #[test]
    fn reads_the_wikilinks_the_page_draws() {
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            markdown: String,
            links: Vec<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../frontend/src/components/note-page/wikilinks.cases.json"
        ))
        .expect("the shared cases");
        for case in cases {
            let found: Vec<&str> = wikilinks(&case.markdown)
                .into_iter()
                .map(|link| link.body)
                .collect();
            assert_eq!(found, case.links, "{}", case.name);
        }
    }

    #[test]
    fn says_where_each_one_stands() {
        let content = "---\nup: \"[[A]]\"\n---\nx ![[b.png|9]] y\r\n";
        let found: Vec<_> = wikilinks(content)
            .into_iter()
            .map(|link| {
                (
                    &content[link.span],
                    link.embed,
                    &content[link.line],
                    link.in_properties,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("[[A]]", false, "up: \"[[A]]\"", true),
                ("[[b.png|9]]", true, "x ![[b.png|9]] y", false),
            ]
        );
    }
}
