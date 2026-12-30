// Gives the note's lines the Reading view's spacing, indents and list markers
// (#852), so that switching view changes what you can do and not how the note
// looks.
//
// The Reading view spaces blocks with margins that collapse into each other.
// The editor has lines, and an empty one between two blocks. That empty line
// takes the height of the margin Reading puts there, so the space stays a line
// one can click and type in. Blocks with no empty line between them get the
// margin as padding, since CodeMirror measures padding and not margins.
//
// The numbers here are the margins and insets of the `.note-body` rules in
// `note-content.css`; type, colours and markers are drawn there. Callouts,
// code, diagrams, pictures and embeds have a drawing of their own in the
// editor: they, and the empty lines beside them, are left as they were.

import type { EditorState, Extension } from "@codemirror/state";
import {
  Decoration,
  ViewPlugin,
  type DecorationSet,
  type EditorView,
  type ViewUpdate,
} from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { CALLOUT_MARKER } from "./callouts";
import { treeGrew, treeSoFar } from "./focusState";

/** Above and below a block, in rem. */
type Margins = { above: number; below: number };

const HEADING_MARGINS: Margins[] = [
  { above: 2.4, below: 0.8 },
  { above: 2.6, below: 0.5 },
  { above: 1.8, below: 0.55 },
  { above: 1.6, below: 0.4 },
  { above: 1.2, below: 0.3 },
  { above: 1, below: 0.25 },
];
const PARAGRAPH: Margins = { above: 0, below: 1.2 };
const TABLE: Margins = { above: 1.6, below: 1.6 };
const RULE: Margins = { above: 0.5, below: 0.5 };
const QUOTE: Margins = { above: 1.8, below: 1.8 };
const NONE: Margins = { above: 0, below: 0 };
const LIST_BELOW = 1.2;
const NESTED_LIST: Margins = { above: 0.35, below: 0.65 };
const ITEM_BELOW = 0.4;
const NESTED_ITEM_BELOW = 0.18;
/** The space under the note's title. In Reading the first block's own space
 * is part of it, and only shows where it is the larger. */
const TITLE_BELOW = 2;
/** An empty line that opens the note: room for the caret, little more. */
const OPENING = 0.5;

const BULLET_INSET = 1.4;
const NUMBER_INSET = 1.9;
/** From the third numbered level on, where Roman numerals need the room. */
const ROMAN_INSET = 2.7;
/** The task box and its gap: `--task-inset` in `note-content.css`. */
const TASK_INSET = 1.6048;
const QUOTE_INSET = 1.4;
/** Above and below what a quote holds. */
const QUOTE_PADDING = 0.2;
const QUOTE_BAR_PX = 2;
/** A divider's line is this much taller than the 1px rule Reading draws, half
 * of it on each side, to leave its `---` something to be clicked on. */
const RULE_SPARE_PX = 13;

