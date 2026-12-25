/**
 * Markdown-form note links (ADR-28): `[t](p.md)`, `[t](<p.md>)` and the
 * reference definition `[r]: p.md`.
 *
 * `src/vault/markdown_links.rs` carries the same recognition for the link
 * graph and the rename rewriters. The two have to change together, or a link
 * the renderer navigates stops counting as a link, or the other way round.
 */

import { readNoteSpans, type NoteSpans } from "./noteTree";

/** One note link's destination, located in the scanned text. */
export type MarkdownNoteLink = {
  /** Where the destination starts and ends, `<` and `>` excluded. */
  start: number;
  end: number;
  angle: boolean;
  /** The destination's path part as written, before any `#anchor`. */
  rawPath: string;
  /** The anchor as written, without its `#`; empty when there is none. */
  anchor: string;
};

/** A Markdown link's destination without the `<` and `>` around it. */
export function linkDestination(written: string): string {
  return /^<(.*)>$/.exec(written)?.[1] ?? written;
}

/** The marks of the quotes, callouts and list items a line can sit in. */
const CONTAINER_MARKS = /^(?:[\s>]|[-*+]\s|\d{1,9}[.)]\s)+/;

/**
 * Every Markdown note link in `markdown` whose destination can be rewritten:
 * inline links and reference definitions (a reference use takes its
 * destination from the definition, so rewriting the definition moves every
 * use). A definition can sit in a quote, a callout or a list item. Code, images
 * and wikilinks are skipped.
 */
export function findMarkdownNoteLinks(
  markdown: string,
  spans: NoteSpans = readNoteSpans(markdown),
): MarkdownNoteLink[] {
  const links: MarkdownNoteLink[] = [];
  let lineStart = 0;
  for (const rawLine of markdown.split("\n")) {
    const offset = lineStart;
    lineStart += rawLine.length + 1;
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    const inner = line.replace(CONTAINER_MARKS, "");
    const innerOffset = offset + line.length - inner.length;
    const definition = spans.beginsDefinition(innerOffset)
      ? parseDefinition(inner)
      : null;
    if (definition) {
      pushNoteLink(links, inner, innerOffset, definition);
      continue;
    }
    scanInline(line, offset, links);
  }
  return links.filter((link) => !spans.shownAsWritten(link.start));
}

/**
 * The path, decoded, of every file a Markdown destination in `markdown` may
 * name: what the page asks the server to find before it draws. It reads code
 * too, because an answer nobody uses does no harm and a missed path leaves a
 * picture or a link broken. The renderer decides from the parsed Markdown which
 * destination uses its answer.
 */
export function findMarkdownFilePaths(markdown: string): string[] {
  const paths = new Set<string>();
  const add = (line: string, destination: Destination | undefined | null) => {
    if (!destination) {
      return;
    }
    const raw = line.slice(destination.start, destination.end);
    // A name with a `#` is asked for where the `#` is escaped, which makes it
    // part of the path here.
    const readings = markdownFileReadings(raw);
    for (const { path, suffix } of readings) {
      if (suffix !== readings[0].suffix) {
        continue;
      }
      if (/\.[^./\\]+$/.test(path) && !/\.md$/i.test(path)) {
        paths.add(path);
      }
    }
  };
  for (const rawLine of markdown.split("\n")) {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    // A definition can sit in a quote, a callout or a list item.
    const inner = line.replace(CONTAINER_MARKS, "");
    add(inner, parseDefinition(inner));
    // Link text can begin on an earlier line, so only its end is looked for.
    let at = line.indexOf("](");
    while (at >= 0) {
      add(line, parseInlineDestination(line, at + 1)?.destination);
      at = line.indexOf("](", at + 2);
    }
  }
  return [...paths];
}

type Destination = { start: number; end: number; angle: boolean };

function pushNoteLink(
  links: MarkdownNoteLink[],
  line: string,
  offset: number,
  destination: Destination,
) {
  const target = noteLinkTarget(line.slice(destination.start, destination.end));
  if (!target) {
    return;
  }
  links.push({
    start: destination.start + offset,
    end: destination.end + offset,
    angle: destination.angle,
    ...target,
  });
}

