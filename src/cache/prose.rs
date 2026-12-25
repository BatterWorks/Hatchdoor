//! Which lines of a note are prose and which are code, read as the web app's
//! Markdown parser reads them: a fence or an indented block counts wherever it
//! sits, in a quote, a callout or a list item too (#970).
//!
//! The link graph, the tag reader and every rewriter of links or tags read their
//! lines here, so what counts as a link or a tag and what a write is willing to
//! edit cannot drift apart. HTML
//! and math blocks are not known here: their lines count as prose.

use super::parse::parse_fence_marker;

/// One line of a note.
pub(crate) struct ContentLine<'a> {
    /// Where the line starts in the content.
    pub(crate) offset: usize,
    /// The line without its ending.
    pub(crate) text: &'a str,
    pub(crate) ending: &'a str,
    /// Where the line's own text begins, past the marks of the quotes, callouts
    /// and list items it sits in, or `None` for a line of a code block, its
    /// fences included. Text indented too far to begin a block keeps that
    /// indentation.
    pub(crate) prose: Option<usize>,
    /// Whether the line carries on the paragraph the line above is part of.
    pub(crate) carries_on: bool,
    /// Whether the line belongs to the frontmatter block, which is YAML.
    pub(crate) in_properties: bool,
}

/// Every line of `content`, in order. The frontmatter block counts as prose.
pub(crate) fn content_lines(content: &str) -> impl Iterator<Item = ContentLine<'_>> {
    let body_at = frontmatter_length(content);
    let mut blocks = Blocks::default();
    let mut next_offset = 0usize;
    content.split_inclusive('\n').map(move |raw| {
        let offset = next_offset;
        next_offset += raw.len();
        let text = raw.strip_suffix('\n').unwrap_or(raw);
        let text = text.strip_suffix('\r').unwrap_or(text);
        let in_properties = offset < body_at;
        let prose = if in_properties {
            Some(0)
        } else {
            // A byte order mark is not part of the first line's text.
            let line = text.trim_start_matches('\u{feff}');
            let mark = if offset == 0 {
                text.len() - line.len()
            } else {
                0
            };
            blocks.read(&text[mark..]).map(|at| at + mark)
        };
        ContentLine {
            carries_on: !in_properties && blocks.carried_on,
            offset,
            text,
            ending: &raw[text.len()..],
            prose,
            in_properties,
        }
    })
}

/// How many bytes at the start of `content` are its frontmatter block, both
/// `---` lines included. A note can open with a `---` that is only a rule, so
/// what stands under it has to read as properties, to the web app
/// (`parseFrontmatter`) or as YAML.
pub(crate) fn frontmatter_length(content: &str) -> usize {
    let mut lines = content.split_inclusive('\n');
    let Some(opening) = lines.next() else {
        return 0;
    };
    if opening.trim_start_matches('\u{feff}').trim() != "---" {
        return 0;
    }
    let mut end = opening.len();
    for line in lines {
        if line.trim() == "---" {
            let header = &content[opening.len()..end];
            let is_properties = reads_as_properties(header)
                || serde_yaml_ng::from_str::<serde_yaml_ng::Mapping>(header).is_ok();
            return if is_properties { end + line.len() } else { 0 };
        }
        end += line.len();
    }
    0
}

/// The web app's own test, `looksLikeFrontmatterHeader`.
fn reads_as_properties(header: &str) -> bool {
    let mut has_property = false;
    let mut list_allowed = false;
    for line in header.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line
            .strip_prefix('-')
            .is_some_and(|rest| rest.starts_with([' ', '\t']))
        {
            if !list_allowed {
                return false;
            }
        } else if line.find(':').is_some_and(|colon| colon > 0) {
            has_property = true;
            list_allowed = line.ends_with(':');
        } else {
            return false;
        }
    }
    has_property
}

/// A block that holds other blocks.
enum Container {
    Quote,
    /// A list item or a footnote, whose lines are indented by `width` columns.
    Item {
        width: usize,
        start: ItemStart,
    },
}