/** Drawn by a widget or a layer of its own, and left alone here. */
const EMBED_OR_FORMULA = /!\[|^\s*\$\$/;

/** A run of lines with nothing between them, and the margins around it. */
type Block = {
  first: number;
  last: number;
  /** `null` for a block this layer leaves alone. */
  margins: Margins | null;
  /** A widget stands in for its lines, which can carry no padding. */
  widget?: boolean;
  /** Already part of its height, taken off the space on both sides. */
  sparePx?: number;
};

/** What the lines inside a list item or a quote take from it. */
type Inside = {
  indentRem: number;
  indentPx: number;
  /** Where each quote's bar stands, as CSS lengths. */
  bars: string[];
  /** The lists around it, outermost first. */
  lists: Array<"bullet" | "number">;
  /** In a list whose items are not set apart by empty lines. */
  tight: boolean;
};

const OUTSIDE: Inside = {
  indentRem: 0,
  indentPx: 0,
  bars: [],
  lists: [],
  tight: false,
};

type Line = {
  classes: string[];
  style: string[];
  above: number;
  below: number;
};

const length = (rem: number, px: number) =>
  px === 0 ? `${+rem.toFixed(4)}rem` : `calc(${+rem.toFixed(4)}rem + ${px}px)`;

class Layout {
  readonly state: EditorState;
  readonly lines = new Map<number, Line>();
  readonly numbers: Array<{ from: number; to: number; marker: string }> = [];

  /** The part of the note in view. What lies outside is left out, but for the
   * block on either side, which the space beside it depends on. */
  readonly from: number;
  readonly to: number;

  constructor(state: EditorState, view: { from: number; to: number }) {
    this.state = state;
    this.from = view.from;
    this.to = view.to;
  }

  lineOf(pos: number): number {
    return this.state.doc.lineAt(pos).number;
  }

  line(number: number): Line {
    let line = this.lines.get(number);
    if (!line) {
      line = { classes: [], style: [], above: 0, below: 0 };
      this.lines.set(number, line);
    }
    return line;
  }

  isEmpty(number: number): boolean {
    return /^[\s>]*$/.test(this.state.doc.line(number).text);
  }

  /** The blocks from `first` on, up to the first one below the view. */
  blocksFrom(first: SyntaxNode | null, inside: Inside): Block[] {
    const blocks: Block[] = [];
    for (let node = first; node; node = node.nextSibling) {
      const { name } = node;
      if (name.endsWith("Mark") || name === "TaskMarker") {
        continue;
      }
      if (name === "BulletList" || name === "OrderedList") {
        blocks.push(...this.list(node, inside));
      } else if (name === "Blockquote") {
        blocks.push(...this.quote(node, inside));
      } else {
        blocks.push(this.leaf(node, inside));
      }
      if (node.from > this.to) {
        break;
      }
    }
    return blocks;
  }

  leaf(node: SyntaxNode, inside: Inside): Block {
    const block: Block = {
      first: this.lineOf(node.from),
      last: this.lineOf(node.to),
      margins: null,
    };
    const heading = /^(?:ATX|Setext)Heading([1-6])$/.exec(node.name);
    if (heading) {
      block.margins = HEADING_MARGINS[Number(heading[1]) - 1];
    } else if (node.name === "Table") {
      return { ...block, margins: TABLE, widget: true };
    } else if (node.name === "HorizontalRule") {
      block.margins = RULE;
      block.sparePx = RULE_SPARE_PX / 2;
    } else if (node.name === "Paragraph" || node.name === "Task") {
      if (EMBED_OR_FORMULA.test(this.state.sliceDoc(node.from, node.to))) {
        return block;
      }
      block.margins = inside.tight ? NONE : PARAGRAPH;
    } else {
      return block;
    }
    if (inside.indentRem > 0) {
      const text = node.name === "Paragraph" || node.name === "Task";
      for (let number = block.first; number <= block.last; number += 1) {
        const line = this.line(number);
        line.classes.push("live-editor-inset");
        line.style.push(
          `--inset: ${length(inside.indentRem, inside.indentPx)}`,
        );
        if (text && inside.lists.length > 0) {
          line.classes.push(
            inside.tight ? "live-editor-item" : "live-editor-item-loose",
          );
        }
      }
    }
    return block;
  }

  quote(node: SyntaxNode, inside: Inside): Block[] {
    const first = this.lineOf(node.from);
    const last = this.lineOf(node.to);
    if (CALLOUT_MARKER.test(this.state.doc.line(first).text)) {
      return [{ first, last, margins: null }];
    }
    const bars = [...inside.bars, length(inside.indentRem, inside.indentPx)];
    const blocks = this.blocksFrom(node.firstChild, {
      ...inside,
      indentRem: inside.indentRem + QUOTE_INSET,
      indentPx: inside.indentPx + QUOTE_BAR_PX,
      bars,
      tight: false,
    });
    for (let number = first; number <= last; number += 1) {
      const line = this.line(number);
      line.classes.push("live-editor-quote");
      // The outer quote runs last and would draw over the inner one's bars.
      // Not the `background` shorthand, which would take a code block's slab.
      if (!line.style.some((rule) => rule.startsWith("background-image:"))) {
        line.style.push(
          `background-image: ${bars
            .map(() => "linear-gradient(var(--hot), var(--hot))")
            .join(", ")}`,
          `background-position: ${bars.map((at) => `${at} 0`).join(", ")}`,
          `background-size: ${QUOTE_BAR_PX}px 100%`,
          "background-repeat: no-repeat",
        );
      }
    }
    const opening = blocks[0];
    const closing = blocks.at(-1);
    if (!opening || !closing) {
      return [{ first, last, margins: QUOTE }];
    }
    // The margins of what a quote holds stay inside it.
    if (opening.margins && !opening.widget) {
      this.line(opening.first).above += QUOTE_PADDING + opening.margins.above;
    }
    if (closing.margins && !closing.widget) {
      this.line(closing.last).below += QUOTE_PADDING + closing.margins.below;
    }
    opening.margins = {
      above: QUOTE.above,
      below: opening.margins?.below ?? 0,
    };
    closing.margins = {
      above: closing.margins?.above ?? 0,
      below: QUOTE.below,
    };
    return blocks;
  }

  list(node: SyntaxNode, inside: Inside): Block[] {
    const kind = node.name === "OrderedList" ? "number" : "bullet";
    const lists = [...inside.lists, kind] as Inside["lists"];
    const nested = inside.lists.length > 0;
    const items = node.getChildren("ListItem");
    const tight = !items.some((item, index) =>
      this.isLoose(item, items[index + 1]),
    );
    const numberDepth = lists.filter((list) => list === "number").length;
    const start = Number.parseInt(
      this.state.sliceDoc(node.from, node.from + 10),
      10,
    );
    const blocks: Block[] = [];
    for (const [index, item] of items.entries()) {
      const next = items[index + 1];
      if (next && next.to < this.from) {
        continue;
      }
      if (items[index - 1]?.from > this.to) {
        break;
      }
      const first = this.lineOf(item.from);
      const task = kind === "bullet" && item.getChild("Task") !== null;
      const inset = task
        ? TASK_INSET
        : kind === "bullet"
          ? BULLET_INSET
          : numberDepth > 2
            ? ROMAN_INSET
            : NUMBER_INSET;
      const own: Inside = {
        ...inside,
        indentRem: inside.indentRem + inset,
        lists,
        tight,
      };
      const found = this.blocksFrom(item.firstChild, own);
      if (found[0]?.first !== first) {
        // An item just begun, or one whose text starts on the next line.
        const line = this.line(first);
        line.classes.push("live-editor-inset", "live-editor-item");
        line.style.push(`--inset: ${length(own.indentRem, own.indentPx)}`);
        found.unshift({ first, last: first, margins: NONE });
      }
      const line = this.line(first);
      line.classes.push("live-editor-marked", `live-editor-${markerOf(lists)}`);
      line.style.push(`--marker: ${inset}rem`);
      if (kind === "number") {
        this.number(item, start + index, numberDepth);
      }
      this.crossOut(item);
      const closing = found.at(-1)!;
      if (closing.margins) {
        closing.margins = {
          ...closing.margins,
          below: Math.max(
            closing.margins.below,
            nested ? NESTED_ITEM_BELOW : ITEM_BELOW,
          ),
        };
      }
      blocks.push(...found);
    }
    const opening = blocks[0];
    if (nested && opening?.margins) {
      opening.margins = {
        ...opening.margins,
        above: Math.max(opening.margins.above, NESTED_LIST.above),
      };
    }
    const closing = blocks.at(-1);
    if (closing?.margins) {
      closing.margins = {
        ...closing.margins,
        below: Math.max(
          closing.margins.below,
          nested ? NESTED_LIST.below : LIST_BELOW,
        ),
      };
    }
    return blocks;
  }

  /** Whether empty lines set an item's blocks apart, or the item from the
   * next. One such item sets the whole list in paragraphs. */
  isLoose(item: SyntaxNode, next: SyntaxNode | undefined): boolean {
    const parts: SyntaxNode[] = [];
    for (let node = item.firstChild; node; node = node.nextSibling) {
      if (!node.name.endsWith("Mark")) {
        parts.push(node);
      }
    }
    if (next) {
      parts.push(next);
    }
    return parts.some(
      (part, index) => index > 0 && this.isEmpty(this.lineOf(part.from) - 1),
    );
  }

  /** Reading numbers a nested list with letters, then Roman numerals. */
  number(item: SyntaxNode, value: number, depth: number): void {
    const mark = item.getChild("ListMark");
    if (!mark) {
      return;
    }
    const marker = `${depth === 1 ? value : depth === 2 ? letters(value) : roman(value)}.`;
    if (marker !== this.state.sliceDoc(mark.from, mark.to)) {
      this.numbers.push({ from: mark.from, to: mark.to, marker });
    }
  }

  /** The library crosses out a done task's first line only. */
  crossOut(item: SyntaxNode): void {
    const task = item.getChild("Task");
    const box = task?.getChild("TaskMarker");
    if (!task || !box || !/x/i.test(this.state.sliceDoc(box.from, box.to))) {
      return;
    }
    const last = this.lineOf(task.to);
    for (let number = this.lineOf(task.from); number <= last; number += 1) {
      this.line(number).classes.push("live-editor-task-done");
    }
  }

  /** Put the space between blocks on the lines between them. */
  space(blocks: Block[], opensNote: boolean): void {
    const opening = blocks[0];
    if (opensNote && opening?.margins) {
      const above = Math.max(0, opening.margins.above - TITLE_BELOW);
      if (opening.first > 1) {
        this.gap(1, Math.max(OPENING, above), 0);
      } else if (!opening.widget) {
        this.line(1).above += above;
      }
    }
    for (const [index, below] of blocks.entries()) {
      const above = blocks[index - 1];
      if (!above?.margins || !below.margins) {
        continue;
      }
      const rem = Math.max(above.margins.below, below.margins.above);
      const spare = (above.sparePx ?? 0) + (below.sparePx ?? 0);
      if (below.first > above.last + 1) {
        this.gap(above.last + 1, rem, spare);
      } else if (rem > 0 && below.first > above.last) {
        if (above.widget) {
          this.line(below.first).above += rem;
        } else {
          this.line(above.last).below += rem;
        }
      }
    }
  }

  gap(number: number, rem: number, sparePx: number): void {
    const line = this.line(number);
    line.classes.push("live-editor-gap");
    line.style.push(`--gap: ${length(rem, -sparePx)}`);
  }

  decorations(): DecorationSet {
    const { doc } = this.state;
    const ranges = [];
    for (const [number, line] of this.lines) {
      const style = [...line.style];
      if (line.above > 0) {
        style.push(`padding-top: ${length(line.above, 0)}`);
      }
      if (line.below > 0) {
        style.push(`padding-bottom: ${length(line.below, 0)}`);
      }
      ranges.push(
        Decoration.line({
          class: line.classes.join(" "),
          attributes: { style: style.join("; ") },
        }).range(doc.line(number).from),
      );
    }
    for (const { from, to, marker } of this.numbers) {
      ranges.push(
        Decoration.mark({
          class: "live-editor-number",
          attributes: { style: `--number: "${marker}"` },
        }).range(from, to),
      );
    }
    return Decoration.set(ranges, true);
  }
}

/** Which marker the Reading view's rules give an item of the last list. */
function markerOf(lists: Inside["lists"]): string {
  if (lists.at(-1) === "number") {
    return lists.filter((list) => list === "number").length > 2
      ? "roman"
      : "numbered";
  }
  const bullets = lists.filter((list) => list === "bullet").length;
  const inNumbers = lists.indexOf("number");
  const since = inNumbers < 0 ? bullets : lists.length - 1 - inNumbers;
  return bullets > 2 ? "dot" : since > 1 ? "dash-short" : "dash";
}

function letters(value: number): string {
  let text = "";
  for (let rest = value; rest > 0; rest = Math.floor((rest - 1) / 26)) {
    text = String.fromCharCode(97 + ((rest - 1) % 26)) + text;
  }
  return text || String(value);
}

const ROMAN: Array<[number, string]> = [
  [1000, "m"],
  [900, "cm"],
  [500, "d"],
  [400, "cd"],
  [100, "c"],
  [90, "xc"],
  [50, "l"],
  [40, "xl"],
  [10, "x"],
  [9, "ix"],
  [5, "v"],
  [4, "iv"],
  [1, "i"],
];

function roman(value: number): string {
  if (value < 1 || value > 3999) {
    return String(value);
  }
  let text = "";
  let rest = value;
  for (const [size, numeral] of ROMAN) {
    while (rest >= size) {
      text += numeral;
      rest -= size;
    }
  }
  return text;
}

/** The look of the blocks in view. The editor lays no other line out, so the
 * rest would cost every key its time and show nothing. */
function lookOf(view: EditorView): DecorationSet {
  const layout = new Layout(view.state, view.viewport);
  const note = treeSoFar(view.state).topNode;
  const inView = note.childAfter(layout.from) ?? note.lastChild;
  // The block above says how tall the empty line between the two is.
  const first = inView?.prevSibling ?? inView;
  layout.space(layout.blocksFrom(first, OUTSIDE), first?.prevSibling == null);
  return layout.decorations();
}

export const readingLook: Extension = ViewPlugin.fromClass(
  class {
    look: DecorationSet;

    constructor(view: EditorView) {
      this.look = lookOf(view);
    }

    update(update: ViewUpdate) {
      if (
        update.docChanged ||
        update.viewportChanged ||
        update.transactions.some(treeGrew)
      ) {
        this.look = lookOf(update.view);
      }
    }
  },
  { decorations: (plugin) => plugin.look },
);
