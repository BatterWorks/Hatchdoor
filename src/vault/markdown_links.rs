//! Markdown-form note links (ADR-28): `[t](p.md)`, `[t](<p.md>)` and the
//! reference form `[t][r]` with `[r]: p.md`.
//!
//! One scanner serves the link graph and every rewriter of note links in the
//! write layer, so what counts as a note link and what a rename is willing to
//! edit cannot drift apart. References to files have a looser scan over the same
//! paragraphs ([`file_destinations`]). The web app takes its links from the parser it
//! draws the page with (`frontend/src/components/note-page/noteTree.ts`), and
//! both sides are held to one list of cases, `markdownLinks.cases.json` beside it.
//!
//! They still differ in a few places. A definition's line right under a
//! paragraph, and a link in math or in HTML, are text on the page and are
//! followed here.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::cache::prose::{content_lines, frontmatter_length};

use super::paths::{
    LinkForm, folder_distance, normalize_title, resolve_path_ladder, strip_md_extension,
};

/// Where a link's destination sits in the scanned content. `span` excludes the
/// angle brackets of the `<p.md>` form, which `angle` records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkDestination {
    pub(crate) span: Range<usize>,
    pub(crate) angle: bool,
}

/// One Markdown link construct, located by byte ranges into the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarkdownLink {
    /// `[text](destination "title")`.
    Inline { destination: LinkDestination },
    /// `[label]: destination "title"` on a line of its own.
    Definition {
        label: String,
        destination: LinkDestination,
    },
    /// `[text][label]`, `[label][]` or `[label]`, which take their destination
    /// from the definition of the same label. `label` is normalised the way
    /// definitions are, so the two compare equal.
    Reference { label: String },
    /// `![alt](destination)`. Never a note link (ADR-28); recorded only so
    /// the link style vote (ADR-33) can count Markdown embeds.
    Image { destination: LinkDestination },
}

/// Every Markdown link in `content` outside code blocks and inline code spans.
/// Wikilinks are skipped, and of image syntax only the inline `![t](p)` form is
/// recorded, as [`MarkdownLink::Image`]. A definition can sit in a quote, a
/// callout or a list item (#970), and a link can run over a line end (#997).
///
/// Whether `[1][x](Note.md)` holds a link to the note depends on a definition of
/// `x` that can stand anywhere, so the definitions are read first.
pub(crate) fn scan_markdown_links(content: &str) -> Vec<MarkdownLink> {
    let (paragraphs, defined) = read_paragraphs(content);
    // No definition of the page reaches the properties.
    let none = Defined::default();
    let mut links = Vec::new();
    for paragraph in paragraphs {
        let defined = if paragraph.in_properties {
            &none
        } else {
            &defined
        };
        paragraph.scan(defined, &mut links);
    }
    links
}

/// The paragraphs of `content` that can hold a link, and what the note defines.
fn read_paragraphs(content: &str) -> (Vec<Paragraph>, Defined) {
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut defined = Defined::default();
    for line in content_lines(content) {
        let Some(inner) = line.prose else {
            continue;
        };
        defined.read_footnote_marks(&line.text[..inner]);
        let text = &line.text[inner..];
        if text.is_empty() {
            continue;
        }
        if !line.carries_on || paragraphs.is_empty() {
            paragraphs.push(Paragraph {
                in_properties: line.in_properties,
                ..Paragraph::default()
            });
        }
        if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.push_line(line.offset + inner, text);
        }
    }
    let mut parts = Vec::with_capacity(paragraphs.len());
    for mut paragraph in paragraphs {
        if paragraph.text.contains(']') {
            paragraph.take_definitions(&mut defined);
            paragraph.split_table(&mut parts);
        }
    }
    (parts, defined)
}

/// The code of a note, blocks and spans.
pub(crate) struct Code(Vec<Range<usize>>);

impl Code {
    pub(crate) fn holds(&self, offset: usize) -> bool {
        let before = self.0.partition_point(|code| code.start <= offset);
        before > 0 && offset < self.0[before - 1].end
    }
}

/// The code of `content`, backticks included. A span can run over a line end,
/// and none leaves its paragraph or its table cell.
pub(crate) fn code_in(content: &str) -> Code {
    let mut code: Vec<_> = content_lines(content)
        .filter(|line| line.prose.is_none())
        .map(|line| line.offset..line.offset + line.text.len())
        .collect();
    if content.contains('`') {
        code.extend(code_spans(content));
        code.sort_by_key(|range| range.start);
    }
    Code(code)
}

fn code_spans(content: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    for paragraph in read_paragraphs(content).0 {
        let body = paragraph.body_at..paragraph.text.len();
        spans.extend(
            CodeSpans::of(&paragraph.text, body)
                .0
                .into_iter()
                .map(|span| {
                    paragraph.offset_in_note(span.start)..paragraph.offset_in_note(span.end)
                }),
        );
    }
    spans
}

/// The labels that make `[text][label]` a link and `[^label]` a footnote. The
/// two kinds never meet, since no link label begins with a `^`.
#[derive(Default)]
struct Defined {
    links: HashSet<String>,
    footnotes: HashSet<String>,
}

impl Defined {
    /// Note the footnotes that begin in `marks`, what a line has before its text.
    fn read_footnote_marks(&mut self, marks: &str) {
        for mark in marks.split("[^").skip(1) {
            if let Some((label, _)) = mark.split_once("]:") {
                self.footnotes.insert(normalize_label(label));
            }
        }
    }
}