/// A list item with nothing beside its mark ends at a blank line right under
/// it.
#[derive(Clone, Copy, PartialEq)]
enum ItemStart {
    Filled,
    Empty,
    EmptyThenBlank,
}

/// The blocks open after the lines read so far.
#[derive(Default)]
struct Blocks {
    containers: Vec<Container>,
    /// The marker and length of the fence that opened the code block we are
    /// in, which belongs to the innermost container.
    fence: Option<(u8, usize)>,
    /// Whether the next line can carry a paragraph on. Such a line is text
    /// however far it is indented.
    paragraph: bool,
    /// Whether the last line did carry one on.
    carried_on: bool,
    /// Whether the last line was one of an indented code block.
    indented_code: bool,
}

impl Blocks {
    /// Take in the next line, and answer [`ContentLine::prose`] for it.
    fn read(&mut self, line: &str) -> Option<usize> {
        self.carried_on = false;
        let mut cursor = Cursor::new(line);
        let mut inside = self
            .containers
            .iter_mut()
            .position(|container| !cursor.continues(container))
            .unwrap_or(self.containers.len());
        let continues_all = inside == self.containers.len();
        if let Some((marker, length)) = self.fence {
            if continues_all {
                let rest = cursor.rest();
                let closes = cursor.indent() < 4
                    && parse_fence_marker(rest).is_some_and(|(close, close_length)| {
                        close == marker
                            && close_length >= length
                            && rest[close_length..].trim().is_empty()
                    });
                if closes {
                    self.fence = None;
                }
                return None;
            }
            self.fence = None;
        }

        // The web app's parser asks this once a line, for every mark on it.
        let under_text = continues_all && (self.paragraph || self.indented_code);
        self.indented_code = false;
        let mut opened_here = false;
        loop {
            let indent = cursor.indent();
            let rest = cursor.rest();
            if rest.is_empty() {
                self.containers.truncate(inside);
                self.paragraph = false;
                return Some(line.len());
            }
            let carries_on = self.paragraph && !opened_here;
            if indent >= 4 {
                if carries_on {
                    self.carried_on = true;
                    return Some(cursor.at);
                }
                self.containers.truncate(inside);
                self.indented_code = true;
                return None;
            }
            if let Some(container) = cursor.open_container(under_text) {
                self.containers.truncate(inside);
                self.containers.push(container);
                inside += 1;
                self.paragraph = false;
                opened_here = true;
                continue;
            }
            let text_at = line.len() - rest.len();
            if let Some(fence) = opening_fence(rest) {
                self.containers.truncate(inside);
                self.fence = Some(fence);
                self.paragraph = false;
                return None;
            }
            let ends_paragraph = is_heading(rest)
                || is_thematic_break(rest)
                || (carries_on && continues_all && is_heading_underline(rest));
            // Text right under a quote or a list item belongs to its last
            // paragraph, with no mark needed.
            if ends_paragraph || !carries_on {
                self.containers.truncate(inside);
            }
            self.paragraph = !ends_paragraph;
            self.carried_on = carries_on && !ends_paragraph;
            return Some(text_at);
        }
    }
}

/// The marker and length of the code fence `text` opens. One that holds a
/// backtick after its backticks is inline code instead.
fn opening_fence(text: &str) -> Option<(u8, usize)> {
    parse_fence_marker(text)
        .filter(|&(marker, length)| marker != b'`' || !text[length..].contains('`'))
}

fn is_heading(text: &str) -> bool {
    let after = text.trim_start_matches('#');
    (1..=6).contains(&(text.len() - after.len()))
        && (after.is_empty() || after.starts_with([' ', '\t']))
}

fn is_heading_underline(text: &str) -> bool {
    let text = text.trim_end();
    text.bytes().all(|byte| byte == b'=') || text.bytes().all(|byte| byte == b'-')
}

