// Writes a table cell's edit as the change that was made, and nothing else
// (#852).
//
// The table widget of `@atomic-editor/editor` answers every key by writing
// the whole table again from its cells. The column alignment in `:---:`, the
// padding and the escapes went with it, and a cell that had fallen behind the
// note put its old text back. Here the widget still draws, but its writes are
// dropped (`widgetWrites`) and it is not told of an edit: `CellWriter` writes
// the one cell that changed, then has the widget draw it from the note. A
// changed line is used only once it reads back as the same cells with the one
// edit in it (`lineWithCell`).
//
// The widget also trims a cell on every key, so a space typed at its end was
// gone before the next letter. After such a key the cell is not drawn again:
// the browser keeps showing the space, and it goes in with the letter that
// follows.
//
// Its menu writes the whole table too, for a row or a column that comes in or
// goes, and so do Tab and Enter in the last cell. Both are answered here
// first, with the change to the lines they are about (`menuChange`,
// `rowInsertion`, #971).
//
// In a quote or a list, or after a few spaces, the widget does not find the
// table to change, and takes the mark in front of a row for a cell of its own.
// Here a row starts after that mark (`Row`): each cell is drawn from what the
// row says, and the column the widget has too many is hidden (#981).
//
// Two more things the widget leaves out are put right on the way: a cell the
// note has moved on from is drawn again, and columns are aligned as written.

import {
  Annotation,
  EditorState,
  Transaction,
  type ChangeSpec,
  type Extension,
  type Text,
} from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import type { SyntaxNode, Tree } from "@lezer/common";

import { treeGrew, treeSoFar } from "./focusState";

type Cell = {
  /** Between the pipes, padding included. */
  from: number;
  to: number;
  /** What is written in it, without the padding. */
  textFrom: number;
  text: string;
};

/** The cells of a table's row, split the way the widget splits them. */
export function cellsIn(line: string): Cell[] {
  let start = line.length - line.trimStart().length;
  let end = line.trimEnd().length;
  if (line[start] === "|") {
    start += 1;
  }
  if (end > start && line[end - 1] === "|") {
    end -= 1;
  }
  const cells: Cell[] = [];
  let from = start;
  const close = (to: number) => {
    const raw = line.slice(from, to);
    cells.push({
      from,
      to,
      textFrom: from + (raw.length - raw.trimStart().length),
      text: raw.trim(),
    });
    from = to + 1;
  };
  for (let at = start; at < end; at += 1) {
    if (line[at] === "\\" && at + 1 < end) {
      at += 1;
    } else if (line[at] === "|") {
      close(at);
    }
  }
  close(end);
  return cells;
}

const textsIn = (line: string) => cellsIn(line).map(({ text }) => text);

const sameTexts = (a: string[], b: string[]) =>
  a.length === b.length && a.every((text, index) => text === b[index]);

/** What would make a line something else than the next row of a table. */
const STARTS_A_BLOCK =
  /^\s*(?:\|?\s*$|>|<|[-+*](?:\s|$)|\d{1,9}[.)](?:\s|$)|#{1,6}(?:\s|$)|```|~~~|([-_*])\s*(?:\1\s*){2,}$)/;

/** The row `line` with `text` as the text of its cell `column`, or `null` when
 * no way of writing it leaves the other cells as they were. */
export function lineWithCell(
  line: string,
  column: number,
  text: string,
): string | null {
  const cells = cellsIn(line);
  const expected = cells.map((cell) => cell.text);
  while (expected.length < column) {
    expected.push("");
  }
  expected[column] = text;

  const cell = cells[column];
  const drafts: string[] = [];
  if (cell) {
    const around = (from: number, to: number, inserted: string) =>
      line.slice(0, from) + inserted + line.slice(to);
    if (cell.text) {
      drafts.push(
        around(cell.textFrom, cell.textFrom + cell.text.length, text),
      );
    }
    // A space on either side, for a cell with none that ends in a backslash.
    drafts.push(around(cell.from, cell.to, text ? ` ${text} ` : "  "));
  } else {
    // A row may be shorter than its header; the cells between stay empty.
    const written = line.trimEnd();
    const closed = cells[cells.length - 1].to < written.length;
    const between = " |".repeat(column - cells.length);
    drafts.push(
      closed
        ? `${written}${between} ${text} |`
        : `${written} |${between} ${text}`,
    );
  }

  const close = (draft: string) => `${draft.trimEnd()} |`;
  const open = (draft: string) => `| ${draft}`;
  const reads = (draft: string) =>
    sameTexts(textsIn(draft), expected) &&
    // Without a pipe in front, `> 5` or `- x` would end the table.
    (column > 0 || !STARTS_A_BLOCK.test(draft));
  for (const wrap of [
    (draft: string) => draft,
    close,
    (draft: string) => close(open(draft)),
    open,
  ]) {
    const line = drafts.map(wrap).find(reads);
    if (line !== undefined) {
      return line;
    }
  }
  return null;
}