/// The lines of one paragraph, without the marks of the quotes and list items it
/// sits in.
#[derive(Default)]
struct Paragraph {
    text: String,
    /// Where each line begins, in `text` and in the note.
    lines: Vec<(usize, usize)>,
    in_properties: bool,
    /// Whether it is a cell of a table, where no definition stands.
    is_cell: bool,
    /// The definitions it opens with, and where its text begins behind them.
    definitions: Vec<MarkdownLink>,
    body_at: usize,
}

impl Paragraph {
    fn push_line(&mut self, offset: usize, line: &str) {
        if !self.lines.is_empty() {
            self.text.push('\n');
        }
        self.lines.push((self.text.len(), offset));
        self.text.push_str(line);
    }

    /// Where the byte at `at` in `text` lies in the note.
    fn offset_in_note(&self, at: usize) -> usize {
        let after = self.lines.partition_point(|&(line, _)| line <= at);
        let (line, offset) = self.lines[after - 1];
        at - line + offset
    }

    /// `destination`, found in `text`, as it lies in the note. No destination
    /// runs over a line end.
    fn in_note(&self, destination: LinkDestination) -> LinkDestination {
        let LinkDestination { span, angle } = destination;
        let start = self.offset_in_note(span.start);
        LinkDestination {
            span: start..start + span.len(),
            angle,
        }
    }

    /// Where the line `index` lies in `text`, without its end.
    fn line(&self, index: usize) -> Range<usize> {
        let end = self
            .lines
            .get(index + 1)
            .map_or(self.text.len(), |&(next, _)| next - 1);
        self.lines[index].0..end
    }

    /// Add this paragraph to `parts`, with each cell of a table in it on its own:
    /// neither a link nor code runs from one cell into another.
    fn split_table(mut self, parts: &mut Vec<Self>) {
        let Some(head) = self.table_head() else {
            parts.push(self);
            return;
        };
        let rows = (head..self.lines.len()).filter(|&row| row != head + 1);
        let mut cells = Vec::new();
        for row in rows {
            let line = self.line(row);
            let offset = self.lines[row].1;
            for cell in cells_of(&self.text[line.clone()]) {
                let text = &self.text[line.clone()][cell.clone()];
                if text.contains(']') {
                    cells.push(Self {
                        text: text.to_string(),
                        lines: vec![(0, offset + cell.start)],
                        is_cell: true,
                        ..Self::default()
                    });
                }
            }
        }
        if head > 0 {
            self.text.truncate(self.lines[head].0 - 1);
            self.lines.truncate(head);
            self.body_at = self.body_at.min(self.text.len());
            parts.push(self);
        }
        parts.append(&mut cells);
    }

    /// The line that is the head of a table: the one under it draws as many
    /// columns as it has cells.
    fn table_head(&self) -> Option<usize> {
        if self.in_properties {
            return None;
        }
        let body = self.lines.partition_point(|&(at, _)| at < self.body_at);
        (body..self.lines.len().saturating_sub(1)).find(|&index| {
            delimiter_columns(&self.text[self.line(index + 1)])
                .is_some_and(|columns| columns == cells_of(&self.text[self.line(index)]).len())
        })
    }

    /// A definition cannot stand under other text, so those of the page are the
    /// ones a paragraph opens with.
    fn take_definitions(&mut self, defined: &mut Defined) {
        if self.in_properties {
            return;
        }
        while let Some((label, destination, end)) =
            parse_definition(self.text.as_bytes(), self.body_at)
        {
            defined.links.insert(label.clone());
            let destination = self.in_note(destination);
            self.definitions
                .push(MarkdownLink::Definition { label, destination });
            self.body_at = (end + 1).min(self.text.len());
        }
    }

    fn scan(mut self, defined: &Defined, links: &mut Vec<MarkdownLink>) {
        links.append(&mut self.definitions);
        // The line of a definition further down is text on the page, but its link
        // is still followed where nothing else defines the label.
        let mut from = self.body_at;
        for index in 0..self.lines.len() {
            let Range { start: at, end } = self.line(index);
            if self.is_cell || at < self.body_at {
                continue;
            }
            let line = &self.text.as_bytes()[at..end];
            let Some((label, LinkDestination { span, angle }, _)) = parse_definition(line, 0)
                .filter(|(label, destination, end)| {
                    *end == line.len()
                        && !defined.links.contains(label)
                        && names_a_note(&self.text[at..][destination.span.clone()])
                })
            else {
                continue;
            };
            if CodeSpans::of(&self.text, from..self.text.len()).holds(at) {
                continue;
            }
            self.scan_inline(from..at, defined, links);
            let destination = self.in_note(LinkDestination {
                span: span.start + at..span.end + at,
                angle,
            });
            links.push(MarkdownLink::Definition { label, destination });
            from = end;
        }
        self.scan_inline(from..self.text.len(), defined, links);
    }