fn is_thematic_break(text: &str) -> bool {
    let mut marks = text.chars().filter(|c| !matches!(c, ' ' | '\t'));
    let Some(first @ ('-' | '*' | '_')) = marks.next() else {
        return false;
    };
    let mut count = 1usize;
    marks.all(|mark| {
        count += 1;
        mark == first
    }) && count >= 3
}

/// A place in a line, counted in columns, since a tab can stand for the
/// indentation of a list item and the start of its text at once.
struct Cursor<'a> {
    line: &'a str,
    at: usize,
    column: usize,
    /// Columns of the tab just before `at` that no container took.
    spare: usize,
}

impl<'a> Cursor<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            line,
            at: 0,
            column: 0,
            spare: 0,
        }
    }

    /// How many columns of white space come next.
    fn indent(&self) -> usize {
        let mut column = self.column + self.spare;
        for byte in self.line[self.at..].bytes() {
            match byte {
                b' ' => column += 1,
                b'\t' => column += 4 - column % 4,
                _ => break,
            }
        }
        column - self.column
    }

    /// What follows the white space that comes next, empty on a blank line.
    fn rest(&self) -> &'a str {
        self.line[self.at..].trim_start_matches([' ', '\t'])
    }

    fn skip_columns(&mut self, mut columns: usize) {
        while columns > 0 {
            if self.spare == 0 {
                self.spare = match self.line.as_bytes().get(self.at) {
                    Some(b'\t') => 4 - self.column % 4,
                    Some(_) => 1,
                    None => return,
                };
                self.at += 1;
            }
            let taken = columns.min(self.spare);
            self.spare -= taken;
            self.column += taken;
            columns -= taken;
        }
    }

    /// Step past the marks that keep `container` open, if they are here.
    fn continues(&mut self, container: &mut Container) -> bool {
        match container {
            Container::Quote => self.skip_quote_mark(),
            Container::Item { start, .. } if self.rest().is_empty() => {
                if *start == ItemStart::Empty {
                    *start = ItemStart::EmptyThenBlank;
                }
                true
            }
            Container::Item { width, start } => {
                let inside = *start != ItemStart::EmptyThenBlank && self.indent() >= *width;
                if inside {
                    *start = ItemStart::Filled;
                    self.skip_columns(*width);
                }
                inside
            }
        }
    }

    fn skip_quote_mark(&mut self) -> bool {
        let indent = self.indent();
        let quoted = indent < 4 && self.rest().starts_with('>');
        if quoted {
            self.skip_columns(indent + 1);
            if self.indent() > 0 {
                self.skip_columns(1);
            }
        }
        quoted
    }

    /// Step past the mark of a quote, a list item or a footnote that begins
    /// here. Only some list items may begin right under text.
    fn open_container(&mut self, under_text: bool) -> Option<Container> {
        if self.skip_quote_mark() {
            return Some(Container::Quote);
        }
        let rest = self.rest();
        if let Some(label) = rest.strip_prefix("[^")
            && let Some(end) = label.find(']')
            && end > 0
            && !label[..end].contains([' ', '\t', '['])
            && label[end..].starts_with("]:")
        {
            self.skip_columns(self.indent());
            self.at += "[^".len() + end + "]:".len();
            self.column += "[^]:".len() + label[..end].chars().count();
            // White space after the mark never begins an indented block.
            self.skip_columns(self.indent());
            return Some(Container::Item {
                width: 4,
                start: ItemStart::Filled,
            });
        }
        if is_thematic_break(rest) {
            return None;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let marker = match (digits, rest.as_bytes().get(digits)) {
            (0, Some(b'-' | b'*' | b'+')) => 1,
            (1..=9, Some(b'.' | b')')) => digits + 1,
            _ => return None,
        };
        let after = &rest[marker..];
        let empty = after.trim_matches([' ', '\t']).is_empty();
        if !after.is_empty() && !after.starts_with([' ', '\t']) {
            return None;
        }
        if under_text && (empty || (digits > 0 && rest[..digits].parse() != Ok(1u32))) {
            return None;
        }
        let mut width = self.indent() + marker;
        self.skip_columns(width);
        // More than four columns is one, and then indented code.
        let gap = if empty || self.indent() > 4 {
            1
        } else {
            self.indent()
        };
        self.skip_columns(gap);
        width += gap;
        Some(Container::Item {
            width,
            start: if empty {
                ItemStart::Empty
            } else {
                ItemStart::Filled
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line as `code`, or as what is left of it past its marks.
    fn read(content: &str) -> Vec<&str> {
        content_lines(content)
            .map(|line| line.prose.map_or("code", |at| &line.text[at..]))
            .collect()
    }

    #[test]
    fn a_fence_counts_in_a_quote_a_callout_and_a_list_item() {
        assert_eq!(
            read("> [!note]\n> ```\n> a\n> ```\n> b\n- x\n\n  ~~~js\n  a\n\n  ~~~\n  b\n"),
            [
                "[!note]", "code", "code", "code", "b", "x", "", "code", "code", "code", "code",
                "b"
            ]
        );
        assert_eq!(
            read("> ```\n> a\nout\n- ```\n  a\nout"),
            ["code", "code", "out", "code", "code", "out"],
            "a fence ends with the block it sits in"
        );
    }

    #[test]
    fn only_a_bare_fence_closes_and_a_backtick_after_one_makes_it_inline_code() {
        assert_eq!(
            read("````\n```\n```` js\n````\nb\n```a``` c\nd"),
            ["code", "code", "code", "code", "b", "```a``` c", "d"]
        );
    }

    #[test]
    fn an_indented_block_is_code_unless_it_carries_text_on() {
        assert_eq!(
            read("    a\ntext\n    b\n\n    c\n\td\n# h\n    e\n>     f\n> g\n"),
            [
                "code", "text", "    b", "", "code", "code", "# h", "code", "code", "g"
            ]
        );
        assert_eq!(
            read("- a\n    - b\n\n        c\n\n            d\n\n1. x\n\n   y\n\n       z"),
            ["a", "b", "", "c", "", "code", "", "x", "", "y", "", "code"]
        );
        assert_eq!(
            read("-\ta\n\n\tb\n\n\t\tc\n\n[^1]:      n\n\n    m"),
            ["a", "", "b", "", "code", "", "n", "", "m"]
        );
        assert_eq!(
            read("a\n2) ```\nb\n1. ```\n   c"),
            ["a", "2) ```", "b", "code", "code"],
            "only a list that starts at one begins right under text"
        );
        assert_eq!(
            read("-\n\n    a\n\n-\n  b\n\n  c"),
            ["", "", "code", "", "", "b", "", "c"]
        );
    }

    #[test]
    fn the_frontmatter_block_is_prose() {
        assert_eq!(
            read("---\na: |\n\n    [[x]]\n---\n    b"),
            ["---", "a: |", "", "    [[x]]", "---", "code"]
        );
    }

    #[test]
    fn a_rule_at_the_top_opens_no_frontmatter() {
        assert_eq!(
            read("---\nIntro\n\n```yaml\n---\na: 1\n---\n```\n\nb"),
            [
                "---", "Intro", "", "code", "code", "code", "code", "code", "", "b"
            ]
        );
        assert_eq!(
            read("\u{feff}```\na\n```\nb"),
            ["code", "code", "code", "b"]
        );
        assert_eq!(read("\u{feff}[a]: b.md"), ["[a]: b.md"]);
        assert_eq!(
            read("\u{feff}---\ntags:\n  - a\n---\n    b"),
            ["\u{feff}---", "tags:", "  - a", "---", "code"]
        );
    }

    #[test]
    fn a_line_keeps_its_offset_and_its_ending() {
        let content = "a\r\n> b\nc";
        let lines: Vec<_> = content_lines(content)
            .map(|line| (line.offset, line.text, line.ending))
            .collect();
        assert_eq!(lines, [(0, "a", "\r\n"), (3, "> b", "\n"), (7, "c", "")]);
    }
}
