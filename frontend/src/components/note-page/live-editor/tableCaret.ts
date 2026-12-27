// What a caret in a table's text is doing there: writing the table by hand, or
// typing in a cell of a drawn one (#985, #996).
//
// The library draws a table in place of its text as soon as the text reads as
// one, which is while its second line is still being typed. The caret then had
// no text to stand in, and the browser put the next keys before the table. Here
// a table stays as written from the key that puts the caret in it until the
// caret has left it.

import { tables as libraryTables } from "@atomic-editor/editor";
import { invertedEffects } from "@codemirror/commands";
import {
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
  type SelectionRange,
  type Transaction,
} from "@codemirror/state";
import { EditorView, type DecorationSet } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { focusField, treeSoFar } from "./focusState";

export const hasSeveral = (state: EditorState) =>
  state.selection.ranges.length > 1;

function tableNear(state: EditorState, pos: number, side: -1 | 1) {
  let node: SyntaxNode | null = treeSoFar(state).resolveInner(pos, side);
  while (node && node.name !== "Table") {
    node = node.parent;
  }
  return node;
}

/** The table a selection begins in. A caret right before it is outside. */
const tableAt = (state: EditorState, { from, empty }: SelectionRange) =>
  tableNear(state, from, empty ? -1 : 1);

/* ── In a cell ────────────────────────────────────────────────────────── */

/** Undo came back to where `overSelection` held. */
const overAgain = StateEffect.define<void>();

/** Whether the one caret came into a table's row by typing over or deleting a
 * selection there, and has not left the table since. A caret that came there
 * in another way is one that writes the table by hand, and its pipes and new
 * lines are the table's own. */
const overSelection = StateField.define<boolean>({
  create: () => false,
  update: (value, tr) => {
    if (tr.effects.some((effect) => effect.is(overAgain))) {
      return true;
    }
    if (!tr.docChanged && !tr.selection) {
      return value;
    }
    return (
      anyInRow(tr.startState) &&
      (tr.docChanged || tableAt(tr.startState, tr.newSelection.main) !== null)
    );
  },
  provide: (field) =>
    invertedEffects.of((tr) =>
      tr.docChanged && tr.startState.field(field) ? [overAgain.of()] : [],
    ),
});

/** Whether a selection is in one row of a drawn table, or a caret in what was
 * one. Nobody writes a table with several carets. */
export function inRow(state: EditorState, range: SelectionRange): boolean {
  return (
    !isByHand(state) &&
    (!range.empty || hasSeveral(state) || state.field(overSelection)) &&
    range.to <= state.doc.lineAt(range.from).to &&
    tableAt(state, range) !== null
  );
}

export const anyInRow = (state: EditorState) =>
  state.selection.ranges.some((range) => inRow(state, range));

/* ── By hand ──────────────────────────────────────────────────────────── */

/** Whether the text of a table came in with this change, as from the `/` menu
 * or a paste. Such a table is finished, and is drawn at once. */
function cameWhole(tr: Transaction, table: SyntaxNode): boolean {
  let whole = false;
  tr.changes.iterChangedRanges((_fromA, _toA, from, to) => {
    whole ||= from <= table.from && to >= table.to;
  });
  return whole;
}

/** Whether the caret is on an empty line right under `table`, where the next
 * row goes. In a quote, that line has the quote's mark. */
function isUnder(state: EditorState, table: SyntaxNode): boolean {
  const line = state.doc.lineAt(state.selection.main.head);
  return (
    line.number === state.doc.lineAt(table.to).number + 1 &&
    /^[\s>]*$/.test(line.text)
  );
}

/** Where the table starts that the caret writes by hand. */
const byHand = StateField.define<number | null>({
  create: () => null,
  update: (value, tr) => {
    if (!tr.docChanged && !tr.selection) {
      return value;
    }
    const { startState: before, state, newSelection } = tr;
    const { main } = newSelection;
    if (newSelection.ranges.length > 1 || tr.isUserEvent("select.search")) {
      return null;
    }
    if (value !== null) {
      const at = tr.changes.mapPos(value, -1);
      const table =
        (tr.docChanged && tableNear(state, main.head, -1)) ||
        tableNear(state, at, 1);
      if (
        table &&
        ((main.from <= table.to && main.to >= table.from) ||
          newSelection.eq(before.selection) ||
          (tr.docChanged && main.empty && isUnder(state, table)))
      ) {
        return table.from;
      }
      return null;
    }
    if (
      !tr.docChanged ||
      !main.empty ||
      // A cell's own text changes the note too, with the focus in the cell.
      !before.field(focusField) ||
      anyInRow(before) ||
      tr.effects.some((effect) => effect.is(overAgain))
    ) {
      return null;
    }
    const table = tableAt(state, main);
    return table && !cameWhole(tr, table) ? table.from : null;
  },
});

/** Whether the caret writes a table by hand, which shows as written. Leaving
 * the editor draws it, as it does everything else. */
export const isByHand = (state: EditorState) =>
  state.field(byHand) !== null && state.field(focusField);

/** The library's table widgets, but for the table that is written by hand.
 *
 * The library offers no way to leave one out, so its own field is taken over
 * from what it was defined with, which CodeMirror keeps on it but does not
 * document. */
const splitTables = (config?: Parameters<typeof libraryTables>[0]) => {
  const [field, ...rest] = libraryTables(config) as Extension[];
  return {
    field: field as unknown as {
      spec: Parameters<typeof StateField.define<DecorationSet>>[0];
    },
    rest,
  };
};
const widgets = StateField.define<DecorationSet>({
  ...splitTables().field.spec,
  provide: (field) =>
    EditorView.decorations.compute([field, byHand, focusField], drawn),
});

function drawn(state: EditorState): DecorationSet {
  const all = state.field(widgets);
  const at = state.field(byHand);
  return at !== null && isByHand(state)
    ? all.update({ filter: (from, to) => at < from || at > to })
    : all;
}

/** Whether a table is drawn where `range` begins, its edges included. There is
 * no text on the page there for the browser to type in. */
export function isDrawnAt(state: EditorState, { from }: SelectionRange) {
  let found = false;
  drawn(state).between(from, from, () => {
    found = true;
    return false;
  });
  return found;
}

/** The library's `tables`, which leaves a table that is being written alone. */
export const tables = (
  config: Parameters<typeof libraryTables>[0],
): Extension => [overSelection, byHand, widgets, ...splitTables(config).rest];
