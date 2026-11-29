export type FrontmatterEntryKind = "text" | "list";

export type FrontmatterEntry = {
  id: string;
  key: string;
  value: string;
  kind: FrontmatterEntryKind;
  /** How a list was written: `flow` for `key: [a, b]`, `block` (the
   * default) for `key:` followed by `  - item` lines. An edited list is
   * written back in the same style (#817). */
  listStyle?: "flow" | "block";
  /** The entry as the note had it, set by `parseFrontmatterEntries`. While
   * key, value and kind still match, `buildContentWithFrontmatter` writes
   * these lines back unchanged, quotes and spacing included (#817). */
  source?: FrontmatterEntrySource;
};

export type FrontmatterEntrySource = {
  key: string;
  value: string;
  kind: FrontmatterEntryKind;
  /** Blank lines between the previous entry and this one. */
  before: string[];
  /** The entry's own lines: the key line and any list items. */
  lines: string[];
  /** Blank lines that close the header after the last entry. */
  after: string[];
};

export function splitFrontmatter(content: string): {
  raw: string | null;
  body: string;
} {
  const lines = content.split(/\r?\n/);
  if (lines.length < 2 || lines[0].trim() !== "---") {
    return { raw: null, body: content };
  }

  const end = lines.findIndex(
    (line, index) => index > 0 && line.trim() === "---",
  );
  if (end === -1) {
    return { raw: null, body: content };
  }

  return {
    raw: lines.slice(1, end).join("\n"),
    body: lines.slice(end + 1).join("\n"),
  };
}

const PROPERTY_LINE = /^([A-Za-z0-9_][\w .-]*?)\s*:\s*(.*)$/;
const LIST_ITEM_LINE = /^\s{2,}-\s+(.*)$/;

export function parseFrontmatterEntries(raw: string): {
  editable: boolean;
  entries: FrontmatterEntry[];
} {
  const refused = { editable: false, entries: [] };
  const entries: FrontmatterEntry[] = [];
  let current: FrontmatterEntry | null = null;
  let blanks: string[] = [];

  for (const line of raw.split(/\r?\n/)) {
    if (line.trim() === "") {
      blanks.push(line);
      continue;
    }

    const listItem = line.match(LIST_ITEM_LINE);
    if (listItem) {
      if (!current || current.kind !== "list" || current.listStyle === "flow") {
        return refused;
      }
      current.value = current.value
        ? `${current.value}, ${unquote(listItem[1])}`
        : unquote(listItem[1]);
      current.source!.lines.push(...blanks, line);
      blanks = [];
      continue;
    }

    if (/^\s+\S/.test(line)) {
      return refused;
    }

    const property = line.match(PROPERTY_LINE);
    if (!property) {
      return refused;
    }

    const key = property[1].trim();
    const rawValue = property[2].trim();
    if (/^[|>&*{]/.test(rawValue)) {
      return refused;
    }

    let entry: FrontmatterEntry;
    if (rawValue === "") {
      entry = { id: key, key, value: "", kind: "list" };
    } else if (rawValue.startsWith("[")) {
      const items = parseFlowSequence(rawValue);
      if (items === null) {
        return refused;
      }
      entry = {
        id: key,
        key,
        value: items.join(", "),
        kind: "list",
        listStyle: "flow",
      };
    } else {
      entry = { id: key, key, value: unquote(rawValue), kind: "text" };
    }
    entry.source = {
      key,
      value: "",
      kind: entry.kind,
      before: blanks,
      lines: [line],
      after: [],
    };
    blanks = [];
    entries.push(entry);
    current = entry;
  }

  for (const entry of entries) {
    entry.source!.value = entry.value;
  }
  if (current) {
    current.source!.after = blanks;
  }
  return { editable: true, entries };
}

/**
 * The items of a one-line flow sequence of plain or quoted scalars, or null
 * for anything the comma-separated field could not give back intact: nesting,
 * a flow mapping, an empty item, or an item that itself holds a comma.
 */
function parseFlowSequence(rawValue: string): string[] | null {
  if (!rawValue.endsWith("]")) {
    return null;
  }
  const inner = rawValue.slice(1, -1);
  if (inner.trim() === "") {
    return [];
  }

  // One item and the comma after it: double-quoted with no escapes,
  // single-quoted with no '' escape, or plain.
  const nextItem = /\s*(?:"([^"\\]*)"|'([^']*)'|([^,]*?))\s*(?:,|$)/y;
  const items: string[] = [];
  while (nextItem.lastIndex < inner.length) {
    const match = nextItem.exec(inner);
    if (!match) {
      return null;
    }
    const [, doubleQuoted, singleQuoted, plain] = match;
    const item = (doubleQuoted ?? singleQuoted ?? plain).trim();
    if (
      item === "" ||
      item.includes(",") ||
      (plain !== undefined && /[[\]{}#"']/.test(plain))
    ) {
      return null;
    }
    items.push(item);
  }
  return items;
}

export function buildContentWithFrontmatter(
  entries: FrontmatterEntry[],
  body: string,
  preserveBom = false,
): string {
  const bom = preserveBom ? "\uFEFF" : "";
  const lines: string[] = [];

  for (const entry of entries) {
    const key = entry.key.trim();
    if (!key) {
      continue;
    }

    const { source } = entry;
    if (source) {
      lines.push(...source.before);
      if (
        source.key === entry.key &&
        source.value === entry.value &&
        source.kind === entry.kind
      ) {
        lines.push(...source.lines, ...source.after);
        continue;
      }
    }

    const items = entry.value
      .split(",")
      .map((value) => value.trim())
      .filter(Boolean);
    if (entry.kind === "list" && entry.listStyle === "flow") {
      lines.push(`${key}: [${items.map(serializeFlowItem).join(", ")}]`);
    } else if (entry.kind === "list") {
      lines.push(`${key}:`);
      for (const item of items) {
        lines.push(`  - ${serializeScalar(item)}`);
      }
    } else {
      lines.push(`${key}: ${serializeScalar(entry.value.trim())}`);
    }
    lines.push(...(source?.after ?? []));
  }

  if (lines.length === 0) {
    return `${bom}${body}`;
  }
  return `${bom}---\n${lines.join("\n")}\n---\n${body}`;
}

function unquote(value: string): string {
  const trimmed = value.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function serializeScalar(value: string): string {
  return needsQuote(value) ? JSON.stringify(value) : value;
}

/**
 * Inside `[...]` the flow indicators end a plain item, and
 * `parseFlowSequence` reads a plain item holding `#` or a quote as one it
 * cannot give back, so those are quoted too. Single quotes carry a double
 * quote, since the parser takes no escapes.
 */
function serializeFlowItem(value: string): string {
  if (!needsQuote(value) && !/[[\]{}#"']/.test(value)) {
    return value;
  }
  return value.includes('"') && !value.includes("'")
    ? `'${value}'`
    : JSON.stringify(value);
}

function needsQuote(value: string): boolean {
  return (
    value === "" || /^[\s'"#-]/.test(value) || /[:#]\s|[:]$|\s$/.test(value)
  );
}