    /// What [`file_destinations`] finds in this paragraph.
    fn file_destinations(&self, found: &mut Vec<FileDestination>) {
        let mut add = |destination, syntax| {
            found.push(FileDestination {
                destination,
                syntax,
                in_properties: self.in_properties,
            });
        };
        for definition in &self.definitions {
            if let MarkdownLink::Definition { destination, .. } = definition {
                add(destination.clone(), DestinationSyntax::Definition);
            }
        }
        let bytes = self.text.as_bytes();
        let code_spans = CodeSpans::of(&self.text, self.body_at..bytes.len());
        for index in 0..self.lines.len() {
            let line = self.line(index);
            if self.is_cell || line.start < self.body_at || code_spans.holds(line.start) {
                continue;
            }
            // Text on the page when it stands under other text, and followed.
            if let Some((_, LinkDestination { span, angle }, _)) =
                parse_definition(&bytes[line.clone()], 0)
            {
                let span = span.start + line.start..span.end + line.start;
                let destination = self.in_note(LinkDestination { span, angle });
                add(destination, DestinationSyntax::Definition);
            }
        }

        let Some(last_close) = self.text.rfind(')') else {
            return;
        };
        // Whether each `[` that nothing has closed yet opens a picture.
        let mut openers = Vec::new();
        let mut idx = self.body_at;
        while idx < last_close {
            match bytes[idx] {
                b'\\' => idx += 2,
                b'`' => idx = code_spans.end(bytes, idx),
                b'!' if bytes.get(idx + 1) == Some(&b'[') => {
                    openers.push(DestinationSyntax::Image);
                    idx += 2;
                }
                b'[' => {
                    openers.push(DestinationSyntax::Link);
                    idx += 1;
                }
                b']' => {
                    idx += 1;
                    let syntax = openers.pop().unwrap_or(DestinationSyntax::Link);
                    if bytes.get(idx) == Some(&b'(')
                        && let Some((destination, after)) =
                            parse_destination(bytes, skip_white(bytes, idx + 1))
                        && after <= last_close
                    {
                        idx = destination.span.end;
                        add(self.in_note(destination), syntax);
                    }
                }
                _ => idx += 1,
            }
        }
    }

    /// The links in `range`, read as CommonMark reads brackets: a `]` closes the
    /// nearest `[`, and what follows it decides whether the two are a link. The
    /// text of a link can hold no other link, so the inner one is the link.
    fn scan_inline(&self, range: Range<usize>, defined: &Defined, links: &mut Vec<MarkdownLink>) {
        let text = &self.text[..range.end];
        let bytes = text.as_bytes();
        let mut openers: Vec<Opener> = Vec::new();
        // How many of the openers a link has been found in.
        let mut spent = 0usize;
        let code_spans = CodeSpans::of(&self.text, range.clone());
        let mut idx = range.start;
        while idx < bytes.len() {
            match bytes[idx] {
                b'\\' => idx += 2,
                b'`' => idx = code_spans.end(bytes, idx),
                // A wikilink has its own reader; nothing inside it is a Markdown
                // link, and it is the link where it stands in another's text.
                b'[' => {
                    if let Some(end) = wikilink_end(bytes, idx) {
                        spent = openers.len();
                        idx = end;
                    } else {
                        openers.push(Opener::new(idx, false, links));
                        idx += 1;
                    }
                }
                b'!' if bytes.get(idx + 1) == Some(&b'[') => {
                    idx = wikilink_end(bytes, idx + 1).unwrap_or_else(|| {
                        openers.push(Opener::new(idx + 1, true, links));
                        idx + 2
                    });
                }
                b']' => {
                    idx += 1;
                    let Some(opener) = openers.pop() else {
                        continue;
                    };
                    let was_spent = openers.len() < spent;
                    spent = spent.min(openers.len());
                    if was_spent && !opener.image {
                        continue;
                    }
                    let inside = &text[opener.at + 1..idx - 1];
                    if !opener.image
                        && inside.strip_prefix('^').is_some_and(|label| {
                            is_label(label) && defined.footnotes.contains(&normalize_label(label))
                        })
                    {
                        continue;
                    }
                    let (link, end) = if bytes.get(idx) == Some(&b'(')
                        && let Some((destination, end)) = parse_inline_destination(bytes, idx)
                    {
                        let destination = self.in_note(destination);
                        let link = if opener.image {
                            MarkdownLink::Image { destination }
                        } else {
                            MarkdownLink::Inline { destination }
                        };
                        (Some(link), end)
                    } else {
                        let (label, end) = match label_end(bytes, idx) {
                            Some(end) if end == idx + 1 => (inside, end + 1),
                            Some(end) => (&text[idx + 1..end], end + 1),
                            // Right before a `[` that opens no label, the page
                            // reads `[x]` as text.
                            None if bytes.get(idx) == Some(&b'[')
                                && wikilink_end(bytes, idx).is_none() =>
                            {
                                continue;
                            }
                            None => (inside, idx),
                        };
                        if !is_label(label) {
                            continue;
                        }
                        let label = normalize_label(label);
                        if !defined.links.contains(&label) {
                            // Text, and what follows is read on its own. A label
                            // that only a line under other text defines is
                            // recorded all the same.
                            if !opener.image && (end == idx || end == idx + 2) {
                                links.push(MarkdownLink::Reference { label });
                            }
                            continue;
                        }
                        let link = (!opener.image).then_some(MarkdownLink::Reference { label });
                        (link, end)
                    };
                    if opener.image {
                        // Links in a picture's text are not drawn.
                        links.truncate(opener.links_before);
                    } else {
                        spent = openers.len();
                    }
                    links.extend(link);
                    idx = end;
                }
                _ => idx += 1,
            }
        }
    }
}

/// Whether the line of a definition under other text is worth following:
/// `[later]: [plan](Plan.md)` there holds a link of its own instead.
fn names_a_note(destination: &str) -> bool {
    !destination.contains("](") && note_link_target(destination).is_some()
}

/// Past the wikilink that opens at `open`, if one does. As on the page, what
/// stands between the brackets holds no `]` and no line end, so `[[1](Note.md)]`
/// is a link between brackets (#997), and no `[[` either, so one that nothing
/// closes, as in code, takes in no wikilink behind it (#1004).
pub(super) fn wikilink_end(bytes: &[u8], open: usize) -> Option<usize> {
    let body = bytes.get(open..)?.strip_prefix(b"[[")?;
    let length = body.iter().enumerate().position(|(at, byte)| {
        matches!(byte, b']' | b'\r' | b'\n') || body[at..].starts_with(b"[[")
    })?;
    (length > 0 && body[length..].starts_with(b"]]")).then_some(open + length + 4)
}

