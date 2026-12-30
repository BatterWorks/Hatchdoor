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

/**
 * The `[[` of a wikilink or an embed, for a pattern that goes on with what
 * stands between the brackets. The character class must exclude newlines.
 * Without that, an unclosed [[ matches forward to the next ]] anywhere in the
 * note. A dangling [[ is exactly what the wikilink autocomplete leaves behind
 * mid-typing. Obsidian does not support multi-line wikilinks either. No second
 * [[ is taken in, or the two brackets of `[[` in code would reach to the next
 * wikilink (#1004).
 */
export const WIKILINK_OPEN = String.raw`\[\[(?=(?:(?!\[\[)[^\]\r\n])+\]\])`;

const VAULT_LINK = new RegExp(
  String.raw`(?<!!)(?:${WIKILINK_OPEN}([^\]]+)\]\]|\[([^[\]]+)\]\((?:\/n\/[^)]+|\/__missing__\/[^)]+)\))`,
  "g",
);

/** `markdown` with the text of each link into the Vault in its place. What
 * the page shows as it is written, by its offset, stays. */
export function stripVaultNoteLinks(
  markdown: string,
  shownAsWritten: (offset: number) => unknown,
): string {
  return markdown.replace(
    VAULT_LINK,
    (whole, body: string | undefined, label: string, offset: number) => {
      if (shownAsWritten(offset)) {
        return whole;
      }
      if (body === undefined) {
        return label;
      }
      const parsed = parseWikilinkTarget(body);
      return body.includes("|")
        ? parsed.label
        : parsed.target.split(/[#^]/, 1)[0].trim();
    },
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
