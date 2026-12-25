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
} from "@codemirror/state";
import { EditorView, keymap, ViewPlugin, type Command } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { isWithin, treeSoFar } from "./focusState";
import { CELL_SOURCE, escapePipes } from "./tableCells";

export const hasSeveral = (state: EditorState) =>
  state.selection.ranges.length > 1;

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

/** The table a selection begins in, which is drawn in place of its text. A
 * caret right before it is outside. */
function tableAt(state: EditorState, { from, empty }: SelectionRange) {
  let node: SyntaxNode | null = treeSoFar(state).resolveInner(
    from,
    empty ? -1 : 1,
  );
  while (node && node.name !== "Table") {
    node = node.parent;
  }
  return node;
}

/** The marks of quotes and lists, and the pipe a row may open with. */
const ROW_START = /^(?:[\s>]|[-*+]\s|\d+[.)]\s)*\|/;

/** Whether a selection is in one row of a table. A caret is when it is in one
 * of its cells: after the last pipe comes no cell, unless one is missing. */
function inRow(state: EditorState, range: SelectionRange): boolean {
  const table = tableAt(state, range);
  const line = state.doc.lineAt(range.from);
  if (!table || range.to > line.to) {
    return false;
  }
  if (!range.empty) {
    return true;
  }
  const before = state.sliceDoc(line.from, range.from);
  const pipes = before.replace(/\\[\s\S]/g, "").split("|").length - 1;
  const cell = pipes - (ROW_START.test(before) ? 1 : 0);
  // The row of dashes has a run of them for each column.
  const dashes = state.doc.line(state.doc.lineAt(table.from).number + 1).text;
  return cell < (dashes.match(/:?-+:?(?=\s*(?:\||$))/g)?.length ?? 0);
}

const anyInRow = (state: EditorState) =>
  state.selection.ranges.some((range) => inRow(state, range));

/** `text` as it can stand in a table's cell at `range`: on one line, and with
 * no pipe that ends the cell. */
function forCell(
  state: EditorState,
  { from, to }: SelectionRange,
  text: string,
): { text: string; gap: string } {
  const before = escapedAt(state, from) ? "\\" : "";
  const cell = escapePipes(before + text.replace(/\s*[\r\n]+\s*/g, " "));
  return {
    text: cell.slice(before.length),
    // A backslash right before the cell's own pipe would take it.
    gap: endsEscaping(cell) && state.sliceDoc(to, to + 1) === "|" ? " " : "",
  };
}

/** Puts a text in the place of every selection: the same one, or of several
 * the one whose turn it is. */
function replaceEach(view: EditorView, texts: string[], userEvent: string) {
  const { state } = view;
  let turn = 0;
  view.dispatch(
    state.changeByRange((range) => {
      const text = texts[turn++ % texts.length];
      const typed = inRow(state, range)
        ? forCell(state, range, text)
        : { text, gap: "" };
      const insert = state.toText(typed.text + typed.gap);
      return {
        changes: { from: range.from, to: range.to, insert },
        range: EditorSelection.cursor(
          range.from + insert.length - typed.gap.length,
        ),
      };
    }),
    { userEvent, scrollIntoView: true },
  );
}

/** Whether a new line would break a row. One at the end of the last row does
 * not, and a note that ends there goes on that way. */
const newLineBreaksRow = (state: EditorState) =>
  state.selection.ranges.some(
    (range) =>
      inRow(state, range) &&
      !(range.empty && range.from === tableAt(state, range)?.to),
  );

const keepRow: Command = ({ state }) => newLineBreaksRow(state);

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

/** Deleting in a cell stays in the cell, takes a pipe together with the
 * backslash before it, and leaves no backslash to escape the cell's own. */
const deleteInCell = EditorState.transactionFilter.of((tr) => {
  const { startState: state } = tr;
  if (!tr.isUserEvent("delete") || !anyInRow(state)) {
    return tr;
  }
  const kept: ChangeSpec[] = [];
  const more: ChangeSpec[] = [];
  let leavesCell = false;
  tr.changes.iterChanges((from, to, _fromNew, _toNew, insert) => {
    const range = state.selection.ranges.find(
      (one) => one.from >= from && one.to <= to,
    );
    if (range && inRow(state, range)) {
      const line = state.doc.lineAt(range.from);
      let bare = from < line.from || to > line.to;
      for (let at = from; !bare && at < to; at += 1) {
        bare = state.sliceDoc(at, at + 1) === "|" && !escapedAt(state, at);
      }
      if (bare && range.empty) {
        leavesCell = true;
        return;
      }
      let start = from;
      if (state.sliceDoc(from, from + 1) === "|" && escapedAt(state, from)) {
        start -= 1;
        more.push({ from: start, to: from });
      }
      if (state.sliceDoc(to, to + 1) === "|") {
        const escapes = escapedAt(state, start);
        if (escapedAt(state, to) && !escapes) {
          more.push({ from: to, to: to + 1 });
        } else if (!escapedAt(state, to) && escapes) {
          more.push({ from: to, insert: " " });
        }
      }
    }
    kept.push({ from, to, insert });
  });
  if (!leavesCell) {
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
    // An input method has nothing to compose in where a table is drawn.
    const { ranges } = view.state.selection;
    const outside = ranges.findIndex((range) => !tableAt(view.state, range));
    if (outside !== -1 && tableAt(view.state, view.state.selection.main)) {
      view.dispatch({ selection: EditorSelection.create(ranges, outside) });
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
  Prec.highest([
    // Before the browser types. With the find bar's match in a table, it would
    // write beside the table or into what is drawn there, for one match too.
    EditorView.domEventHandlers({
      beforeinput: (event, view) => {
        const { state } = view;
        const { main } = state.selection;
        if (
          !(
            hasSeveral(state) ||
            anyInRow(state) ||
            (!main.empty && tableAt(state, main))
          ) ||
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
          replaceEach(view, [event.data], "input.type");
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
          !newLineBreaksRow(view.state)
        ) {
          return false;
        }
        // A line for each, as CodeMirror does with what was cut from them.
        const lines = text.split(/\r\n?|\n/);
        const each = lines.length === view.state.selection.ranges.length;
        replaceEach(view, each ? lines : [text], "input.paste");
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
          forSeveral(
            deleteBracketPair,
            deleteMarkupBackward,
            deleteCharBackward,
          )(view) ||
          // The library selects the whole table from the end of its text.
          (view.state.selection.main.empty &&
            anyInRow(view.state) &&
            (deleteBracketPair(view) || deleteCharBackward(view))),
      },
    ]),
  ]),
];
