/**
 * Markdown-form note links (ADR-28): `[t](p.md)`, `[t](<p.md>)` and the
 * reference definition `[r]: p.md`.
 *
 * The links are the ones the page's parser finds (`noteTree.ts`).
 * `src/vault/markdown_links.rs` reads the same ones for the link graph and the
 * rename rewriters, held to it by `markdownLinks.cases.json`: a form that is
 * new to either belongs there.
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
 * use). They are the ones the page's parser finds, so code, images and
 * wikilinks are skipped, and a link can stand anywhere the page draws one.
 */
export function findMarkdownNoteLinks(
  markdown: string,
  spans: NoteSpans = readNoteSpans(markdown),
): MarkdownNoteLink[] {
  return spans.destinations.flatMap(({ start, end, angle }) => {
    const target = noteLinkTarget(markdown.slice(start, end));
    return target ? [{ start, end, angle, ...target }] : [];
  });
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
  // An address, its title and the closing `)` can each stand on a line of
  // their own.
  const lines = markdown.split(/\r?\n/);
  const endOf = (index: number, line: string, more: number) =>
    [
      line,
      ...lines
        .slice(index + 1, index + 1 + more)
        .map((next) => next.replace(CONTAINER_MARKS, "")),
    ].join(" ");
  const addFrom = (
    index: number,
    line: string,
    read: (text: string) => Destination | undefined | null,
  ) => {
    for (const more of [0, 1, 2]) {
      const text = endOf(index, line, more);
      const destination = read(text);
      if (destination) {
        add(text, destination);
        return;
      }
    }
  };
  for (const [index, line] of lines.entries()) {
    if (line.includes("]:")) {
      // A definition can sit in a quote, a callout or a list item.
      addFrom(index, line.replace(CONTAINER_MARKS, ""), parseDefinition);
    }
    // Link text can begin on an earlier line, so only its end is looked for.
    let at = line.indexOf("](");
    while (at >= 0) {
      const open = at + 1;
      addFrom(
        index,
        line,
        (text) => parseInlineDestination(text, open)?.destination,
      );
      at = line.indexOf("](", at + 2);
    }
  }
  return [...paths];
}

type Destination = { start: number; end: number; angle: boolean };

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
