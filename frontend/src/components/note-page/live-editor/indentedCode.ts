// Draws code written with four spaces as a fenced block (#985). The library
// gives the lines of a fence a class, which carries the slab and the code's
// inks, and marks what is selected on it, since the slab hides the editor's own
// selection. It does neither for a `CodeBlock`, so both are done here.

import type { Extension } from "@codemirror/state";
import {
  Decoration,
  ViewPlugin,
  type DecorationSet,
  type EditorView,
  type ViewUpdate,
} from "@codemirror/view";

import { treeGrew, treeSoFar } from "./focusState";

const LINE = Decoration.line({ class: "cm-atomic-fenced-code" });
const SELECTED = Decoration.mark({ class: "cm-atomic-fenced-selection" });

function drawn(view: EditorView): DecorationSet {
  const { state, viewport } = view;
  const ranges: ReturnType<typeof LINE.range>[] = [];
  treeSoFar(state).iterate({
    ...viewport,
    enter: (node) => {
      if (node.name !== "CodeBlock") {
        return;
      }
      // The block begins after the spaces of its first line.
      const from = Math.max(state.doc.lineAt(node.from).from, viewport.from);
      const to = Math.min(node.to, viewport.to);
      for (let at = from; at <= to; at = state.doc.lineAt(at).to + 1) {
        ranges.push(LINE.range(state.doc.lineAt(at).from));
      }
      for (const selection of state.selection.ranges) {
        const start = Math.max(from, selection.from);
        const end = Math.min(to, selection.to);
        if (start < end) {
          ranges.push(SELECTED.range(start, end));
        }
      }
      return false;
    },
  });
  return Decoration.set(ranges, true);
}

export const indentedCode: Extension = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;

    constructor(view: EditorView) {
      this.decorations = drawn(view);
    }

    update(update: ViewUpdate) {
      if (
        update.docChanged ||
        update.viewportChanged ||
        update.selectionSet ||
        update.transactions.some(treeGrew)
      ) {
        this.decorations = drawn(update.view);
      }
    }
  },
  { decorations: (plugin) => plugin.decorations },
);
