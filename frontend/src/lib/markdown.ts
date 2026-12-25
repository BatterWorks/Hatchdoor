export function parseWikilinkTarget(body: string): {
  target: string;
  label: string;
} {
  const pipe = body.indexOf("|");
  // A backslash directly before the alias pipe is the escape Markdown needs to
  // stop the pipe closing a table cell (`[[Note\|alias]]`). It is part of the
  // syntax, never the last character of the target: left on the target it is
  // read as a path separator, nothing resolves, and the link renders as
  // missing (#252).
  const targetEnd = pipe > 0 && body[pipe - 1] === "\\" ? pipe - 1 : pipe;
  const target = (targetEnd < 0 ? body : body.slice(0, targetEnd)).trim();
  const alias = pipe < 0 ? "" : body.slice(pipe + 1).trim();
  const label =
    alias || (ownNoteFragment(target) ?? target.split(/[#^]/)[0].trim());
  return { target, label };
}

/**
 * The place a wikilink target names in the note it is written in, `Heading`
 * for `#Heading` and `^id` for `#^id`; `null` for a target that names a note
 * (#727). Such a link shows this text whole, `/` included, as Obsidian does.
 */
export function ownNoteFragment(target: string): string | null {
  return target.startsWith("#") ? target.slice(1) : null;
}

export function escapeMarkdownLabel(input: string): string {
  return input.replace(/[\\`*_[\]{}()#+.!|]/g, "\\$&");
}

export function stripVaultNoteLinks(markdown: string): string {
  return stripInternalMarkdownLinks(stripNoteWikilinks(markdown));
}

function stripNoteWikilinks(markdown: string): string {
  // The character class must exclude newlines. Without that, an unclosed [[
  // matches forward to the next ]] anywhere in the note and collapses every
  // line between them, which shifts the source mapping for every block below.
  // Obsidian does not support multi-line wikilinks either.
  return markdown.replace(
    /(?<!!)\[\[((?:(?!\[\[)[^\]\r\n])+)\]\]/g,
    (_whole, body: string) => {
      const parsed = parseWikilinkTarget(body);
      if (body.includes("|")) {
        return parsed.label;
      }
      return parsed.target.split(/[#^]/, 1)[0].trim();
    },
  );
}

function stripInternalMarkdownLinks(markdown: string): string {
  return markdown.replace(
    /(?<!!)\[([^\]]+)\]\((\/n\/[^)]+|\/__missing__\/[^)]+)\)/g,
    (_whole, label: string) => label,
  );
}

export type FrontmatterValue = string | string[];

export function parseFrontmatter(input: string): {
  properties: Record<string, FrontmatterValue>;
  body: string;
} {
  const lines = input.split(/\r?\n/);
  if (lines.length < 3 || lines[0].trim() !== "---") {
    return { properties: {}, body: input };
  }

  let end = -1;
  for (let idx = 1; idx < lines.length; idx += 1) {
    if (lines[idx].trim() === "---") {
      end = idx;
      break;
    }
  }

  if (end < 0) {
    return { properties: {}, body: input };
  }

  const header = lines.slice(1, end);
  if (!looksLikeFrontmatterHeader(header)) {
    return { properties: {}, body: input };
  }
  const body = lines.slice(end + 1).join("\n");
  const properties: Record<string, FrontmatterValue> = {};
  let listKey: string | null = null;

  for (const line of header) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      continue;
    }

    const listMatch = line.match(/^\s*-\s+(.+)$/);
    if (listMatch && listKey) {
      const current = properties[listKey];
      const nextValue = parseScalar(listMatch[1]);
      if (Array.isArray(current)) {
        current.push(nextValue);
      } else {
        properties[listKey] = [nextValue];
      }
      continue;
    }

    const keyMatch = line.match(/^([^:\n][^:\n]*?)\s*:\s*(.*)$/);
    if (!keyMatch) {
      listKey = null;
      continue;
    }

    const key = normalizeKey(keyMatch[1]);
    if (!key) {
      listKey = null;
      continue;
    }
    const rawValue = keyMatch[2].trim();
    if (!rawValue) {
      properties[key] = [];
      listKey = key;
      continue;
    }

    properties[key] = parseValue(rawValue);
    listKey = null;
  }

  return { properties, body };
}

function parseValue(rawValue: string): FrontmatterValue {
  if (rawValue.startsWith("[") && rawValue.endsWith("]")) {
    const inner = rawValue.slice(1, -1).trim();
    if (!inner) {
      return [];
    }
    return inner.split(",").map((item) => parseScalar(item));
  }

  return parseScalar(rawValue);
}

function parseScalar(value: string): string {
  const trimmed = value.trim();
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'"))
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

function normalizeKey(rawKey: string): string {
  const trimmed = rawKey.trim();
  if (!trimmed) {
    return "";
  }
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'"))
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

function looksLikeFrontmatterHeader(lines: string[]): boolean {
  if (lines.length === 0) {
    return false;
  }

  let hasProperty = false;
  let listAllowed = false;

  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      continue;
    }

    if (/^\s*-\s+/.test(line)) {
      if (!listAllowed) {
        return false;
      }
      hasProperty = true;
      continue;
    }

    if (/^[^:\n][^:\n]*\s*:/.test(trimmed)) {
      hasProperty = true;
      listAllowed = /:\s*$/.test(trimmed);
      continue;
    }

    return false;
  }

  return hasProperty;
}

export function normalizeTags(value: FrontmatterValue | undefined): string[] {
  if (value === undefined) {
    return [];
  }

  const parts = Array.isArray(value) ? value : [value];
  const tags = new Set<string>();

  for (const part of parts) {
    const segments = part.includes(",")
      ? part.split(",")
      : part.split(/\s+/).filter((item) => item.length > 0);

    for (const segment of segments) {
      const normalized = segment
        .trim()
        .replace(/^\[|\]$/g, "")
        .replace(/^#/, "");
      if (normalized) {
        tags.add(normalized);
      }
    }
  }

  return [...tags];
}