/** The row `line` with an empty cell, or `filler`, put in as its cell `column`, or
 * with that cell taken out. A row that ends before the column stays as it is.
 * `null` when no way of writing it reads back as that. */
function lineWithColumn(
  line: string,
  column: number,
  columns: number,
  filler: string | null,
): string | null {
  const cells = cellsIn(line);
  const expected = cells.map(({ text }) => text);
  let draft: string;
  if (filler !== null) {
    if (
      column > cells.length ||
      (column === cells.length && column < columns)
    ) {
      return line;
    }
    expected.splice(column, 0, filler);
    const added = filler ? ` ${filler} ` : "  ";
    if (column < cells.length) {
      const { from } = cells[column];
      const open = line[from - 1] === "|" ? "" : "|";
      draft = `${line.slice(0, from)}${open}${added}|${line.slice(from)}`;
    } else {
      const written = line.trimEnd();
      const closed = cells[column - 1].to < written.length;
      draft = `${written}${closed ? "" : " |"}${added}|`;
    }
  } else {
    if (column >= cells.length) {
      return line;
    }
    expected.splice(column, 1);
    if (expected.length === 0) {
      // All the row had. An empty cell keeps it a row.
      expected.push("");
      draft = "|  |";
    } else if (column > 0) {
      draft =
        line.slice(0, cells[column - 1].to) + line.slice(cells[column].to);
    } else {
      const { from } = cells[0];
      const next = cells[1];
      const to = line[from - 1] === "|" ? next.from : next.textFrom;
      draft = line.slice(0, from) + line.slice(to);
    }
  }

  return (
    [draft, `| ${draft.trim()} |`, `| ${draft.trim()}`]
      .filter(
        (written) =>
          // One column is a table only while a pipe says so.
          (expected.length > 1 || /^\||\|\s*$/.test(written)) &&
          !STARTS_A_BLOCK.test(written),
      )
      .find((written) => sameTexts(textsIn(written), expected)) ?? null
  );
}