/// A `[` that nothing has closed yet.
struct Opener {
    at: usize,
    /// It opens a picture, `![`.
    image: bool,
    links_before: usize,
}

impl Opener {
    fn new(at: usize, image: bool, links: &[MarkdownLink]) -> Self {
        Self {
            at,
            image,
            links_before: links.len(),
        }
    }
}

/// CommonMark's limit of 999 characters for a label, in bytes.
const MAX_LABEL_BYTES: usize = 999 * 4;

fn is_label(text: &str) -> bool {
    text.len() <= MAX_LABEL_BYTES
}

/// Where the label that opens at `open` ends, when a `[label]` or `[]` is there.
fn label_end(bytes: &[u8], open: usize) -> Option<usize> {
    if bytes.get(open) != Some(&b'[') {
        return None;
    }
    let mut idx = open + 1;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => idx += 2,
            b'[' => return None,
            b']' => return Some(idx),
            _ => idx += 1,
        }
    }
    None
}

/// `text` with an `x` for each byte of a wikilink. The page has replaced those
/// before it looks for code and for table cells, so a backtick or a `|` in one
/// counts for neither.
fn without_wikilinks(text: &str) -> Cow<'_, [u8]> {
    let bytes = text.as_bytes();
    let mut masked = Cow::Borrowed(bytes);
    let mut idx = 0usize;
    while let Some(open) = text[idx..].find("[[").map(|found| idx + found) {
        idx = match wikilink_end(bytes, open) {
            Some(end) => {
                masked.to_mut()[open..end].fill(b'x');
                end
            }
            None => open + 1,
        };
    }
    masked
}

/// The cells of a table's row, or of a line that may be one. What stands before
/// the first `|` and behind the last is a cell only when it is not blank.
fn cells_of(line: &str) -> Vec<Range<usize>> {
    let bytes = without_wikilinks(line);
    let mut cells = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' if matches!(bytes.get(idx + 1), Some(b'\\' | b'|')) => idx += 2,
            b'|' => {
                if start > 0 || !line[..idx].trim().is_empty() {
                    cells.push(start..idx);
                }
                idx += 1;
                start = idx;
            }
            _ => idx += 1,
        }
    }
    if !line[start..].trim().is_empty() {
        cells.push(start..line.len());
    }
    cells
}

/// How many columns `line` draws under the head of a table, as `|---|:-:|` does.
fn delimiter_columns(line: &str) -> Option<usize> {
    let line = line.trim();
    if !line.contains(['|', ':']) || !line.bytes().all(|byte| b"|:- \t".contains(&byte)) {
        return None;
    }
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').try_fold(0usize, |columns, cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let dashes = cell.strip_suffix(':').unwrap_or(cell);
        (!dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-')).then_some(columns + 1)
    })
}

/// The code spans of a stretch of text, in order. One can run over a line end.
struct CodeSpans(Vec<Range<usize>>);

impl CodeSpans {
    /// The code spans in the part `range` of `text`, by their place in `text`.
    fn of(text: &str, range: Range<usize>) -> Self {
        let mut spans = Vec::new();
        if !text[range.clone()].contains('`') {
            return Self(spans);
        }
        let bytes = without_wikilinks(&text[range.clone()]);
        // Where the last run of backticks of each length begins.
        let mut last_runs = HashMap::new();
        let mut idx = 0usize;
        while idx < bytes.len() {
            let run = backtick_run(&bytes, idx);
            if run > 0 {
                last_runs.insert(run, idx);
            }
            idx += run.max(1);
        }
        let mut idx = 0usize;
        while idx < bytes.len() {
            if bytes[idx] == b'\\' {
                idx += 2;
                continue;
            }
            let start = idx;
            let run = backtick_run(&bytes, idx);
            idx += run.max(1);
            // Backticks that nothing closes are text.
            if run == 0 || last_runs.get(&run).is_none_or(|&last| last < idx) {
                continue;
            }
            loop {
                let close = backtick_run(&bytes, idx);
                idx += close.max(1);
                if close == run {
                    break;
                }
            }
            spans.push(start + range.start..idx + range.start);
        }
        Self(spans)
    }

    fn holds(&self, at: usize) -> bool {
        self.0.iter().any(|span| span.contains(&at))
    }

    /// Past the code span that opens at `start`, or past the backticks there when
    /// they are text.
    fn end(&self, bytes: &[u8], start: usize) -> usize {
        match self.0.binary_search_by_key(&start, |span| span.start) {
            Ok(found) => self.0[found].end,
            Err(_) => start + backtick_run(bytes, start),
        }
    }
}

fn backtick_run(bytes: &[u8], start: usize) -> usize {
    bytes[start..].iter().take_while(|&&b| b == b'`').count()
}

/// Parse `(destination "title")` starting at the `(` at `open`, returning the
/// destination and the index just past the closing `)`.
fn parse_inline_destination(bytes: &[u8], open: usize) -> Option<(LinkDestination, usize)> {
    let start = skip_white(bytes, open + 1);
    let (destination, after) = parse_destination(bytes, start)?;
    let mut idx = skip_white(bytes, after);
    if idx > after {
        idx = skip_white(bytes, skip_title(bytes, idx)?);
    }
    (bytes.get(idx) == Some(&b')')).then_some((destination, idx + 1))
}

const MAX_PARENTHESES: usize = 32;

