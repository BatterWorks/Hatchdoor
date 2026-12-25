use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use unicode_normalization::UnicodeNormalization;

use super::prose::content_lines;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSnapshot {
    pub mtime_ns: i64,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontmatterMetadata {
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub properties: serde_json::Map<String, serde_json::Value>,
}

pub fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

pub fn file_snapshot(path: &Path) -> Result<FileSnapshot, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("failed reading metadata for '{}': {error}", path.display()))?;
    let modified = metadata.modified().map_err(|error| {
        format!(
            "failed reading modified time for '{}': {error}",
            path.display()
        )
    })?;
    let mtime_ns = modified
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or_default();
    let size_bytes = metadata.len().min(i64::MAX as u64) as i64;

    Ok(FileSnapshot {
        mtime_ns,
        size_bytes,
    })
}

pub fn content_hash(content: &str) -> String {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let mut hash = FNV_OFFSET;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }

    format!("fnv1a64:{hash:016x}")
}

pub fn extract_tags(content: &str) -> HashSet<String> {
    let mut tags = HashSet::new();
    let (frontmatter, _) = split_frontmatter(content);
    match parse_frontmatter_metadata(content) {
        Ok(metadata) => tags.extend(metadata.tags),
        Err(_) => extract_frontmatter_tags(frontmatter, &mut tags),
    }
    extract_inline_tags(content, &mut tags);
    tags
}

pub(crate) fn validate_frontmatter_size(frontmatter: &str) -> Result<(), String> {
    const MAX_FRONTMATTER_BYTES: usize = 16 * 1024;
    if frontmatter.len() > MAX_FRONTMATTER_BYTES {
        Err(format!("frontmatter exceeds {MAX_FRONTMATTER_BYTES} bytes"))
    } else {
        Ok(())
    }
}

pub fn parse_frontmatter_metadata(content: &str) -> Result<FrontmatterMetadata, String> {
    let (frontmatter, _) = split_frontmatter(content);
    validate_frontmatter_size(frontmatter)?;
    if let Some(start) = frontmatter_start(content)
        && frontmatter_span(content).is_none()
        && !content[start..]
            .lines()
            .next()
            .is_some_and(|line| line.trim() == "---")
    {
        return Err("frontmatter has no closing delimiter".to_string());
    }
    if frontmatter.trim().is_empty() {
        return Ok(FrontmatterMetadata::default());
    }

    let value: serde_json::Value = serde_yaml_ng::from_str(frontmatter)
        .map_err(|error| format!("invalid YAML frontmatter: {error}"))?;
    let mut properties = match value {
        serde_json::Value::Null => serde_json::Map::new(),
        serde_json::Value::Object(properties) => properties,
        _ => return Err("YAML frontmatter must be a mapping".to_string()),
    };
    let tags = properties
        .remove("tags")
        .map(normalized_tags)
        .unwrap_or_default();
    let aliases = properties
        .remove("aliases")
        .map(string_values)
        .unwrap_or_default();

    Ok(FrontmatterMetadata {
        tags,
        aliases,
        properties,
    })
}

fn normalized_tags(value: serde_json::Value) -> Vec<String> {
    let mut tags = string_values(value)
        .into_iter()
        .filter_map(|tag| {
            let normalized = tag.trim().trim_start_matches('#').to_lowercase();
            (!normalized.is_empty()).then_some(normalized)
        })
        .collect::<Vec<_>>();
    tags.sort();
    tags.dedup();
    tags
}

