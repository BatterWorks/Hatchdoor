// Several selections at once, which the find bar's Select all makes: one for
// each match, and what is typed goes to every one of them, in tables too (#985).
//
// Some of the editor library's keys read the main selection alone and leave
// that as the only one. While there are several, the keys here come first, and
// do what CodeMirror does for each.

import {
  completionStatus,
  deleteBracketPair,
  insertBracket,
} from "@codemirror/autocomplete";
import {
  deleteCharBackward,
  insertNewlineAndIndent,
} from "@codemirror/commands";
import {
  deleteMarkupBackward,
  insertNewlineContinueMarkup,
} from "@codemirror/lang-markdown";
import {
  EditorSelection,
  EditorState,
  Prec,
  Transaction,
  type ChangeSpec,
  type Extension,
  type SelectionRange,
  type TransactionSpec,
} from "@codemirror/state";
import { EditorView, keymap, ViewPlugin, type Command } from "@codemirror/view";

import { composeAside } from "./composeAside";
import { isWithin, treeSoFar } from "./focusState";
import { anyInRow, hasSeveral, inRow, isByHand, isDrawnAt } from "./tableCaret";
import { CELL_SOURCE, escapePipes } from "./tableCells";

const forSeveral =
  (...commands: Command[]) =>
  (view: EditorView) =>
    hasSeveral(view.state) && commands.some((command) => command(view));

const NUMBERED = new Set(["OrderedList"]);

/** Whether `text` ends in a backslash that escapes what comes next. */
const endsEscaping = (text: string) =>
  (/\\*$/.exec(text)?.[0].length ?? 0) % 2 === 1;

const escapedAt = (state: EditorState, pos: number) =>
  endsEscaping(state.sliceDoc(state.doc.lineAt(pos).from, pos));

/** Whether a pipe comes next, or backslashes and then a pipe. A backslash put
 * before them or taken away changes whether that pipe ends the cell. */
const beforePipe = (state: EditorState, pos: number) =>
  /^\\*\|/.test(state.sliceDoc(pos, state.doc.lineAt(pos).to));

/** `text` as it can stand in a table's cell at `range`: on one line, and with
 * no pipe that ends the cell. */
function forCell(
  state: EditorState,
  { from, to }: SelectionRange,
  text: string,
): { text: string; gap: string } {
  const before = escapedAt(state, from) ? "\\" : "";
  const cell = escapePipes(before + text.replace(/\s*[\r\n]+\s*/g, " "));
  let gap = "";
  if (beforePipe(state, to) && escapedAt(state, to) !== endsEscaping(cell)) {
    gap = endsEscaping(cell) ? " " : "\\";
  }
  return { text: cell.slice(before.length), gap };
}

/** Puts a text in the place of every selection: the same one, or of several
 * the one whose turn it is. The caret goes after it, unless it `hasLeft`: that
 * is, unless the editor's selection is another one. */
function replaceEach(
  view: EditorView,
  texts: string[],
  spec: TransactionSpec,
  selection = view.state.selection,
  hasLeft = !selection.eq(view.state.selection),
) {
  const { state } = view;
  const at = selection.eq(state.selection)
    ? state
    : // Unfiltered, or `onlySelectAll` would leave one of them.
      state.update({ selection, filter: false }).state;
  let turn = 0;
  const written = at.changeByRange((range) => {
    const text = texts[turn++ % texts.length];
    const typed = inRow(at, range)
      ? forCell(at, range, text)
      : { text, gap: "" };
    const insert = at.toText(typed.text + typed.gap);
    return {
      changes: { from: range.from, to: range.to, insert },
      range: EditorSelection.cursor(
        range.from + insert.length - typed.gap.length,
      ),
    };
  });
  view.dispatch(written, {
    // Which the changes move with them.
    ...(hasLeft && { selection: state.selection }),
    scrollIntoView: !hasLeft,
    ...spec,
  });
}

/** Whether the browser cannot be left to type at the selection: there are
 * several, or a table is drawn in the text's place. */
const cannotType = (state: EditorState) =>
  hasSeveral(state) || isDrawnAt(state, state.selection.main);

/** A row is one line, so no key breaks it. */
const keepRow: Command = ({ state }) => anyInRow(state);

/** Continues a list at every caret. Not a numbered one: each caret would
 * number the items below it again, on top of what the others wrote. */
const continueLists: Command = (view) =>
  !view.state.selection.ranges.some(({ head }) =>
    isWithin(treeSoFar(view.state).resolveInner(head, -1), NUMBERED),
  ) && insertNewlineContinueMarkup(view);

/** The find bar's Select all, and its key for the selected text, make several
 * selections. The other keys that could, such as `Ctrl+D`, leave one. */
const onlySelectAll = EditorState.transactionFilter.of((tr) =>
  tr.newSelection.ranges.length > 1 &&
  !hasSeveral(tr.startState) &&
  !["select.search.matches", "undo", "redo"].some((e) => tr.isUserEvent(e))
    ? [
        tr,
        {
          selection: EditorSelection.single(
            tr.newSelection.main.anchor,
            tr.newSelection.main.head,
          ),
          sequential: true,
        },
      ]
    : tr,
);

/** The parts of `[from, to]` that a caret touches without a cell's pipe or the
 * end of a line in between. */
