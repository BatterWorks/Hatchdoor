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
  type Extension,
  type SelectionRange,
} from "@codemirror/state";
import { EditorView, keymap, ViewPlugin, type Command } from "@codemirror/view";
import { isWithin, treeSoFar } from "./focusState";
import { escapePipes } from "./tableCells";

export const hasSeveral = (state: EditorState) =>
  state.selection.ranges.length > 1;

const forSeveral =
  (...commands: Command[]) =>
  (view: EditorView) =>
    hasSeveral(view.state) && commands.some((command) => command(view));

const TABLE = new Set(["Table"]);
const NUMBERED = new Set(["OrderedList"]);

/** Whether a selection is in a table, which is drawn in place of its text. A
 * caret before the table, or after its last pipe, is not. */
function inTable(state: EditorState, { from, empty }: SelectionRange): boolean {
  const node = treeSoFar(state).resolveInner(from, empty ? -1 : 1);
  if (!isWithin(node, TABLE)) {
    return false;
  }
  const line = state.doc.lineAt(from);
  return (
    !empty || from < line.to || !/\|\s*$/.test(state.sliceDoc(line.from, from))
  );
}

const anyInTable = (state: EditorState) =>
  state.selection.ranges.some((range) => inTable(state, range));

/** Whether `text` ends in a backslash that escapes what comes next. */
const endsEscaping = (text: string) =>
  (/\\*$/.exec(text)?.[0].length ?? 0) % 2 === 1;

/** `text` as it can stand in a table's cell at `range`: on one line, and with
 * no pipe that ends the cell. */
function forCell(
  state: EditorState,
  { from, to }: SelectionRange,
  text: string,
): { text: string; gap: string } {
  const escaped = endsEscaping(
    state.sliceDoc(state.doc.lineAt(from).from, from),
  );
  const before = escaped ? "\\" : "";
  const cell = escapePipes(before + text.replace(/\s*[\r\n]+\s*/g, " "));
  return {
    text: cell.slice(before.length),
    // A backslash right before the cell's own pipe would take it.
    gap: endsEscaping(cell) && state.sliceDoc(to, to + 1) === "|" ? " " : "",
  };
}

/** Puts `text` in the place of every selection. */
function replaceEach(view: EditorView, text: string, userEvent: string) {
  const { state } = view;
  view.dispatch(
    state.changeByRange((range) => {
      const typed = inTable(state, range)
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

/** A row is one line, so in a table no key makes a new one. */
const keepRow: Command = ({ state }) =>
  anyInTable(state) && completionStatus(state) !== "active";

/** Continues a list at every caret. Not a numbered one: each caret would
 * number the items below it again, on top of what the others wrote. */
const continueLists: Command = (view) =>
  !view.state.selection.ranges.some(({ head }) =>
    isWithin(treeSoFar(view.state).resolveInner(head, -1), NUMBERED),
  ) && insertNewlineContinueMarkup(view);

/** Only what is asked for here makes several selections. The other keys that
 * could, such as `Ctrl+D`, go on leaving one. */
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

/** Deleting from a caret in a cell stays in the cell, and takes a pipe
 * together with the backslash before it. */
const deleteInCell = EditorState.transactionFilter.of((tr) => {
  const { startState: state } = tr;
  if (!tr.isUserEvent("delete") || !anyInTable(state)) {
    return tr;
  }
  let leavesCell = false;
  const backslashes: { from: number; to: number }[] = [];
  tr.changes.iterChanges((from, to) => {
    const caret = state.selection.ranges.find(
      (range) => range.empty && range.from >= from && range.from <= to,
    );
    if (!caret || !inTable(state, caret)) {
      return;
    }
    const line = state.doc.lineAt(caret.from);
    if (from < line.from || to > line.to) {
      leavesCell = true;
      return;
    }
    for (let at = from; at < to; at += 1) {
      if (state.sliceDoc(at, at + 1) !== "|") {
        continue;
      }
      if (!endsEscaping(state.sliceDoc(line.from, at))) {
        leavesCell = true;
      } else if (at === from) {
        backslashes.push({ from: at - 1, to: at });
      }
    }
    // The backslash alone would leave its pipe to end the cell.
    if (
      state.sliceDoc(to, to + 1) === "|" &&
      endsEscaping(state.sliceDoc(line.from, to))
    ) {
      backslashes.push({ from: to, to: to + 1 });
    }
  });
  return leavesCell ? [] : [tr, { changes: backslashes }];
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
    const outside = ranges.findIndex((range) => !inTable(view.state, range));
    if (outside !== -1 && inTable(view.state, view.state.selection.main)) {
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
        if (
          !(hasSeveral(state) || anyInTable(state)) ||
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
          replaceEach(view, event.data, "input.type");
        }
        return true;
      },
      paste: (event, view) => {
        const { clipboardData: data, target } = event;
        const text = data?.getData("text/plain");
        if (
          !text ||
          data?.files.length ||
          target !== view.contentDOM ||
          !anyInTable(view.state)
        ) {
          return false;
        }
        replaceEach(view, text, "input.paste");
        return true;
      },
    }),
    keymap.of([
      {
        key: "Enter",
        run: (view) =>
          keepRow(view) ||
          forSeveral(continueLists, insertNewlineAndIndent)(view),
        shift: keepRow,
      },
      { key: "Mod-Enter", run: keepRow },
      {
        key: "Backspace",
        run: forSeveral(
          deleteBracketPair,
          deleteMarkupBackward,
          deleteCharBackward,
        ),
      },
    ]),
  ]),
];