fn string_values(value: serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(value) => vec![value],
        serde_json::Value::Array(values) => values
            .into_iter()
            .filter_map(|value| value.as_str().map(ToOwned::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

fn split_frontmatter(content: &str) -> (&str, &str) {
    match frontmatter_span(content) {
        Some((start, end)) => (&content[start..end], content.get(end + 4..).unwrap_or("")),
        None => ("", content),
    }
}

/// Byte range `[start, end)` of one leading frontmatter block's *inner* text
/// (between `---\n` and the next `\n---`), or `None` when the content has no
/// frontmatter block. The shared write layer uses the same span so its
/// frontmatter merge rewrites exactly this region and leaves every other
/// byte of the note untouched.
pub(crate) fn frontmatter_span(content: &str) -> Option<(usize, usize)> {
    let start = frontmatter_start(content)?;
    let rest = &content[start..];
    let end = start + rest.find("\n---")?;
    Some((start, end))
}

fn frontmatter_start(content: &str) -> Option<usize> {
    let opening = content.split('\n').next()?;
    if opening.strip_prefix('\u{feff}').unwrap_or(opening).trim() != "---" {
        return None;
    }
    Some(opening.len() + usize::from(opening.len() < content.len()))
}

fn extract_frontmatter_tags(frontmatter: &str, tags: &mut HashSet<String>) {
    // Find a line starting with "tags:"
    let mut in_tags = false;
    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("tags:") {
            in_tags = true;
            // Inline array form: tags: [a, b, c]
            let rest = rest.trim();
            if rest.starts_with('[') {
                let inner = rest.trim_matches(|c| c == '[' || c == ']');
                for item in inner.split(',') {
                    push_tag(item.trim().trim_matches('"').trim_matches('\''), tags);
                }
                in_tags = false; // inline array is self-contained
            }
            // else: block sequence follows on subsequent lines
        } else if in_tags {
            // Block sequence item: "  - tagname"
            if let Some(item) = trimmed.strip_prefix("- ") {
                push_tag(item.trim().trim_matches('"').trim_matches('\''), tags);
            } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
                // Hit a non-list line — tags block is over
                in_tags = false;
            }
        }
    }
}

/// The leading run of tag characters in `raw` — the text that actually gets
/// stored as a tag. Everything from the first character outside the tag
/// charset onwards is dropped.
fn tag_candidate(raw: &str) -> String {
    raw.chars().take_while(|ch| is_tag_char(*ch)).collect()
}

/// Whether `ch` may appear in a tag: a letter, a digit, `-`, `_`, or the `/`
/// that separates a tag's segments. The tag rename validates the names it is
/// given with this, so it cannot accept a tag the index would cut short.
pub(crate) fn is_tag_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/')
}

fn push_tag(raw: &str, tags: &mut HashSet<String>) {
    let cleaned = tag_candidate(raw);
    if !cleaned.is_empty() {
        tags.insert(cleaned.to_lowercase());
    }
}

/// One inline tag in a note's body: its text as written, without the `#`, and
/// the byte range that text occupies in the whole note.
///
/// `range` is `None` when no single run of the note spells the tag. The only
/// way that happens is an inline code span inside the tag's characters: the
/// indexer reads prose with code spans removed, so `#a/`x`b` is the tag `a/b`,
/// but nothing in the file can be replaced to change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlineTag {
    pub(crate) text: String,
    pub(crate) range: Option<std::ops::Range<usize>>,
}

/// Every inline tag in `content`'s body, in order, by the rule the indexer
/// stores tags with. The tag rename edits what this returns, so the two cannot
/// disagree about what a tag is (#242).
pub(crate) fn inline_tags(content: &str) -> Vec<InlineTag> {
    let (_, body) = split_frontmatter(content);
    let body_start = content.len() - body.len();
    let mut found = Vec::new();
    for line in content_lines(content) {
        let line_end = line.offset + line.text.len();
        if line.prose.is_none() || line_end <= body_start {
            continue;
        }
        let from = body_start.max(line.offset);
        let line = strip_inline_code_segments(&line.text[from - line.offset..], from);
        for token in line.text.split_whitespace() {
            let token = token.trim_matches(|ch: char| {
                matches!(
                    ch,
                    ',' | '.' | ';' | ':' | '!' | '?' | ')' | '(' | '[' | ']' | '{' | '}'
                )
            });
            let Some(tag) = token.strip_prefix('#') else {
                continue;
            };
            // The namespace check has to run against the candidate that will be
            // stored, not the raw whitespace token. A citation written as
            // `#1177](https://example.com/x/1177)` is one token whose slash comes
            // from the URL, and truncation drops it again before the tag is
            // inserted — so the two used to disagree and a bare number got
            // indexed (issue #248).
            let candidate = tag_candidate(tag);
            // Inline tags must be namespaced (e.g. #area/health), not free-form words or bare numbers.
            let slash = candidate.find('/');
            if !slash.is_some_and(|pos| pos > 0 && pos < candidate.len() - 1) {
                continue;
            }
            // `tag` is a slice of `line.text`, so its address says where it starts.
            let start = tag.as_ptr() as usize - line.text.as_ptr() as usize;
            let end = start + candidate.len();
            let first = line.origins[start];
            let last = line.origins[end - 1];
            let range = (last + 1 - first == end - start).then(|| first..last + 1);
            found.push(InlineTag {
                text: candidate,
                range,
            });
        }
    }
    found
}