function withinCells(state: EditorState, from: number, to: number) {
  const parts: { from: number; to: number }[] = [];
  let start = from;
  for (let at = from; at <= to; at += 1) {
    const char = state.sliceDoc(at, at + 1);
    if (at < to && char !== "\n" && (char !== "|" || escapedAt(state, at))) {
      continue;
    }
    if (state.selection.ranges.some((r) => r.from >= start && r.to <= at)) {
      parts.push({ from: start, to: at });
    }
    start = at + 1;
  }
  return parts.filter((part) => part.from < part.to);
}

/** Deleting in a cell stays in the cell, takes a pipe together with the
 * backslash before it, and leaves no backslash to escape the cell's own. */
const deleteInCell = EditorState.transactionFilter.of((tr) => {
  const { startState: state } = tr;
  if (!tr.isUserEvent("delete") || !anyInRow(state)) {
    return tr;
  }
  const kept: ChangeSpec[] = [];
  const more: ChangeSpec[] = [];
  let shorter = false;
  tr.changes.iterChanges((from, to, _fromNew, _toNew, insert) => {
    const ranges = state.selection.ranges.filter(
      (range) => range.from >= from && range.to <= to && inRow(state, range),
    );
    if (ranges.length === 0) {
      kept.push({ from, to, insert });
      return;
    }
    let parts = [{ from, to }];
    if (ranges.every((range) => range.empty)) {
      parts = withinCells(state, from, to);
      shorter ||= !(parts[0]?.from === from && parts[0].to === to);
    }
    for (const part of parts) {
      kept.push(part);
      let start = part.from;
      if (state.sliceDoc(start, start + 1) === "|" && escapedAt(state, start)) {
        start -= 1;
        more.push({ from: start, to: part.from });
      }
      const escapes = escapedAt(state, start);
      if (beforePipe(state, part.to) && escapedAt(state, part.to) !== escapes) {
        more.push(
          escapes
            ? { from: part.to, insert: " " }
            : { from: part.to, to: part.to + 1 },
        );
      }
    }
  });
  if (!shorter) {
    return [tr, { changes: more }];
  }
  return kept.length === 0
    ? []
    : [
        {
          changes: kept,
          userEvent: tr.annotation(Transaction.userEvent),
          scrollIntoView: tr.scrollIntoView,
        },
        { changes: more },
      ];
});

export const severalCarets: Extension = [
  EditorState.allowMultipleSelections.of(true),
  onlySelectAll,
  deleteInCell,
  // `Ctrl` with a click goes on putting the one caret there.
  EditorView.clickAddsSelectionRange.of(() => false),
  EditorView.updateListener.of(({ transactions, view }) => {
    if (!transactions.some((tr) => tr.isUserEvent("select.search.matches"))) {
      return;
    }
    // The button has the focus, and typing would go nowhere.
    view.focus();
  }),
  // A caret in a table's cell is the browser's, and the editor's selection
  // stays where it was. It is one caret all the same.
  ViewPlugin.define((view) => {
    const onFocusIn = ({ target }: FocusEvent) => {
      const { selection } = view.state;
      if (target !== view.contentDOM && selection.ranges.length > 1) {
        view.dispatch({ selection: { anchor: selection.main.head } });
      }
    };
    view.contentDOM.addEventListener("focusin", onFocusIn);
    return {
      destroy: () => view.contentDOM.removeEventListener("focusin", onFocusIn),
    };
  }),
  composeAside({ needed: cannotType, write: replaceEach }),
  Prec.highest([
    // Before the browser types. Where a table is drawn, it would write beside
    // the table or into what is drawn there, for one selection too.
    EditorView.domEventHandlers({
      beforeinput: (event, view) => {
        const { state } = view;
        if (
          !(cannotType(state) || anyInRow(state)) ||
          // A cell with the caret in it takes its own text.
          event.target !== view.contentDOM ||
          event.inputType !== "insertText" ||
          !event.data ||
          event.isComposing
        ) {
          return false;
        }
        const pair = insertBracket(state, event.data);
        if (pair) {
          view.dispatch(pair);
        } else {
          replaceEach(view, [event.data], { userEvent: "input.type" });
        }
        return true;
      },
      paste: (event, view) => {
        const { clipboardData: data, target } = event;
        const text = data?.getData("text/plain");
        if (
          !text ||
          data?.files.length ||
          (target as Element).closest(CELL_SOURCE) ||
          !anyInRow(view.state)
        ) {
          return false;
        }
        // A line for each, as CodeMirror does with what was cut from them.
        const lines = text.split(/\r\n?|\n/);
        const each = lines.length === view.state.selection.ranges.length;
        replaceEach(view, each ? lines : [text], { userEvent: "input.paste" });
        return true;
      },
    }),
    keymap.of([
      {
        key: "Enter",
        run: (view) =>
          (completionStatus(view.state) !== "active" && keepRow(view)) ||
          forSeveral(continueLists, insertNewlineAndIndent)(view),
        shift: keepRow,
      },
      { key: "Mod-Enter", run: keepRow },
      { mac: "Ctrl-o", run: keepRow },
      {
        key: "Backspace",
        run: (view) =>
          // The library would select the whole of a table that is being typed.
          ((hasSeveral(view.state) || isByHand(view.state)) &&
            (deleteBracketPair(view) ||
              deleteMarkupBackward(view) ||
              deleteCharBackward(view))) ||
          // The library selects the whole table from the end of its text.
          (view.state.selection.main.empty &&
            anyInRow(view.state) &&
            (deleteBracketPair(view) || deleteCharBackward(view))),
      },
    ]),
  ]),
];
