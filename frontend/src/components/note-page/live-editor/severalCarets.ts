// Several selections at once, which the find bar's Select all makes: one for
// each match, and what is typed goes to every one of them, in tables too (#985).
//
// Some of the editor library's keys read the main selection alone and leave
// that as the only one. While there are several, the keys here come first, and
// do what CodeMirror does for each.

import { deleteBracketPair, insertBracket } from "@codemirror/autocomplete";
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
} from "@codemirror/state";
import { EditorView, keymap, ViewPlugin, type Command } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { treeSoFar } from "./focusState";

export const hasSeveral = (state: EditorState) =>
  state.selection.ranges.length > 1;

const forSeveral =
  (...commands: Command[]) =>
  (view: EditorView) =>
    hasSeveral(view.state) && commands.some((command) => command(view));

/** Whether `pos` is in a table, which is drawn in place of its text. */
function inTable(state: EditorState, pos: number): boolean {
  for (
    let node: SyntaxNode | null = treeSoFar(state).resolveInner(pos, 1);
    node;
    node = node.parent
  ) {
    if (node.name === "Table") {
      return true;
    }
  }
  return false;
}

export const severalCarets: Extension = [
  EditorState.allowMultipleSelections.of(true),
  // `Ctrl` with a click goes on putting the one caret there.
  EditorView.clickAddsSelectionRange.of(() => false),
  EditorView.updateListener.of(({ transactions, view }) => {
    if (!transactions.some((tr) => tr.isUserEvent("select.search.matches"))) {
      return;
    }
    // An input method has nothing to compose in where a table is drawn.
    const { ranges } = view.state.selection;
    const main = ranges.findIndex(({ from }) => !inTable(view.state, from));
    if (main > 0) {
      view.dispatch({ selection: EditorSelection.create(ranges, main) });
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
          !(hasSeveral(state) || inTable(state, state.selection.main.from)) ||
          // A cell with the caret in it takes its own text.
          event.target !== view.contentDOM ||
          event.inputType !== "insertText" ||
          !event.data ||
          event.isComposing
        ) {
          return false;
        }
        view.dispatch(
          insertBracket(state, event.data) ??
            state.update(state.replaceSelection(event.data), {
              userEvent: "input.type",
              scrollIntoView: true,
            }),
        );
        return true;
      },
    }),
    keymap.of([
      {
        key: "Enter",
        run: forSeveral(insertNewlineContinueMarkup, insertNewlineAndIndent),
      },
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