fn extract_inline_tags(content: &str, tags: &mut HashSet<String>) {
    for tag in inline_tags(content) {
        tags.insert(tag.text.to_lowercase());
    }
}

/// Visit every line of `content` that Markdown renders as prose: code blocks
/// are skipped whole and inline code spans are blanked out of the lines that
/// survive.
///
/// Shared with the Vault link reader and the asset-reference rewriter so that
/// what the link graph reads as prose and what a rewrite is willing to edit cannot
/// drift apart. [`inline_tags`] reads the same lines, and needs their offsets too.
pub(crate) fn for_non_code_line<F>(content: &str, mut visit: F)
where
    F: FnMut(&str),
{
    for line in content_lines(content) {
        if line.prose.is_some() {
            visit(&strip_inline_code_segments(line.text, line.offset).text);
        }
    }
}

/// One prose line with its inline code spans removed, and, for every byte of
/// `text`, the offset in the scanned content that byte was copied from.
struct ProseLine {
    text: String,
    origins: Vec<usize>,
}

/// `line` with every inline code span removed, backticks included. `offset` is
/// where `line` starts in the content being scanned.
fn strip_inline_code_segments(line: &str, offset: usize) -> ProseLine {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut out = ProseLine {
        text: String::with_capacity(line.len()),
        origins: Vec::with_capacity(line.len()),
    };
    let mut idx = 0usize;
    let mut inline_marker_len = 0usize;
    while idx < chars.len() {
        if chars[idx].1 == '`' {
            let mut marker_len = 1usize;
            while idx + marker_len < chars.len() && chars[idx + marker_len].1 == '`' {
                marker_len += 1;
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
            let (at, ch) = chars[idx];
            out.text.push(ch);
            out.origins
                .extend((0..ch.len_utf8()).map(|byte| offset + at + byte));
        }
        idx += 1;
    }
    out
}

/// The fence character and its run length when `trimmed_line` opens or closes a
/// fenced code block, otherwise `None`.
pub(crate) fn parse_fence_marker(trimmed_line: &str) -> Option<(u8, usize)> {
    let bytes = trimmed_line.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let marker = bytes[0];
    if marker != b'`' && marker != b'~' {
        return None;
    }

    let mut len = 1usize;
    while len < bytes.len() && bytes[len] == marker {
        len += 1;
    }

    if len >= 3 { Some((marker, len)) } else { None }
}

pub fn build_fts_query(input: &str) -> Option<String> {
    let tokens = fts_query_terms(input)
        .into_iter()
        .map(|token| {
            let (phrase, prefix) = super::keyword::keyword_query_phrase(&token);
            let star = if prefix { "*" } else { "" };
            format!("\"{}\"{star}", phrase.replace('"', "\"\""))
        })
        .collect::<Vec<_>>();

    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

/// Keyword work is bounded before SQLite sees it. Keep first-occurrence order
/// so the compact snippet uses exactly the terms the query searches. The
/// query is NFC-normalised before it is split, a Thai mark stays inside its
/// term, and a CJK, kana, Hangul or Thai term keeps at most 24 characters,
/// because the keyword index reads text the same way (#634).
pub fn fts_query_terms(input: &str) -> Vec<String> {
    const MAX_QUERY_BYTES: usize = 8 * 1024;
    const MAX_QUERY_TERMS: usize = 64;
    let mut end = input.len().min(MAX_QUERY_BYTES);
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut seen = HashSet::new();
    input[..end]
        .nfc()
        .collect::<String>()
        .split(|ch: char| {
            !(ch.is_alphanumeric() || ch == '_' || ch == '-' || super::keyword::is_bigram_char(ch))
        })
        .filter(|token| !token.is_empty())
        .map(|token| super::keyword::bounded_query_term(token).to_owned())
        .filter(|token| seen.insert(token.to_lowercase()))
        .take(MAX_QUERY_TERMS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_and_thai_terms_become_pair_phrases() {
        assert_eq!(
            build_fts_query("日本語 本 notes").as_deref(),
            Some("\"日本 本語\" OR \"本\"* OR \"notes\"")
        );
        assert_eq!(fts_query_terms("ที่นี่ ok"), ["ที่นี่", "ok"]);
        let decomposed = "한국어".nfd().collect::<String>();
        assert_eq!(fts_query_terms(&decomposed), ["한국어"]);
        // Composed before splitting, so a decomposed accent stays in its word.
        assert_eq!(
            fts_query_terms("tie\u{302}\u{301}ng Việt"),
            ["tiếng", "Việt"]
        );
    }

    #[test]
    fn repeated_keyword_terms_are_searched_once() {
        assert_eq!(
            build_fts_query(&"word ".repeat(1_100)),
            Some("\"word\"".into())
        );
    }

    #[test]
    fn oversized_and_unclosed_frontmatter_is_invalid_but_text_is_untouched() {
        let content = format!("---\nx: {}\n---\nBody\n", "[".repeat(40_000));
        let before = std::time::Instant::now();
        let error = parse_frontmatter_metadata(&content).expect_err("reject before YAML parsing");
        assert!(error.contains("16384"), "{error}");
        assert!(before.elapsed() < std::time::Duration::from_secs(1));
        assert!(parse_frontmatter_metadata("---\nx: [").is_err());
        assert!(parse_frontmatter_metadata("---\n---\n# Body").is_ok());
    }

    #[test]
    fn bom_frontmatter_has_metadata_and_offsets_into_the_original_text() {
        let content = "\u{feff}---\ntags: [bomtag]\n# YAML comment\n---\n# Body\n";
        assert_eq!(
            parse_frontmatter_metadata(content).unwrap().tags,
            ["bomtag"]
        );
        let (start, end) = frontmatter_span(content).expect("BOM frontmatter");
        assert_eq!(&content[..start], "\u{feff}---\n");
        assert_eq!(&content[start..end], "tags: [bomtag]\n# YAML comment");
        assert_eq!(
            crate::vault::NoteSections::scan(content).headings()[0].text(),
            "Body"
        );
    }

    #[test]
    fn keyword_terms_are_case_deduplicated_and_bounded_on_unicode_boundaries() {
        assert_eq!(fts_query_terms("Word word WORD café"), ["Word", "café"]);
        let many = (0..1_100)
            .map(|n| format!("term{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        let terms = fts_query_terms(&many);
        assert_eq!(terms.len(), 64);
        assert_eq!(terms.last().unwrap(), "term63");
        let unicode = format!("{}é tail", "x".repeat(8_191));
        assert_eq!(fts_query_terms(&unicode), ["x".repeat(8_191)]);
    }

    #[test]
    fn extracts_tags_and_fts_query_tokens() {
        let tags = extract_tags("hello #topic/network #dns/network, ## no");
        assert!(tags.contains("topic/network"));
        assert!(tags.contains("dns/network"));
        assert_eq!(
            build_fts_query("réseau dns"),
            Some("\"réseau\" OR \"dns\"".to_string())
        );
    }

    #[test]
    fn frontmatter_scalar_types_survive_parsing_unchanged() {
        // The YAML parser is the one seam where a scalar can silently change
        // type — a quoted number becoming an integer, a date becoming a
        // timestamp object — and every later read and every write round-trip
        // inherits whatever it decides. Pin the decisions explicitly.
        let content = concat!(
            "---\n",
            "quoted_number: \"123\"\n",
            "bare_number: 123\n",
            "quoted_bool: \"true\"\n",
            "bare_bool: true\n",
            "float: 1.50\n",
            "date: 2026-08-29\n",
            "quoted_date: \"2026-08-29\"\n",
            "unicode: \"réseau — 日本語 🌱\"\n",
            "multiline: |\n",
            "  first line\n",
            "  second line\n",
            "folded: >\n",
            "  folded one\n",
            "  folded two\n",
            "empty_value:\n",
            "leading_zero: \"007\"\n",
            "---\n",
            "Body text.\n",
        );

        let metadata = parse_frontmatter_metadata(content).expect("valid frontmatter");
        let properties = &metadata.properties;

        assert_eq!(properties["quoted_number"], serde_json::json!("123"));
        assert_eq!(properties["bare_number"], serde_json::json!(123));
        assert_eq!(properties["quoted_bool"], serde_json::json!("true"));
        assert_eq!(properties["bare_bool"], serde_json::json!(true));
        assert_eq!(properties["float"], serde_json::json!(1.5));
        // Dates stay strings either way: nothing downstream expects a
        // timestamp type, and a silent conversion would rewrite the note.
        assert_eq!(properties["date"], serde_json::json!("2026-08-29"));
        assert_eq!(properties["quoted_date"], serde_json::json!("2026-08-29"));
        assert_eq!(
            properties["unicode"],
            serde_json::json!("réseau — 日本語 🌱")
        );
        assert_eq!(
            properties["multiline"],
            serde_json::json!("first line\nsecond line\n")
        );
        assert_eq!(
            properties["folded"],
            serde_json::json!("folded one folded two\n")
        );
        assert_eq!(properties["empty_value"], serde_json::Value::Null);
        assert_eq!(properties["leading_zero"], serde_json::json!("007"));
    }

    #[test]
    fn extracts_frontmatter_tags_inline_array() {
        let content = "---\ntags: [type/reference, topic/api, topic/foo-bar]\ncreated: 2026-01-01\n---\n\nBody text.";
        let tags = extract_tags(content);
        assert!(tags.contains("type/reference"), "missing type/reference");
        assert!(tags.contains("topic/api"), "missing topic/api");
        assert!(tags.contains("topic/foo-bar"), "missing topic/foo-bar");
    }

    #[test]
    fn extracts_frontmatter_tags_block_sequence() {
        let content =
            "---\ntags:\n  - programming\n  - philosophy\ncreated: 2026-01-01\n---\n\nBody text.";
        let tags = extract_tags(content);
        assert!(tags.contains("programming"), "missing programming");
        assert!(tags.contains("philosophy"), "missing philosophy");
    }

    #[test]
    fn extracts_single_scalar_frontmatter_tag() {
        let tags = extract_tags("---\ntags: Space/Hobby/SelfHosting\n---\nBody");
        assert_eq!(tags, HashSet::from(["space/hobby/selfhosting".to_string()]));
    }

    #[test]
    fn inline_hashtags_require_namespace() {
        let content = "---\ntags: [existing]\n---\n\nSome text with #area/health here but not #freeform or #1 or #0599.";
        let tags = extract_tags(content);
        assert!(tags.contains("existing"), "frontmatter tag preserved");
        assert!(
            tags.contains("area/health"),
            "namespaced inline tag accepted"
        );
        assert!(!tags.contains("freeform"), "free-form inline tag rejected");
        assert!(!tags.contains("1"), "numeric inline tag rejected");
        assert!(!tags.contains("0599"), "numeric inline tag rejected");
    }

    #[test]
    fn markdown_link_citation_numbers_are_not_inline_tags() {
        // `#1177](https://.../1177)` is one whitespace token, so the slash that
        // used to satisfy the namespace check came from the URL and was then
        // truncated away before the tag was stored (issue #248).
        let content = concat!(
            "See [ebusd discussion #1177](https://github.com/john30/ebusd/discussions/1177)\n",
            "and [thread #25433](https://example.com/t/25433) for details.\n",
        );
        let tags = extract_tags(content);
        assert!(!tags.contains("1177"), "citation number rejected");
        assert!(!tags.contains("25433"), "citation number rejected");
        assert!(tags.is_empty(), "no tag at all from citations: {tags:?}");
    }

    #[test]
    fn hashtags_inside_fenced_blocks_and_inline_code_are_not_tags() {
        let content = concat!(
            "Real #area/health in prose.\n",
            "\n",
            "```markdown\n",
            "#fenced/tag\n",
            "```\n",
            "\n",
            "~~~\n",
            "#tilde/tag\n",
            "~~~\n",
            "\n",
            "Documented as `#inline/tag` in a code span.\n",
        );
        let tags = extract_tags(content);
        assert!(tags.contains("area/health"), "prose tag still indexed");
        assert!(!tags.contains("fenced/tag"), "backtick-fenced tag skipped");
        assert!(!tags.contains("tilde/tag"), "tilde-fenced tag skipped");
        assert!(!tags.contains("inline/tag"), "inline code span skipped");
    }

    /// #982: code sits in quotes, lists and indented blocks too, as the page
    /// shows it.
    #[test]
    fn hashtags_in_a_code_block_anywhere_are_not_tags() {
        for (place, content) in [
            ("a quote", "> ```\n> #a/code\n> ```\n"),
            ("a callout", "> [!note] T\n> ~~~\n> #a/code\n> ~~~\n"),
            ("a quote in a quote", "> > ```\n> > #a/code\n> > ```\n"),
            ("a list item", "- ```\n  #a/code\n  ```\n"),
            ("a numbered item", "1. x\n\n   ```\n   #a/code\n   ```\n"),
            ("a footnote", "[^1]: x\n\n    ```\n    #a/code\n    ```\n"),
            ("an indented block", "\n    #a/code\n"),
            ("a tab", "\n\t#a/code\n"),
            ("an indented block in a quote", "> x\n>\n>     #a/code\n"),
            ("a fence", "```\n#a/code\n```\n"),
            (
                "a fence with a longer one's mark inside",
                "````\n```\n#a/code\n````\n",
            ),
            (
                "a fence a marked line does not close",
                "```\n``` x\n#a/code\n```\n",
            ),
            (
                "a block under frontmatter",
                "---\nstatus: x\n---\n    #a/code\n",
            ),
        ] {
            assert!(
                extract_tags(content).is_empty(),
                "{place}: {:?}",
                extract_tags(content)
            );
        }
    }

    #[test]
    fn hashtags_in_the_prose_of_any_block_are_tags() {
        for (place, content) in [
            ("a quote", "> #a/prose\n"),
            ("a list item", "- #a/prose\n"),
            ("a paragraph's indented line", "x\n    #a/prose\n"),
            ("a line after a quote's open fence", "> ```\n#a/prose\n"),
            ("inline code of three backticks", "```x``` y\n\n#a/prose\n"),
            (
                "a line after a quoted block",
                "> ```\n> #a/code\n> ```\n> #a/prose\n",
            ),
        ] {
            assert_eq!(
                extract_tags(content),
                HashSet::from(["a/prose".to_string()]),
                "{place}"
            );
        }
    }

    #[test]
    fn inline_tags_report_where_each_one_sits_in_the_whole_note() {
        let content = "---\ntags: [a]\n---\nSee #Area/Health, and `#code/tag` then #x/y.\r\n```\n#fenced/tag\n```\n#last/one";
        let found: Vec<(String, Option<&str>)> = inline_tags(content)
            .into_iter()
            .map(|tag| {
                let text = tag.range.map(|range| &content[range]);
                (tag.text, text)
            })
            .collect();
        assert_eq!(
            found,
            vec![
                ("Area/Health".to_string(), Some("Area/Health")),
                ("x/y".to_string(), Some("x/y")),
                ("last/one".to_string(), Some("last/one")),
            ]
        );
    }

    #[test]
    fn an_inline_tag_split_by_a_code_span_is_recognised_but_has_no_range() {
        // The indexer reads prose with code spans removed, so these characters
        // join into one tag. No single run of the note's text spells it, so
        // there is nothing an edit could replace.
        let tags = inline_tags("before #a/`code`b after");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].text, "a/b");
        assert_eq!(tags[0].range, None);
        assert!(extract_tags("before #a/`code`b after").contains("a/b"));
    }

    #[test]
    fn multi_segment_inline_tags_are_still_accepted() {
        let tags = extract_tags("nested #a/b/c here");
        assert!(tags.contains("a/b/c"), "multi-segment inline tag accepted");
    }

    #[test]
    fn parses_typed_frontmatter_properties_without_the_markdown_body() {
        let content = "---\ntags: [Space/Hobby, selfhosting]\naliases:\n  - Home Lab\nstatus: active\nreview-date: 2026-08-01\npriority: 2\npublished: true\nnested:\n  owner: me\n---\n\n# Body\nsecret body text";
        let metadata = parse_frontmatter_metadata(content).expect("valid frontmatter");

        assert_eq!(metadata.tags, vec!["selfhosting", "space/hobby"]);
        assert_eq!(metadata.aliases, vec!["Home Lab"]);
        assert_eq!(metadata.properties["status"], serde_json::json!("active"));
        assert_eq!(
            metadata.properties["review-date"],
            serde_json::json!("2026-08-01")
        );
        assert_eq!(metadata.properties["priority"], serde_json::json!(2));
        assert_eq!(metadata.properties["published"], serde_json::json!(true));
        assert_eq!(
            metadata.properties["nested"],
            serde_json::json!({"owner": "me"})
        );
        assert!(
            !serde_json::to_string(&metadata.properties)
                .expect("serialize properties")
                .contains("secret body text")
        );
    }

    #[test]
    fn missing_frontmatter_is_empty_and_malformed_yaml_is_an_error() {
        assert_eq!(
            parse_frontmatter_metadata("# Body").expect("no frontmatter"),
            FrontmatterMetadata::default()
        );
        assert!(parse_frontmatter_metadata("---\ntags: [broken\n---\nbody").is_err());
    }

    #[test]
    fn content_hash_is_stable_and_namespaced() {
        assert_eq!(content_hash("abc"), "fnv1a64:e71fa2190541574b");
        assert_ne!(content_hash("abc"), content_hash("abd"));
    }
}
