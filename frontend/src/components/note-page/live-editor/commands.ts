// Editing commands the toolbar, the keyboard bar and the keymap share. Each
// is a plain function over the view, so one gesture has one implementation
// whether it came from a key, a button above the keyboard, or the floating
// toolbar.

import {
  EditorSelection,
  Prec,
  type EditorState,
  type Line,
  type SelectionRange,
} from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";

/**
 * Wrap the selection in `left`…`right`, or unwrap it when it already is. With
 * nothing selected the markers go in around the caret, so typing continues
 * inside them. Of several selections, each is wrapped, and they are unwrapped
 * once all of them are.
 */
export function wrapSelection(
  view: EditorView,
  left: string,
  right = left,
): boolean {
  const { state } = view;
  const isWrapped = ({ from, to }: SelectionRange) =>
    state.sliceDoc(Math.max(0, from - left.length), from) === left &&
    state.sliceDoc(to, to + right.length) === right;
  const unwrap = state.selection.ranges.every(isWrapped);
  view.dispatch(
    state.changeByRange((range) => {
      const { from, to } = range;
      if (unwrap) {
        return {
          changes: [
            { from: from - left.length, to: from },
            { from: to, to: to + right.length },
          ],
          range: EditorSelection.range(from - left.length, to - left.length),
        };
      }
      if (isWrapped(range)) {
        return { range };
      }
      return {
        changes: [
          { from, insert: left },
          { from: to, insert: right },
        ],
        range: EditorSelection.range(from + left.length, to + left.length),
      };
    }),
    { userEvent: "input" },
  );
  view.focus();
  return true;
}

/** `[text](url)` around the selection, with `url` selected for typing over. */
export function insertLink(view: EditorView): boolean {
  const { state } = view;
  view.dispatch(
    state.changeByRange(({ from, to }) => {
      const text = state.sliceDoc(from, to) || "link text";
      const urlStart = from + text.length + 3;
      return {
        changes: { from, to, insert: `[${text}](url)` },
        range: EditorSelection.range(urlStart, urlStart + 3),
      };
    }),
    { userEvent: "input" },
  );
  view.focus();
  return true;
}

/** The lines `ranges` stand on, each once. */
function linesOf(
  state: EditorState,
  ranges: readonly SelectionRange[],
): Line[] {
  const lines = new Map<number, Line>();
  for (const { from, to } of ranges) {
    const last = state.doc.lineAt(to).number;
    for (let n = state.doc.lineAt(from).number; n <= last; n += 1) {
      lines.set(n, state.doc.line(n));
    }
  }
  return [...lines.values()];
}

/** The line of each caret. */
const caretLines = ({ state }: EditorView) =>
  linesOf(
    state,
    state.selection.ranges.map(({ head }) => EditorSelection.cursor(head)),
  );

const LINE_PREFIX =
  /^(\s*)((?:[-*+]|\d+\.)\s+(?:\[[ xX]\]\s+)?|#{1,6}\s+|>\s*(?:\[![a-z]+\]\s*)?)?/;

/**
 * Replace the line's leading Markdown prefix (list marker, task box, heading
 * hashes, quote arrow) with `prefix`. The same prefix twice turns it off, so
 * a bullet button toggles.
 */
export function setLinePrefix(view: EditorView, prefix: string): boolean {
  const lines = caretLines(view).map((line) => {
    const [whole = "", indent = "", existing = ""] =
      LINE_PREFIX.exec(line.text) ?? [];
    return { from: line.from, to: line.from + whole.length, indent, existing };
  });
  const next = lines.every(({ existing }) => existing === prefix) ? "" : prefix;
  view.dispatch({
    changes: lines.map(({ from, to, indent }) => ({
      from,
      to,
      insert: indent + next,
    })),
    userEvent: "input",
  });
  view.focus();
  return true;
}

/** Two spaces in or out at the start of every line the selection touches. */
export function indentLines(view: EditorView, deeper: boolean): boolean {
  const changes = [];
  for (const line of linesOf(view.state, view.state.selection.ranges)) {
    if (deeper) {
      changes.push({ from: line.from, insert: "  " });
    } else {
      const spaces = /^ {1,2}/.exec(line.text)?.[0].length ?? 0;
      if (spaces > 0) {
        changes.push({ from: line.from, to: line.from + spaces });
      }
    }
  }
  if (changes.length === 0) {
    return false;
  }
  view.dispatch({ changes, userEvent: "input" });
  view.focus();
  return true;
}

/** Whether every caret's line is a list item, where Tab means indentation. */
function inListItem(view: EditorView): boolean {
  return caretLines(view).every(({ text }) =>
    /^\s*(?:[-*+]|\d+\.)\s/.test(text),
  );
}

/**
 * Bold, italic, code, strikethrough and link on the usual keys, and Tab as
 * list indentation. Above the defaults, which bind Mod-i and Tab to motion.
 */
export const markKeymap = Prec.high(
  keymap.of([
    { key: "Mod-b", run: (view) => wrapSelection(view, "**") },
    { key: "Mod-i", run: (view) => wrapSelection(view, "*") },
    { key: "Mod-e", run: (view) => wrapSelection(view, "`") },
    { key: "Mod-Shift-x", run: (view) => wrapSelection(view, "~~") },
    // A link around the selection. With nothing selected the key is left to
    // the app, where it opens search as the top bar says: it used to do both
    // at once, writing "[link text](url)" into the note and saving it while
    // search opened over the top (#844).
    {
      key: "Mod-k",
      run: (view) =>
        view.state.selection.main.empty ? false : insertLink(view),
    },
    {
      key: "Tab",
      run: (view) => (inListItem(view) ? indentLines(view, true) : false),
    },
    {
      key: "Shift-Tab",
      run: (view) => (inListItem(view) ? indentLines(view, false) : false),
    },
  ]),
);
