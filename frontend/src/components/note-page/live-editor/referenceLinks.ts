// Links that take their address from a definition elsewhere in the note:
// `[text][label]`, `[label][]` and `[label]` (#1004). The inline preview draws
// their text as a link, but it leaves the label standing beside it and opens
// only a link that holds its own address.

import type { Extension, EditorState, Range } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { linkDestination } from "../markdownLinks";
import { caretAwareField, caretTouches, treeSoFar } from "./focusState";
import { referencesIn, type References } from "./imageWidgets";

type Written = (from: number, to: number) => string;

function closingBracket(link: SyntaxNode, written: Written) {
  return link
    .getChildren("LinkMark")
    .find(({ from, to }) => written(from, to) === "]");
}

/** Where a Markdown link's label ends. What follows is its destination, and a
 * label can hold an address of its own. */
export function labelEnd(state: EditorState, link: SyntaxNode): number | null {
  const written: Written = (from, to) => state.sliceDoc(from, to);
  return closingBracket(link, written)?.to ?? null;
}

/** What a `Link` of the Markdown parser shows and where it leads: its own
 * destination, or the one the note defines for its label. `null` for a
 * footnote and a link that leads nowhere. */
export function readLink(
  link: SyntaxNode,
  written: Written,
  references: References,
): { textTo: number; target: string; isReference: boolean } | null {
  const close = closingBracket(link, written);
  if (!close) {
    return null;
  }
  const textTo = close.from;
  const own = link.getChildren("URL").find(({ from }) => from > textTo);
  if (own) {
    const target = linkDestination(written(own.from, own.to));
    return { textTo, target, isReference: false };
  }
  if (link.getChildren("LinkMark").length > 2) {
    return null;
  }
  const label = link.getChild("LinkLabel");
  const target = references.get(
    (label && written(label.from + 1, label.to - 1)) ||
      written(link.from + 1, textTo),
  );
  return target === undefined ? null : { textTo, target, isReference: true };
}

/** Where a `Link` in the text of a note leads. */
export function linkTarget(
  state: EditorState,
  link: SyntaxNode,
): string | null {
  const written: Written = (from, to) => state.sliceDoc(from, to);
  return readLink(link, written, referencesIn(state))?.target ?? null;
}

type Reference = {
  from: number;
  to: number;
  label: { from: number; to: number };
};

function referencesOn(state: EditorState): Reference[] {
  const found: Reference[] = [];
  treeSoFar(state).iterate({
    enter: ({ name, from, to, node }) => {
      const label = name === "Link" ? node.getChild("LinkLabel") : null;
      if (label) {
        found.push({ from, to, label });
      }
    },
  });
  return found;
}

/** Hides the labels, but in a link the caret is in. */
const labels = caretAwareField<Reference[]>({
  find: referencesOn,
  decorate: (state, found, focused) => {
    const hidden: Range<Decoration>[] = [];
    for (const { from, to, label } of found) {
      if (focused && caretTouches(state, from, to)) {
        continue;
      }
      // A label can run over a line end, which such a decoration cannot.
      for (let at = label.from; at < label.to;) {
        const line = state.doc.lineAt(at);
        const end = Math.min(line.to, label.to);
        if (end > at) {
          hidden.push(Decoration.replace({}).range(at, end));
        }
        at = line.to + 1;
      }
    }
    return Decoration.set(hidden, true);
  },
  refindOnParse: true,
});

/** The drawn link whose arrow `event` is on. The arrow is a pseudo-element, so
 * this measures as the inline preview does for the other links. */
function linkOfArrow(event: MouseEvent): Element | null {
  const link = (event.target as Element).closest(".cm-atomic-link");
  const rect = link && Array.from(link.getClientRects()).at(-1);
  if (!rect) {
    return null;
  }
  const arrow = parseFloat(getComputedStyle(link).fontSize) * 1.25;
  const isOn =
    event.clientX >= rect.right - arrow &&
    event.clientX <= rect.right &&
    event.clientY >= rect.top &&
    event.clientY <= rect.bottom;
  return isOn ? link : null;
}

export function referenceLinks(onOpen: (target: string) => void): Extension {
  return [
    labels,
    EditorView.domEventHandlers({
      click: (event, view) => {
        if (
          event.button !== 0 ||
          event.metaKey ||
          event.ctrlKey ||
          event.shiftKey ||
          event.altKey
        ) {
          return false;
        }
        const drawn = linkOfArrow(event);
        if (!drawn) {
          return false;
        }
        let node: SyntaxNode | null = treeSoFar(view.state).resolveInner(
          view.posAtDOM(drawn),
          1,
        );
        while (node && node.name !== "Link") {
          node = node.parent;
        }
        const link =
          node &&
          readLink(
            node,
            (from, to) => view.state.sliceDoc(from, to),
            referencesIn(view.state),
          );
        // A link with an address of its own is the inline preview's.
        if (!link?.isReference) {
          return false;
        }
        event.preventDefault();
        onOpen(link.target);
        return true;
      },
    }),
  ];
}