function scanInline(line: string, offset: number, links: MarkdownNoteLink[]) {
  let idx = 0;
  while (idx < line.length) {
    const ch = line[idx];
    if (ch === "\\") {
      idx += 2;
    } else if (ch === "`") {
      idx = skipCodeSpan(line, idx);
    } else if (ch === "[" && line[idx + 1] === "[") {
      const end = line.indexOf("]]", idx + 2);
      idx = end < 0 ? idx + 2 : end + 2;
    } else if (ch === "[") {
      const isImage = idx > 0 && line[idx - 1] === "!";
      const close = matchingBracket(line, idx);
      if (close < 0 || line[idx + 1] === "^") {
        idx = close < 0 ? idx + 1 : close + 1;
        continue;
      }
      const inline =
        line[close + 1] === "("
          ? parseInlineDestination(line, close + 1)
          : null;
      if (inline) {
        if (!isImage) {
          pushNoteLink(links, line, offset, inline.destination);
        }
        idx = inline.end;
        continue;
      }
      // A full reference `[text][label]` is one construct, as the backend
      // scanner reads it; anything else may hold a real link inside.
      const labelClose =
        line[close + 1] === "[" ? line.indexOf("]", close + 2) : -1;
      idx = labelClose < 0 ? idx + 1 : labelClose + 1;
    } else {
      idx += 1;
    }
  }
}

// A backtick run nothing closes makes the rest of the line code, as the
// backend's link reader treats it.
function skipCodeSpan(line: string, start: number): number {
  const run = backtickRun(line, start);
  let idx = start + run;
  while (idx < line.length) {
    if (line[idx] === "`") {
      const close = backtickRun(line, idx);
      if (close === run) {
        return idx + close;
      }
      idx += close;
    } else {
      idx += 1;
    }
  }
  return line.length;
}

function backtickRun(line: string, start: number): number {
  let length = 0;
  while (line[start + length] === "`") {
    length += 1;
  }
  return length;
}

function matchingBracket(line: string, open: number): number {
  let depth = 0;
  let idx = open;
  while (idx < line.length) {
    const ch = line[idx];
    if (ch === "\\") {
      idx += 2;
      continue;
    }
    if (ch === "`") {
      idx = skipCodeSpan(line, idx);
      continue;
    }
    if (ch === "[") {
      depth += 1;
    } else if (ch === "]") {
      depth -= 1;
      if (depth === 0) {
        return idx;
      }
    }
    idx += 1;
  }
  return -1;
}

function parseInlineDestination(
  line: string,
  open: number,
): { destination: Destination; end: number } | null {
  const parsed = parseDestination(line, skipSpaces(line, open + 1), true);
  if (!parsed) {
    return null;
  }
  let idx = skipSpaces(line, parsed.after);
  if (idx > parsed.after) {
    const afterTitle = skipTitle(line, idx);
    if (afterTitle < 0) {
      return null;
    }
    idx = skipSpaces(line, afterTitle);
  }
  return line[idx] === ")"
    ? { destination: parsed.destination, end: idx + 1 }
    : null;
}

function parseDestination(
  line: string,
  start: number,
  inline: boolean,
): { destination: Destination; after: number } | null {
  if (line[start] === "<") {
    let idx = start + 1;
    while (idx < line.length) {
      const ch = line[idx];
      if (ch === "\\") {
        idx += 2;
      } else if (ch === ">") {
        return {
          destination: { start: start + 1, end: idx, angle: true },
          after: idx + 1,
        };
      } else if (ch === "<") {
        return null;
      } else {
        idx += 1;
      }
    }
    return null;
  }
  let idx = start;
  let depth = 0;
  while (idx < line.length) {
    const ch = line[idx];
    const code = ch.charCodeAt(0);
    if (ch === "\\" && idx + 1 < line.length) {
      idx += 2;
    } else if (code <= 0x20 || code === 0x7f) {
      break;
    } else if (ch === "(") {
      depth += 1;
      idx += 1;
    } else if (ch === ")" && inline && depth === 0) {
      break;
    } else if (ch === ")") {
      depth = Math.max(0, depth - 1);
      idx += 1;
    } else {
      idx += 1;
    }
  }
  return { destination: { start, end: idx, angle: false }, after: idx };
}

function skipTitle(line: string, start: number): number {
  const close = { '"': '"', "'": "'", "(": ")" }[line[start] ?? ""];
  if (!close) {
    return start;
  }
  let idx = start + 1;
  while (idx < line.length) {
    if (line[idx] === "\\") {
      idx += 2;
    } else if (line[idx] === close) {
      return idx + 1;
    } else {
      idx += 1;
    }
  }
  return -1;
}

function skipSpaces(line: string, start: number): number {
  let idx = start;
  while (line[idx] === " " || line[idx] === "\t") {
    idx += 1;
  }
  return idx;
}