/// A destination at `start`: `<...>` on one line, or a run with no spaces or
/// control characters and balanced parentheses, which nest [`MAX_PARENTHESES`]
/// deep at most, as in the page's parser. A `)` past those closes the link
/// it stands in.
fn parse_destination(bytes: &[u8], start: usize) -> Option<(LinkDestination, usize)> {
    if bytes.get(start) == Some(&b'<') {
        let mut idx = start + 1;
        while idx < bytes.len() {
            match bytes[idx] {
                b'\\' if bytes.get(idx + 1) != Some(&b'\n') => idx += 2,
                b'>' => {
                    return Some((
                        LinkDestination {
                            span: start + 1..idx,
                            angle: true,
                        },
                        idx + 1,
                    ));
                }
                b'<' | b'\n' => return None,
                _ => idx += 1,
            }
        }
        return None;
    }
    let mut idx = start;
    let mut depth = 0usize;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' if bytes.get(idx + 1).is_some_and(|&next| next != b'\n') => idx += 2,
            byte if byte <= b' ' || byte == 0x7f => break,
            b'(' if depth == MAX_PARENTHESES => return None,
            b'(' => {
                depth += 1;
                idx += 1;
            }
            b')' if depth == 0 => break,
            b')' => {
                depth -= 1;
                idx += 1;
            }
            _ => idx += 1,
        }
    }
    if depth > 0 {
        return None;
    }
    Some((
        LinkDestination {
            span: start..idx,
            angle: false,
        },
        idx,
    ))
}

/// Past an optional link title in `"..."`, `'...'` or `(...)`.
fn skip_title(bytes: &[u8], start: usize) -> Option<usize> {
    let close = match bytes.get(start) {
        Some(b'"') => b'"',
        Some(b'\'') => b'\'',
        Some(b'(') => b')',
        _ => return Some(start),
    };
    let mut idx = start + 1;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => idx += 2,
            byte if byte == close => return Some(idx + 1),
            b'(' if close == b')' => return None,
            _ => idx += 1,
        }
    }
    None
}

fn skip_spaces(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while matches!(bytes.get(idx), Some(b' ' | b'\t')) {
        idx += 1;
    }
    idx
}

/// Past white space with a line end in it too. A paragraph holds no blank line,
/// so there is one at most.
fn skip_white(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while matches!(bytes.get(idx), Some(b' ' | b'\t' | b'\n')) {
        idx += 1;
    }
    idx
}

/// `[label]: destination "title"` on the line that begins at `start`, with
/// nothing else beside it. How far it is indented says nothing here: too far for
/// a definition is a code block, or carries on the text above. Each part can stand on the
/// next line. Returns the label, the destination and where its last line ends.
fn parse_definition(bytes: &[u8], start: usize) -> Option<(String, LinkDestination, usize)> {
    let open = skip_spaces(bytes, start);
    if bytes.get(open + 1) == Some(&b'^') {
        return None;
    }
    let close = label_end(bytes, open)?;
    let label = std::str::from_utf8(&bytes[open + 1..close]).ok()?;
    if label.trim().is_empty() || !is_label(label) || bytes.get(close + 1) != Some(&b':') {
        return None;
    }
    let (destination, after) = parse_destination(bytes, skip_white(bytes, close + 2))?;
    if destination.span.is_empty() && !destination.angle {
        return None;
    }
    let line_end = |at: usize| {
        let at = skip_spaces(bytes, at);
        matches!(bytes.get(at), None | Some(b'\n')).then_some(at)
    };
    let title = skip_white(bytes, after);
    let end = if title > after
        && let Some(past) = skip_title(bytes, title)
        && past > title
        && let Some(end) = line_end(past)
    {
        end
    } else {
        // What stands on the next line is no title, but text of its own.
        line_end(after)?
    };
    Some((normalize_label(label), destination, end))
}

/// Reference labels match case-insensitively with runs of white space folded.
/// Both cases are folded, as CommonMark has it: `ẞ` is `SS`.
fn normalize_label(label: &str) -> String {
    label
        .split([' ', '\t', '\r', '\n'])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .to_uppercase()
}

/// A destination that names a note: its path, decoded, and how many bytes of
/// the raw destination that path occupies (everything before `#anchor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteLinkTarget {
    pub(crate) path: String,
    pub(crate) raw_path_len: usize,
}

/// Whether `raw` (a destination as written) is a note link, and to what path.
///
/// A note link is a local path ending `.md`, in any case (#675), once any
/// `#anchor` is removed.
/// Anything with a URL scheme, or protocol-relative, is external and never a
/// note link, whatever it ends in.
pub(crate) fn note_link_target(raw: &str) -> Option<NoteLinkTarget> {
    let raw_path_len = unescaped_hash(raw).unwrap_or(raw.len());
    let raw_path = &raw[..raw_path_len];
    if raw_path.starts_with("//") || has_url_scheme(raw_path) {
        return None;
    }
    let path = decode_destination(raw_path);
    let file_name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
    let stem = strip_md_extension(file_name);
    if stem.len() == file_name.len() || stem.is_empty() {
        return None;
    }
    Some(NoteLinkTarget { path, raw_path_len })
}

fn unescaped_hash(raw: &str) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => idx += 2,
            b'#' => return Some(idx),
            _ => idx += 1,
        }
    }
    None
}