const ESCAPED = /^\\[!-/:-@[-`{-~]/;
const LINK = /^\[[^\]\n]+\]\(([^\s)"'\n]+)\)/;
const SPACES = /^\s+/;

type Shown = { char: string; from: number; to: number };

/**
 * The characters a cell shows for its source, each with the source it stands
 * for: the widget leaves out the backslash of an escape, except in a link's
 * address, and draws a run of spaces as one.
 */
function shownIn(source: string): Shown[] {
  const shown: Shown[] = [];
  let addressFrom = -1;
  let addressTo = -1;
  for (let at = 0; at < source.length;) {
    const rest = source.slice(at);
    const link = LINK.exec(rest);
    if (link && at >= addressTo) {
      addressTo = at + link[0].length - 1;
      addressFrom = addressTo - link[1].length;
    }
    const inAddress = at >= addressFrom && at < addressTo;
    const spaces = SPACES.exec(rest)?.[0].length ?? 0;
    const length = spaces || (!inAddress && ESCAPED.test(rest) ? 2 : 1);
    shown.push({
      char: spaces ? " " : source[at + length - 1],
      from: at,
      to: at + length,
    });
    at += length;
  }
  return shown;
}

/**
 * The same for a cell whose escapes the widget did not all take out, as in
 * `_a\\_b_`: a backslash that is missing goes with the character after it.
 * `null` when the cell shows something else than its source.
 */
function matchShown(source: string, shownText: string): Shown[] | null {
  const shown: Shown[] = [];
  let from = 0;
  for (const char of shownText.split("")) {
    let at = from;
    while (source[at] === "\\" && char !== "\\") {
      at += 1;
    }
    const length = SPACES.exec(source.slice(at))?.[0].length ?? 1;
    if (source[at] !== char && !(char === " " && /\s/.test(source[at] ?? ""))) {
      return null;
    }
    shown.push({ char, from, to: at + length });
    from = at + length;
  }
  return /^\\*$/.test(source.slice(from)) ? shown : null;
}

/** What stands for each character of `shownText`, a cell's text as drawn. */
function readShown(source: string, shownText: string): Shown[] | null {
  const shown = shownIn(source);
  return shown.map(({ char }) => char).join("") === shownText
    ? shown
    : matchShown(source, shownText);
}

/** A part of a cell's source, and where it is in the cell's text as drawn. */
type DrawnPart = {
  sourceFrom: number;
  sourceTo: number;
  drawnFrom: number;
  drawnTo: number;
};

/** What each character of `drawnText`, the text of a cell as drawn, stands
 * for. `null` when the cell shows something else than `source`. */
export function drawnParts(
  source: string,
  drawnText: string,
): DrawnPart[] | null {
  const drawn = [...drawnText.matchAll(/\s+|\S/g)];
  // The spaces around a cell's text are not in its source.
  const isSpace = (match?: RegExpExecArray) => match && !match[0].trim();
  if (isSpace(drawn[0])) {
    drawn.shift();
  }
  if (isSpace(drawn[drawn.length - 1])) {
    drawn.pop();
  }
  const text = drawn.map(([part]) => (part.trim() ? part : " ")).join("");
  return (
    readShown(source, text)?.map(({ from, to }, index) => {
      const { index: drawnFrom, 0: part } = drawn[index];
      return {
        sourceFrom: from,
        sourceTo: to,
        drawnFrom,
        drawnTo: drawnFrom + part.length,
      };
    }) ?? null
  );
}

/** Whether the character a cell shows at `index` is written as an escape. */
export function escapedAt(
  source: string,
  shownText: string,
  index: number,
): boolean {
  const flat = (text: string) => text.replace(/\s+/g, " ").trimStart();
  const at = readShown(source, flat(shownText).trimEnd())?.[
    flat(shownText.slice(0, index)).length
  ];
  return at !== undefined && at.char !== " " && at.to - at.from > 1;
}

/** `text` with a backslash before each pipe that would end the cell. */
export function escapePipes(text: string): string {
  return text.replace(/\\[\s\S]|\|/g, (part) => (part === "|" ? "\\|" : part));
}

/** How many characters two texts share at the start, and then at the end. */
function shared(a: string[], b: string[]): { head: number; tail: number } {
  const most = Math.min(a.length, b.length);
  let head = 0;
  while (head < most && a[head] === b[head]) {
    head += 1;
  }
  let tail = 0;
  while (
    tail < most - head &&
    a[a.length - 1 - tail] === b[b.length - 1 - tail]
  ) {
    tail += 1;
  }
  return { head, tail };
}

/**
 * The source of a cell that held `source` and showed `before`, now that it
 * shows `after`. What the edit did not touch keeps its escapes. A cell that
 * showed something else than its source stands for is taken as it is typed.
 */
export function typedInto(
  source: string,
  before: string,
  after: string,
): string {
  const shown = readShown(source, before);
  if (!shown) {
    return escapePipes(after);
  }
  const chars = shown.map(({ char }) => char);
  const typed = after.split("");
  const { head, tail } = shared(chars, typed);
  const from = shown[head]?.from ?? source.length;
  const to =
    shown.length > head + tail ? shown[shown.length - 1 - tail].to : from;
  const inserted = typed.slice(head, typed.length - tail).join("");
  return escapePipes(source.slice(0, from) + inserted + source.slice(to));
}

type Row = {
  /** What its line starts with: a quote's or a list's mark, or spaces. */
  mark: string;
  /** Where the row starts, after that. */
  from: number;
  /** The rest of the line. */
  text: string;
};

function rowAt(doc: Text, from: number): Row {
  const line = doc.lineAt(from);
  return {
    mark: line.text.slice(0, from - line.from),
    from,
    text: line.text.slice(from - line.from),
  };
}

/** The table's header, then its rows. */
function rowsOf(doc: Text, table: SyntaxNode): Row[] {
  return [
    ...table.getChildren("TableHeader"),
    ...table.getChildren("TableRow"),
  ].map(({ from }) => rowAt(doc, from));
}

/** The dashes under the header. */
function delimiterOf(doc: Text, table: SyntaxNode): Row | null {
  const delimiter = table.getChild("TableDelimiter");
  return delimiter && rowAt(doc, delimiter.from);
}

function alignmentsOf(doc: Text, table: SyntaxNode): string[] {
  return textsIn(delimiterOf(doc, table)?.text ?? "").map((dashes) =>
    dashes.endsWith(":") ? (dashes.startsWith(":") ? "center" : "right") : "",
  );
}

/** The table that starts on the line at `pos`. */
function tableAt(
  state: EditorState,
  pos: number,
  tree: Tree = treeSoFar(state),
): SyntaxNode | null {
  const line = state.doc.lineAt(pos);
  let table: SyntaxNode | null = null;
  tree.iterate({
    from: line.from,
    to: line.to,
    enter: (node) => {
      if (node.name === "Table" && node.from >= line.from) {
        table ??= node.node;
      }
    },
  });
  return table;
}

export type DrawnTable = {
  table: SyntaxNode;
  /** The rows of the note, header first, each with the row that draws it. */
  rows: Array<Row & { tr: HTMLTableRowElement }>;
};

/** The tables on screen, in the note's order. One that does not have the rows
 * the note has is left out: the widget is about to draw it again. */
export function drawnTables(view: EditorView): DrawnTable[] {
  const { state, contentDOM } = view;
  const tables: DrawnTable[] = [];
  for (const wrap of contentDOM.querySelectorAll<HTMLElement>(
    ".cm-atomic-table",
  )) {
    const table = tableAt(state, view.posAtDOM(wrap));
    const trs = wrap.querySelectorAll("tr");
    const rows = table ? rowsOf(state.doc, table) : [];
    if (table && rows.length === trs.length) {
      tables.push({
        table,
        rows: rows.map((row, index) => ({ ...row, tr: trs[index] })),
      });
    }
  }
  return tables;
}

/** What the menu of a cell can do, by the words on its buttons. `after` is how
 * far past the cell's own row or column the one that comes in or goes is. */
const MENU_ACTIONS: Record<
  string,
  { of: "row" | "column"; adds: boolean; after: number }
> = {
  "Insert row above": { of: "row", adds: true, after: 0 },
  "Insert row below": { of: "row", adds: true, after: 1 },
  "Delete row": { of: "row", adds: false, after: 0 },
  "Insert column left": { of: "column", adds: true, after: 0 },
  "Insert column right": { of: "column", adds: true, after: 1 },
  "Delete column": { of: "column", adds: false, after: 0 },
};

type MenuAction = {
  of: "row" | "column";
  adds: boolean;
  /** Which row, the header being 0, or which column. */
  at: number;
};

/** Where a cell is: its table in the note, and its row, the header being 0,
 * and column there. */
type Place = { table: SyntaxNode; rows: Row[]; row: number; column: number };

/** An empty row put in as row `at`, the header being 0. It starts as the line
 * above it does, which is never the header's: that one has the list's mark. */
function rowInsertion(
  doc: Text,
  { table, rows }: Place,
  at: number,
): ChangeSpec | null {
  // Below the header comes the delimiter row, which is no row of the table.
  const above = at === 1 ? delimiterOf(doc, table) : rows[at - 1];
  const blanks = "  |".repeat(cellsIn(rows[0].text).length);
  return (
    above && {
      from: above.from + above.text.length,
      insert: `\n${above.mark}|${blanks}`,
    }
  );
}

/** The change to a table that a menu action asks for, or `null` when there is
 * none that leaves the other cells as they were. */
function menuChange(
  doc: Text,
  place: Place,
  { of, adds, at }: MenuAction,
): ChangeSpec | null {
  const { table, rows } = place;
  if (of === "row") {
    if (adds) {
      return rowInsertion(doc, place, at);
    }
    const line = doc.lineAt(rows[at].from);
    return { from: line.from - 1, to: line.to };
  }
  const delimiter = delimiterOf(doc, table);
  const columns = cellsIn(rows[0].text).length;
  if (!delimiter || (!adds && columns === 1)) {
    return null;
  }
  const changes: ChangeSpec[] = [];
  for (const row of [...rows, delimiter]) {
    const { from, text } = row;
    const filler = adds ? (row === delimiter ? "---" : "") : null;
    const next = lineWithColumn(text, at, columns, filler);
    if (next === null) {
      return null;
    }
    const { head, tail } = shared(text.split(""), next.split(""));
    changes.push({
      from: from + head,
      to: from + text.length - tail,
      insert: next.slice(head, next.length - tail),
    });
  }
  return changes;
}

/** Marks the changes made here, which `widgetWrites` lets through. */
const cellWrite = Annotation.define<boolean>();

/** Whether the widget writes a whole table. */
function isWholeTableWrite(tr: Transaction): boolean {
  const writes: Array<{ from: number; to: number; text: string }> = [];
  tr.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
    writes.push({ from, to, text: inserted.toString() });
  });
  const dashes = writes[0]?.text.split("\n")[1] ?? "";
  if (writes.length !== 1 || !/^\|(?: --- \|)+$/.test(dashes)) {
    return false;
  }
  const table = tableAt(tr.startState, writes[0].from);
  return table?.from === writes[0].from && table.to === writes[0].to;
}

/** Drops what the widget writes for a cell's edit. `CellWriter` writes those. */
const widgetWrites = EditorState.transactionFilter.of((tr) =>
  tr.docChanged &&
  !tr.annotation(cellWrite) &&
  // How the widget marks them.
  tr.isUserEvent("input.type") &&
  isWholeTableWrite(tr)
    ? []
    : tr,
);

export const CELL_SOURCE = ".cm-atomic-table-cell-source";
/** Spaces the widget would take away as they are typed. */
const LOOSE_SPACES = /^\s|\s$|\s\s/;

/** What a cell shows, as the widget reads it. */
const textOf = (source: HTMLElement) =>
  (source.textContent ?? "").replace(/\s+/g, " ").trim();

/** How far into a cell's text the caret is, or `null` when it is elsewhere. */
function caretIn(source: HTMLElement): number | null {
  const selection = window.getSelection();
  if (!selection?.focusNode || !source.contains(selection.focusNode)) {
    return null;
  }
  const range = document.createRange();
  range.selectNodeContents(source);
  range.setEnd(selection.focusNode, selection.focusOffset);
  return range.toString().length;
}

function putCaret(source: HTMLElement, offset: number): void {
  const walker = document.createTreeWalker(source, NodeFilter.SHOW_TEXT);
  let left = Math.min(offset, source.textContent?.length ?? 0);
  let node: Node = source;
  while (walker.nextNode()) {
    node = walker.currentNode;
    const { length } = node as globalThis.Text;
    if (left <= length) {
      break;
    }
    left -= length;
  }
  window.getSelection()?.collapse(node, left);
}

/** Go to a cell, as the widget does. */
function enterCell(source: HTMLElement): void {
  source.focus();
  const selection = window.getSelection();
  selection?.selectAllChildren(source);
  selection?.collapseToEnd();
}

/**
 * Lets a press on a link's text in a cell place the caret (#971). The inline
 * preview takes the last part of any link's text for the arrow it draws there
 * and keeps the caret out, but in a cell the arrow is an element of its own.
 * The press goes on as one on the cell itself, for which the inline preview
 * holds its drawing still until the button is up, as for any other.
 */
function pressLinkText(event: PointerEvent): void {
  const source = sourceOf(event);
  if (source && (event.target as Element).closest(".cm-atomic-link")) {
    event.stopImmediatePropagation();
    source.dispatchEvent(new PointerEvent("pointerdown", event));
  }
}

class CellWriter {
  readonly view: EditorView;
  /** What each cell shows for what the note has. */
  readonly shown = new WeakMap<HTMLElement, string>();
  /** Cells showing a loose space that the note does not have. */
  readonly loose = new Set<HTMLElement>();
  composing: HTMLElement | null = null;
  /** The cell whose menu was opened last. */
  menuCell: HTMLElement | null = null;
  drawing = false;
  destroyed = false;

  constructor(view: EditorView) {
    this.view = view;
    const { contentDOM } = view;
    // Before the inline preview's own listener on the same element, which this
    // plugin comes ahead of in the editor's extensions.
    view.dom.addEventListener("pointerdown", pressLinkText, true);
    contentDOM.addEventListener("focusout", this.onFocusOut);
    contentDOM.addEventListener("compositionstart", this.onCompositionStart);
    // Capturing, to come before the widget's own listeners on the cell.
    contentDOM.addEventListener("input", this.onEdit, true);
    contentDOM.addEventListener("compositionend", this.onEdit, true);
    contentDOM.addEventListener("paste", this.onPaste, true);
    contentDOM.addEventListener("keydown", this.onKeyDown, true);
    contentDOM.addEventListener("contextmenu", this.onContextMenu, true);
    // The widget puts its menu at the end of the page.
    contentDOM.ownerDocument.addEventListener("click", this.onMenuClick, true);
    queueMicrotask(this.catchUp);
  }

  onFocusOut = (event: Event) => {
    const source = sourceOf(event);
    if (source && this.loose.has(source)) {
      queueMicrotask(this.catchUp);
    }
  };

  onCompositionStart = (event: Event) => {
    this.composing = sourceOf(event);
  };

  onEdit = (event: Event) => {
    if (this.drawing) {
      return;
    }
    if (event.type === "compositionend") {
      // Wherever it ends: the cell may be gone by then.
      this.composing = null;
    }
    const source = sourceOf(event);
    if (!source) {
      return;
    }
    event.stopImmediatePropagation();
    if (this.composing === source || (event as InputEvent).isComposing) {
      // The word is written once it is composed.
      return;
    }
    this.write(source);
  };

  /** Paste as one line of plain text, as the widget does. */
  onPaste = (event: ClipboardEvent) => {
    const source = sourceOf(event);
    if (!source) {
      return;
    }
    event.preventDefault();
    event.stopImmediatePropagation();
    const text = (event.clipboardData?.getData("text/plain") ?? "")
      .replace(/\s+/g, " ")
      .trim();
    const selection = window.getSelection();
    if (!text || !selection?.rangeCount || caretIn(source) === null) {
      return;
    }
    const range = selection.getRangeAt(0);
    range.deleteContents();
    range.insertNode(document.createTextNode(text));
    range.collapse(false);
    selection.removeAllRanges();
    selection.addRange(range);
    this.write(source);
  };

  onContextMenu = (event: Event) => {
    this.menuCell =
      event.target instanceof Element
        ? event.target.closest<HTMLElement>(".cm-atomic-table :is(th, td)")
        : null;
  };

  /** Do what was chosen from the menu, before the widget does. */
  onMenuClick = (event: Event) => {
    const button =
      event.target instanceof Element
        ? event.target.closest(".cm-atomic-table-menu-item")
        : null;
    const action = MENU_ACTIONS[button?.textContent ?? ""];
    const place = action && this.menuCell && this.placeOf(this.menuCell);
    if (!place) {
      return;
    }
    const { of, adds, after } = action;
    const at = (of === "column" ? place.column : place.row) + after;
    const { doc } = this.view.state;
    const changes = menuChange(doc, place, { of, adds, at });
    if (!changes) {
      // Left to the widget, which keeps the last column, and has a way of its
      // own to write what cannot be written here.
      return;
    }
    event.stopImmediatePropagation();
    button!.closest(".cm-atomic-table-menu")?.remove();
    this.view.dispatch({ changes, userEvent: "input" });
  };

  /** Tab and Enter go to the next cell, or back with Shift, and in the last
   * one add a row. The widget would stop at a cell that is hidden. */
  onKeyDown = (event: KeyboardEvent) => {
    const source = sourceOf(event);
    if (!source || (event.key !== "Tab" && event.key !== "Enter")) {
      return;
    }
    event.stopImmediatePropagation();
    if (event.isComposing) {
      // The key is the input method's, to end the word with.
      return;
    }
    event.preventDefault();
    const cells = [
      ...source
        .closest(".cm-atomic-table")!
        .querySelectorAll<HTMLElement>(
          `:is(th, td):not([hidden]) > ${CELL_SOURCE}`,
        ),
    ];
    const next = cells.indexOf(source) + (event.shiftKey ? -1 : 1);
    if (next < 0) {
      source.blur();
    } else if (next < cells.length) {
      enterCell(cells[next]);
    } else {
      this.addRow(source);
    }
  };

  /** Add a row under the last one, and go to its first cell. */
  addRow(source: HTMLElement) {
    const place = this.placeOf(source.parentElement);
    const changes =
      place && rowInsertion(this.view.state.doc, place, place.rows.length);
    if (!changes) {
      return;
    }
    this.view.dispatch({ changes, userEvent: "input" });
    const cell = this.redrawn({ ...place, row: place.rows.length, column: 0 });
    if (cell) {
      enterCell(cell);
    }
  }

  /** The cell at a place, once the widget has built its table anew. */
  redrawn({ table: { from }, row, column }: Place): HTMLElement | null {
    this.catchUp();
    const drawn = drawnTables(this.view).find(
      ({ table }) => table.from === from,
    );
    const cell = drawn?.rows[row]?.tr.children[column];
    return cell?.querySelector<HTMLElement>(CELL_SOURCE) ?? null;
  }

  /** Write what a cell shows into the note, and draw it from there. */
  write(source: HTMLElement) {
    const cell = source.parentElement;
    const place = this.placeOf(cell);
    if (!cell || !place) {
      return;
    }
    const { column } = place;
    const row = place.rows[place.row];
    const old = textsIn(row.text)[column] ?? "";
    if (cell.dataset.raw !== old) {
      // The note changed under a word being composed. It is not the cell the
      // word was meant for, so the note stays as it is.
      this.draw(source, old);
      return;
    }
    const typed = textOf(source);
    const before =
      this.shown.get(source) ??
      shownIn(old)
        .map(({ char }) => char)
        .join("");
    const text = typedInto(old, before, typed);
    const next = text === old ? row.text : lineWithCell(row.text, column, text);
    if (next === null) {
      // Nowhere to write it: the cell goes back to what the note says.
      this.draw(source, old);
      return;
    }
    cell.dataset.raw = text;
    this.shown.set(source, typed);
    if (LOOSE_SPACES.test(source.textContent ?? "")) {
      this.loose.add(source);
    } else {
      const caret = caretIn(source);
      const length = source.textContent?.length ?? 0;
      this.draw(source, text, caret === null ? undefined : length - caret);
    }
    if (next === row.text) {
      return;
    }
    const { head, tail: same } = shared(row.text.split(""), next.split(""));
    // An insertion at the very start of the table falls outside its widget,
    // which is then built anew without the caret. A replacement does not.
    const tail = head === 0 ? Math.min(same, row.text.length - 1) : same;
    const caret = source === document.activeElement ? caretIn(source) : null;
    this.view.dispatch({
      changes: {
        from: row.from + head,
        to: row.from + row.text.length - tail,
        insert: next.slice(head, next.length - tail),
      },
      userEvent: "input.type",
      annotations: cellWrite.of(true),
    });
    // A pipe put in after a quote's or a list's mark is one more cell to the
    // widget, which then builds the table anew, without the caret.
    if (caret !== null && !source.isConnected) {
      const again = this.redrawn(place);
      if (again) {
        if (this.loose.has(source)) {
          again.textContent = source.textContent;
          this.loose.add(again);
        }
        again.focus();
        putCaret(again, caret);
        // On which the widget shows the marks around the caret.
        again.dispatchEvent(new MouseEvent("mouseup"));
      }
    }
  }

  placeOf(cell: HTMLElement | null): Place | null {
    const wrap = cell?.closest<HTMLElement>(".cm-atomic-table");
    const tr = cell?.closest("tr");
    if (!cell || !wrap || !tr || !this.view.contentDOM.contains(wrap)) {
      return null;
    }
    const { state } = this.view;
    const pos = this.view.posAtDOM(wrap);
    // An edit is not to be lost because the parser is not that far yet.
    const tree = ensureSyntaxTree(state, state.doc.lineAt(pos).to, 1000);
    const table = tableAt(state, pos, tree ?? undefined);
    const row = [...wrap.querySelectorAll("tr")].indexOf(tr);
    const rows = table ? rowsOf(state.doc, table) : [];
    return table && row < rows.length
      ? { table, rows, row, column: [...tr.children].indexOf(cell) }
      : null;
  }

  update(update: ViewUpdate) {
    if (
      update.docChanged ||
      update.viewportChanged ||
      update.transactions.some(treeGrew)
    ) {
      // The tables are drawn after this returns.
      queueMicrotask(this.catchUp);
    }
  }

  /** Bring the drawn tables up to the note. The widget keeps its cells while
   * the table has the same number of them, so an undo, or a change made
   * elsewhere, left the old text on screen. */
  catchUp = () => {
    if (this.destroyed) {
      return;
    }
    for (const { table, rows } of drawnTables(this.view)) {
      const alignments = alignmentsOf(this.view.state.doc, table);
      const columns = cellsIn(rows[0].text).length;
      rows.forEach(({ text, tr }) => {
        const texts = textsIn(text);
        [...tr.children].forEach((cell, column) => {
          if (cell instanceof HTMLElement) {
            // The widget counts the mark in front of the header as a cell.
            cell.hidden = column >= columns;
            cell.style.textAlign = alignments[column] ?? "";
            this.refresh(cell, texts[column] ?? "");
          }
        });
      });
    }
  };

  refresh(cell: HTMLElement, text: string) {
    const source = cell.querySelector<HTMLElement>(CELL_SOURCE);
    if (!source || source === this.composing) {
      return;
    }
    if (!this.shown.has(source)) {
      this.shown.set(source, textOf(source));
    }
    const left = this.loose.has(source) && source !== document.activeElement;
    if (cell.dataset.raw !== text || left) {
      this.draw(source, text);
    }
  }

  /** Have the widget draw a cell, with the caret as far from the end as
   * `afterCaret` says, or else where it was. */
  draw(source: HTMLElement, text: string, afterCaret?: number) {
    const caret = caretIn(source);
    source.textContent = text;
    // The one event on which the widget draws a cell whatever its state.
    this.drawing = true;
    source.dispatchEvent(new CompositionEvent("compositionend"));
    this.drawing = false;
    source.parentElement!.dataset.raw = text;
    this.loose.delete(source);
    this.shown.set(source, textOf(source));
    if (caret === null) {
      return;
    }
    if (source !== document.activeElement) {
      // The widget put the caret back in a cell that was left.
      window.getSelection()?.removeAllRanges();
      return;
    }
    const length = source.textContent?.length ?? 0;
    putCaret(
      source,
      afterCaret === undefined ? caret : Math.max(0, length - afterCaret),
    );
    // On which the widget shows the marks around the caret.
    source.dispatchEvent(new MouseEvent("mouseup"));
  }

  destroy() {
    this.destroyed = true;
    const { contentDOM } = this.view;
    this.view.dom.removeEventListener("pointerdown", pressLinkText, true);
    contentDOM.removeEventListener("focusout", this.onFocusOut);
    contentDOM.removeEventListener("compositionstart", this.onCompositionStart);
    contentDOM.removeEventListener("input", this.onEdit, true);
    contentDOM.removeEventListener("compositionend", this.onEdit, true);
    contentDOM.removeEventListener("paste", this.onPaste, true);
    contentDOM.removeEventListener("keydown", this.onKeyDown, true);
    contentDOM.removeEventListener("contextmenu", this.onContextMenu, true);
    contentDOM.ownerDocument.removeEventListener(
      "click",
      this.onMenuClick,
      true,
    );
  }
}

function sourceOf(event: Event): HTMLElement | null {
  return event.target instanceof Element
    ? event.target.closest<HTMLElement>(CELL_SOURCE)
    : null;
}

export const tableCells: Extension = [
  widgetWrites,
  ViewPlugin.fromClass(CellWriter),
];