function parseDefinition(line: string): Destination | null {
  let indent = 0;
  while (line[indent] === " ") {
    indent += 1;
  }
  if (indent > 3 || line[indent] !== "[" || line[indent + 1] === "^") {
    return null;
  }
  let idx = indent + 1;
  while (idx < line.length && line[idx] !== "]") {
    if (line[idx] === "\\") {
      idx += 2;
      continue;
    }
    if (line[idx] === "[") {
      return null;
    }
    idx += 1;
  }
  const label = line.slice(indent + 1, idx);
  if (!label.trim() || line[idx + 1] !== ":") {
    return null;
  }
  const parsed = parseDestination(line, skipSpaces(line, idx + 2), false);
  if (!parsed) {
    return null;
  }
  const { destination, after } = parsed;
  if (destination.start === destination.end && !destination.angle) {
    return null;
  }
  let end = skipSpaces(line, after);
  if (end > after) {
    const afterTitle = skipTitle(line, end);
    if (afterTitle < 0) {
      return null;
    }
    end = skipSpaces(line, afterTitle);
  }
  return end === line.length ? destination : null;
}

/**
 * Whether `raw`, a destination as written, names a note: a local path ending
 * `.md`, in any case (#675), once any `#anchor` is removed. Anything with a URL scheme, or
 * protocol-relative, is external whatever it ends in.
 */
export function noteLinkTarget(
  raw: string,
): { rawPath: string; anchor: string } | null {
  const hash = unescapedIndex(raw, "#");
  const rawPath = hash < 0 ? raw : raw.slice(0, hash);
  const anchor = hash < 0 ? "" : raw.slice(hash + 1);
  if (isExternal(rawPath)) {
    return null;
  }
  const path = decodeLinkPath(rawPath);
  const fileName = path.split(/[/\\]/).pop() ?? path;
  if (!/.\.md$/i.test(fileName)) {
    return null;
  }
  return { rawPath, anchor };
}

/** A path to a Vault file, and the `?`/`#` suffix that stood behind it. */
export type FileReading = { path: string; suffix: string };

/**
 * What a Markdown destination can name in the Vault, likeliest first, in the
 * order the write layer reads a reference too: the path decoded; as written,
 * for a file whose own name holds the `%20`; and whole, for one with a `#` in
 * its name whose escape the Markdown parser has dropped. Empty for an external
 * address, which keeps its own.
 */
export function markdownFileReadings(raw: string): FileReading[] {
  if (isExternal(raw)) {
    return [];
  }
  const cut = unescapedIndex(raw, "?#");
  const written = cut < 0 ? raw : raw.slice(0, cut);
  const suffix = cut < 0 ? "" : raw.slice(cut);
  const path = decodeLinkPath(written);
  if (!path) {
    return [];
  }
  const asWritten = dropEscapes(written);
  return [
    { path, suffix },
    ...(asWritten === path ? [] : [{ path: asWritten, suffix }]),
    ...(suffix ? [{ path: decodeLinkPath(raw), suffix: "" }] : []),
  ];
}

/** Whether a destination, as the Markdown parser hands it on or already
 * routed, is a PDF's. */
export function isPdfHref(href: string): boolean {
  return hrefEndsWith(href, ".pdf");
}

/** The same for an Obsidian canvas, which is served as a download. */
export function isCanvasHref(href: string): boolean {
  return hrefEndsWith(href, ".canvas");
}

/** The `#` in `take#2.pdf` can only belong to the name, since nothing before it
 * has an extension. */
function hrefEndsWith(href: string, extension: string): boolean {
  const path = decodePercent(href.split(/[?#]/, 1)[0]);
  const whole = decodePercent(href);
  return (
    path.toLowerCase().endsWith(extension) ||
    (path !== "" &&
      !path.includes(".") &&
      !isExternal(href) &&
      !whole.includes("?") &&
      whole.toLowerCase().endsWith(extension))
  );
}

function isExternal(raw: string): boolean {
  return raw.startsWith("//") || /^[A-Za-z][A-Za-z0-9+.-]*:/.test(raw);
}

function unescapedIndex(raw: string, wanted: string): number {
  let idx = 0;
  while (idx < raw.length) {
    if (raw[idx] === "\\") {
      idx += 2;
    } else if (wanted.includes(raw[idx])) {
      return idx;
    } else {
      idx += 1;
    }
  }
  return -1;
}

/** The path a destination names: backslash escapes dropped, `%XX` decoded. */
export function decodeLinkPath(rawPath: string): string {
  return decodePercent(dropEscapes(rawPath));
}

function dropEscapes(raw: string): string {
  return raw.replace(/\\([!-/:-@[-`{-~])/g, "$1");
}

/**
 * Decode `%XX` escapes. A `%` not followed by two hex digits is a literal
 * percent sign, and input that does not decode to text is returned as is.
 */
export function decodePercent(raw: string): string {
  try {
    return decodeURIComponent(raw.replace(/%(?![0-9A-Fa-f]{2})/g, "%25"));
  } catch {
    return raw;
  }
}