fn has_url_scheme(raw: &str) -> bool {
    let Some((scheme, _)) = raw.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Drop the backslash from an escaped ASCII punctuation character, as Markdown
/// does inside a destination.
fn unescape_backslashes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && next.is_ascii_punctuation()
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

/// Decode `%XX` escapes. A `%` not followed by two hex digits is a literal
/// percent sign, so `Save 20% now.md` resolves whether or not its author
/// encoded it. Bytes that do not decode to UTF-8 leave the input as it was.
pub(crate) fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(idx + 1).and_then(|b| (*b as char).to_digit(16)),
                bytes.get(idx + 2).and_then(|b| (*b as char).to_digit(16)),
            )
        {
            out.push((high * 16 + low) as u8);
            idx += 3;
            continue;
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

/// Encode a path for writing into a destination, escaping only what would
/// break the link: `%`, `#`, `?`, angle brackets and `|`, which ends a table
/// cell, and in the plain form whitespace, square brackets and parentheses too.
/// A colon is escaped in a path such as `Re: x/a.md`, which reads as an address
/// otherwise.
/// Accented and non-Latin letters stay readable.
pub(crate) fn encode_link_path(path: &str, angle: bool) -> String {
    let mut out = String::with_capacity(path.len());
    let reads_as_an_address = has_url_scheme(path);
    for c in path.chars() {
        let escape = match c {
            '%' | '#' | '?' | '|' | '<' | '>' => true,
            ':' => reads_as_an_address,
            '[' | ']' | '(' | ')' => !angle,
            c if c.is_control() => true,
            c if c.is_whitespace() => !angle,
            _ => false,
        };
        if escape {
            let mut buffer = [0u8; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// [`encode_link_path`] for a link in a property. YAML reads a quote and a
/// backslash as its own where the value stands in quotes, so they are escaped
/// too, and the block still parses (#982).
pub(crate) fn encode_property_link_path(path: &str, angle: bool) -> String {
    encode_link_path(path, angle)
        .replace('\\', "%5C")
        .replace('"', "%22")
        .replace('\'', "%27")
}

/// Notes addressed by path and by filename, for resolving Markdown note links
/// through [`resolve_path_ladder`]. Keys are folded by `normalize_title`, as
/// wikilink titles are, and the first note to claim a path keeps it, in the
/// same layer-priority order.
#[derive(Debug, Clone, Default)]
pub(crate) struct NotePaths {
    /// Normalised Vault-relative path without `.md` to slug.
    by_path: HashMap<String, String>,
    /// Normalised filename stem to `(relative path, slug)`, sorted by path.
    by_name: HashMap<String, Vec<(String, String)>>,
}

impl NotePaths {
    pub(crate) fn insert(&mut self, relative_without_ext: &str, slug: &str) {
        self.by_path
            .entry(normalize_title(relative_without_ext))
            .or_insert_with(|| slug.to_string());
        let name = relative_without_ext
            .rsplit('/')
            .next()
            .unwrap_or(relative_without_ext);
        self.by_name
            .entry(normalize_title(name))
            .or_default()
            .push((relative_without_ext.to_string(), slug.to_string()));
    }

    /// Order every name's candidates by path, so equidistant namesakes resolve
    /// deterministically. Call once all notes are inserted.
    pub(crate) fn sort(&mut self) {
        for candidates in self.by_name.values_mut() {
            candidates.sort();
        }
    }

    /// The slug `path` (decoded, `.md` included) names from a note in
    /// `note_dir`, and the rung it resolved on.
    pub(crate) fn resolve(&self, path: &str, note_dir: &str) -> Option<(&str, LinkForm)> {
        resolve_path_ladder(
            path,
            note_dir,
            |candidate| {
                self.by_path
                    .get(&normalize_title(strip_md_extension(candidate)))
                    .map(String::as_str)
            },
            |name| {
                self.by_name
                    .get(&normalize_title(strip_md_extension(name)))?
                    .iter()
                    .min_by_key(|(relative, _)| folder_distance(note_dir, relative))
                    .map(|(_, slug)| slug.as_str())
            },
        )
    }

    /// A copy with one note moved from `from` to `to` (both Vault-relative,
    /// without `.md`), for asking how a link will resolve after a move.
    pub(crate) fn relocated(&self, slug: &str, from: &str, to: &str) -> Self {
        let mut moved = self.clone();
        let from_key = normalize_title(from);
        if moved
            .by_path
            .get(&from_key)
            .is_some_and(|owner| owner == slug)
        {
            moved.by_path.remove(&from_key);
        }
        for candidates in moved.by_name.values_mut() {
            candidates.retain(|(_, candidate)| candidate != slug);
        }
        moved.insert(to, slug);
        moved.sort();
        moved
    }
}

/// The path from a note in `from_dir` to the note at `target` (both
/// Vault-relative, `target` without its extension), as a Markdown link writes
/// it. `extension` is the target file's own, in its own case, so a link to
/// `Deep.MD` names `Deep.MD` (#740).
pub(crate) fn relative_note_path(from_dir: &str, target: &str, extension: &str) -> String {
    format!("{}.{extension}", relative_path(from_dir, target))
}

/// The path from the folder `from_dir` to the file at `target`, both
/// Vault-relative.
pub(crate) fn relative_path(from_dir: &str, target: &str) -> String {
    let from: Vec<&str> = from_dir
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let to: Vec<&str> = target.split('/').filter(|part| !part.is_empty()).collect();
    let shared = from
        .iter()
        .zip(to.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let mut parts: Vec<&str> = vec![".."; from.len() - shared];
    parts.extend(&to[shared..]);
    parts.join("/")
}

/// The Vault-relative folder of a note's extension-free relative path.
pub(crate) fn note_dir(relative_without_ext: &str) -> &str {
    relative_without_ext
        .rsplit_once('/')
        .map_or("", |(dir, _)| dir)
}

/// Every Markdown note link that counts toward the link graph, as the
/// destination text it was written with. A reference definition counts only
/// when some link in the note uses it, since an unused definition renders
/// nothing; the first definition of a label is the one that applies.
pub(crate) fn note_link_destinations(content: &str) -> Vec<&str> {
    let links = scan_markdown_links(content);
    let definitions = first_definitions(&links);
    let mut used_labels = HashSet::new();
    let mut destinations = Vec::new();
    for link in &links {
        match link {
            MarkdownLink::Inline { destination, .. } => {
                destinations.push(&content[destination.span.clone()]);
            }
            MarkdownLink::Reference { label, .. } => {
                if let Some(destination) = definitions.get(label.as_str())
                    && used_labels.insert(label.as_str())
                {
                    destinations.push(&content[destination.span.clone()]);
                }
            }
            MarkdownLink::Definition { .. } | MarkdownLink::Image { .. } => {}
        }
    }
    destinations
        .into_iter()
        .filter(|destination| note_link_target(destination).is_some())
        .collect()
}

/// How many vault files `content` embeds with inline Markdown image syntax.
/// An external URL or a protocol-relative one is not a vault file.
pub(crate) fn local_image_count(content: &str) -> usize {
    scan_markdown_links(content)
        .iter()
        .filter(|link| match link {
            MarkdownLink::Image { destination } => {
                let raw = &content[destination.span.clone()];
                !raw.is_empty() && !raw.starts_with("//") && !has_url_scheme(raw)
            }
            _ => false,
        })
        .count()
}

fn first_definitions(links: &[MarkdownLink]) -> HashMap<&str, &LinkDestination> {
    let mut definitions = HashMap::new();
    for link in links {
        if let MarkdownLink::Definition {
            label, destination, ..
        } = link
        {
            definitions.entry(label.as_str()).or_insert(destination);
        }
    }
    definitions
}

/// The labels a note defines, which make `[1][label]` a reference link. The note
/// is read at the first question.
pub(crate) struct DefinedLabels<'a> {
    content: &'a str,
    labels: OnceCell<HashSet<String>>,
}

impl<'a> DefinedLabels<'a> {
    pub(crate) fn of(content: &'a str) -> Self {
        Self {
            content,
            labels: OnceCell::new(),
        }
    }

    fn read(&self) -> &HashSet<String> {
        self.labels
            .get_or_init(|| read_paragraphs(self.content).1.links)
    }

    pub(crate) fn contain(&self, label: &str) -> bool {
        self.read().contains(&normalize_label(label))
    }

    pub(crate) fn any(&self) -> bool {
        !self.read().is_empty()
    }
}

/// What a rewriter wants done with one note link.
pub(crate) enum NoteLinkEdit {
    Keep,
    /// Point the link at this path (decoded, `.md` included). The anchor, the
    /// title and the link text stay as written.
    Retarget(String),
}

/// Apply `decide` to every Markdown note link in `content`, leaving every
/// byte it does not name as it was.
///
/// A reference-style link is rewritten through its definition line, so every
/// use follows.
pub(crate) fn rewrite_note_links(
    content: &str,
    mut decide: impl FnMut(&NoteLinkTarget) -> NoteLinkEdit,
) -> String {
    let links = scan_markdown_links(content);
    let body_at = frontmatter_length(content);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for link in &links {
        let destination = match link {
            MarkdownLink::Inline { destination, .. }
            | MarkdownLink::Definition { destination, .. } => destination,
            MarkdownLink::Reference { .. } | MarkdownLink::Image { .. } => continue,
        };
        let raw = &content[destination.span.clone()];
        let Some(target) = note_link_target(raw) else {
            continue;
        };
        match decide(&target) {
            NoteLinkEdit::Keep => {}
            NoteLinkEdit::Retarget(path) => {
                let start = destination.span.start;
                let encode = if start < body_at {
                    encode_property_link_path
                } else {
                    encode_link_path
                };
                edits.push((
                    start..start + target.raw_path_len,
                    encode(&path, destination.angle),
                ));
            }
        }
    }
    if edits.is_empty() {
        return content.to_string();
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(content.len());
    let mut cursor = 0usize;
    for (range, replacement) in edits {
        if range.start < cursor {
            continue;
        }
        out.push_str(&content[cursor..range.start]);
        out.push_str(&replacement);
        cursor = range.end;
    }
    out.push_str(&content[cursor..]);
    out
}

/// What names the file in a [`FileDestination`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DestinationSyntax {
    /// `[text](file.pdf)`.
    Link,
    /// `![](file.png)`.
    Image,
    /// `[label]: file.png`.
    Definition,
}

/// A Markdown destination that may name a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDestination {
    pub(crate) destination: LinkDestination,
    pub(crate) syntax: DestinationSyntax,
    pub(crate) in_properties: bool,
}

/// Every destination in `content` that may name a file, in order: those of links,
/// pictures and definitions, outside code. Two can overlap.
///
/// It is looser than [`scan_markdown_links`]. What stands behind a destination
/// need only hold a `)`, so a title in a form only some renderers know does no
/// harm, and a link in the text of another or of a picture counts.
pub(crate) fn file_destinations(content: &str) -> Vec<FileDestination> {
    let mut found = Vec::new();
    for paragraph in read_paragraphs(content).0 {
        paragraph.file_destinations(&mut found);
    }
    found.sort_by_key(|file| file.destination.span.start);
    found
}

/// The path a destination, or the part of it before its suffix, stands for:
/// Markdown's backslash escapes and then `%XX` taken out.
pub(crate) fn decode_destination(raw: &str) -> String {
    percent_decode(&unescape_backslashes(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destinations(content: &str) -> Vec<&str> {
        note_link_destinations(content)
    }

    #[test]
    fn recognises_inline_angle_and_reference_note_links() {
        let content = concat!(
            "See [a](../20-projects/Beacon%20Launch.md) and [b](<../x/Two Words.md>).\n",
            "Then [c][plan] and [plan].\n",
            "\n",
            "[plan]: /20-projects/Plan.md \"The plan\"\n",
        );
        assert_eq!(
            destinations(content),
            vec![
                "../20-projects/Beacon%20Launch.md",
                "../x/Two Words.md",
                "/20-projects/Plan.md",
            ]
        );
    }

    #[test]
    fn ignores_non_note_targets_images_code_and_wikilinks() {
        let content = concat!(
            "[pdf](report.pdf) [video](clip.mp4) [web](https://example.com/a.md)\n",
            "![img](Note.md) `[code](Note.md)` [[Note.md]] [mail](mailto:x.md)\n",
            "```\n[fenced](Note.md)\n```\n",
            "[unused]: Other.md\n",
            "[proto](//host/a.md) [bare](.md)\n",
        );
        assert!(destinations(content).is_empty());
    }

    /// #970.
    #[test]
    fn a_definition_counts_behind_the_marks_of_a_quote_or_a_list_item() {
        let content = "> [a] [b] [c] [d]\n>\n> [a]: A.md\n\n- [b]: B.md\n\n  1. x\n\n     [c]: C.md\n\n\
                       > ```\n> [d]: D.md\n> [e](E.md)\n> ```\n\n    [d]: F.md\n";
        assert_eq!(destinations(content), ["A.md", "B.md", "C.md"]);
        let out = rewrite_note_links(content, |_| NoteLinkEdit::Retarget("New.md".into()));
        assert_eq!(
            out,
            content
                .replace("]: A.md", "]: New.md")
                .replace("]: B.md", "]: New.md")
                .replace("]: C.md", "]: New.md")
        );
    }

    #[test]
    fn a_backtick_that_nothing_closes_hides_no_link() {
        assert_eq!(
            destinations("[a](A.md) ` [b](B.md)\n[c](C.md)\n"),
            vec!["A.md", "B.md", "C.md"]
        );
    }

    #[test]
    fn anchor_is_not_part_of_the_path() {
        let target = note_link_target("Install.md#First%20Run").expect("note link");
        assert_eq!(target.path, "Install.md");
        assert_eq!(target.raw_path_len, "Install.md".len());
        assert!(note_link_target("Install#x.md").is_none());
    }

    /// A note's extension counts in any case (#637), so a link to one does too
    /// (#675).
    #[test]
    fn a_note_link_ends_md_in_any_case() {
        for raw in ["Upper.MD", "a/Mixed.Md#top", "b/Low.mD"] {
            assert!(note_link_target(raw).is_some(), "{raw}");
        }
        assert!(note_link_target(".MD").is_none());
        assert!(note_link_target("Note.MDX").is_none());
    }

    #[test]
    fn percent_decoding_keeps_a_bare_percent_literal() {
        assert_eq!(percent_decode("Save%2020%%20now.md"), "Save 20% now.md");
        assert_eq!(percent_decode("Caf%C3%A9.md"), "Café.md");
        assert_eq!(percent_decode("100%.md"), "100%.md");
        assert_eq!(percent_decode("%FF.md"), "%FF.md");
    }

    #[test]
    fn encoding_escapes_only_what_breaks_a_link() {
        assert_eq!(
            encode_link_path("../a b/Save 20% (v2) [x].md", false),
            "../a%20b/Save%2020%25%20%28v2%29%20%5Bx%5D.md"
        );
        assert_eq!(encode_link_path("Café/日本語.md", false), "Café/日本語.md");
        assert_eq!(encode_link_path("a b/50%.md", true), "a b/50%25.md");
        // A `?` would end the path to a file.
        assert_eq!(encode_link_path("why?.md", false), "why%3F.md");
        assert_eq!(percent_decode("why%3F.md"), "why?.md");
        assert_eq!(
            encode_link_path("a|b/<c>/10:30.md", false),
            "a%7Cb/%3Cc%3E/10:30.md"
        );
        assert_eq!(encode_link_path("Re: x/a.md", true), "Re%3A x/a.md");
    }

    #[test]
    fn rewrite_retargets_the_path_and_keeps_text_anchor_and_title() {
        let content = "x [see the plan](Old%20Name.md#Top \"t\") y\n";
        let out = rewrite_note_links(content, |_| NoteLinkEdit::Retarget("New Name.md".into()));
        assert_eq!(out, "x [see the plan](New%20Name.md#Top \"t\") y\n");
    }

    #[test]
    fn relative_note_path_climbs_and_descends() {
        assert_eq!(
            relative_note_path("00-inbox", "20-projects/Beacon", "md"),
            "../20-projects/Beacon.md"
        );
        assert_eq!(relative_note_path("a", "a/Plan", "md"), "Plan.md");
        assert_eq!(relative_note_path("", "a/Plan", "MD"), "a/Plan.MD");
    }

    /// The page's own parser gives each answer, in `markdownLinks.test.ts`.
    #[test]
    fn reads_the_links_the_page_draws() {
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            markdown: String,
            links: Vec<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../frontend/src/components/note-page/markdownLinks.cases.json"
        ))
        .expect("the shared cases");
        for case in cases {
            let mut found = destinations(&case.markdown);
            found.sort_unstable();
            assert_eq!(found, case.links, "{}", case.name);
        }
    }
}
