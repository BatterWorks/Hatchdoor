// Marks the links to notes that do not exist which the wikilink extension
// leaves alone (#851). It asks about `[[Note]]` itself, but draws every
// `[[Note|alias]]` as if its note were there, and Markdown links are the
// inline preview's, which knows nothing of notes. The mark goes around what
// those two draw, and the stylesheet gives it the look of a missing
// `[[Note]]`.
//
// Table cells are drawn by the package's table widget, outside the document's
// decorations, so a second pass marks their Markdown links in the DOM, as
// `highlightColours.ts` does for highlights. Wikilinks in cells are
// `tableLinks.ts`'s.
//
// Every other Markdown link that stays in the Vault is marked here too (#852):
// the "external link" icon is for addresses outside it. One to a note gets
// another arrow to open it by, and one to a file or a heading, which the
// editor does not open, gets none.

import { Prec, type EditorState, type Extension } from "@codemirror/state";
import {
  Decoration,
  ViewPlugin,
  type EditorView,
  type ViewUpdate,
} from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { parseWikilinkTarget } from "../../../lib/markdown";
import { noteLinkTarget } from "../markdownLinks";
import { isFileTarget, type NoteLinkRef } from "../missingLinks";
import { caretAwareField, treeSoFar } from "./focusState";
import { assetsResolved } from "./imageWidgets";

type FoundLink = { from: number; to: number; mark: Decoration };

const ALIASED_WIKILINK = /\[\[([^\]\r\n|]+\|[^\]\r\n]+)\]\]/g;
const CODE = new Set(["InlineCode", "FencedCode", "CodeBlock"]);

/** A Markdown link's destination without the `<` and `>` around it. */
export function linkDestination(written: string): string {
  return /^<(.*)>$/.exec(written)?.[1] ?? written;
}

/** Where a Markdown link's label ends. What follows is its destination, and a
 * label can hold an address of its own. */
export function labelEnd(state: EditorState, link: SyntaxNode): number | null {
  const bracket = link
    .getChildren("LinkMark")
    .find((mark) => state.sliceDoc(mark.from, mark.to) === "]");
  return bracket?.to ?? null;
}

const MISSING_CLASS = "live-editor-missing-link";
const NOTE_CLASS = "live-editor-note-link";
const INERT_CLASS = "live-editor-inert-link";
const MISSING = Decoration.mark({ class: `${NOTE_CLASS} ${MISSING_CLASS}` });
const NOTE = Decoration.mark({ class: NOTE_CLASS });
const INERT = Decoration.mark({ class: INERT_CLASS });

/** Whether a link's destination is an address, and not a path in the Vault. */
const leavesVault = (target: string) =>
  /^(?:\/\/|[A-Za-z][A-Za-z0-9+.-]*:)/.test(target);

function vaultLinksIn(
  state: EditorState,
  isMissing: (link: NoteLinkRef) => boolean,
): FoundLink[] {
  const found: FoundLink[] = [];
  const tree = treeSoFar(state);
  tree.iterate({
    enter: (node) => {
      if (node.name !== "Link") {
        return;
      }
      const label = labelEnd(state, node.node);
      const url = node.node
        .getChildren("URL")
        .find((child) => label !== null && child.from >= label);
      if (!url) {
        return;
      }
      const target = linkDestination(state.sliceDoc(url.from, url.to));
      if (noteLinkTarget(target)) {
        const missing = isMissing({ form: "markdown", target });
        const mark = missing ? MISSING : NOTE;
        found.push({ from: node.from, to: node.to, mark });
      } else if (!leavesVault(target)) {
        found.push({ from: node.from, to: node.to, mark: INERT });
      }
    },
  });
  for (const match of state.doc.toString().matchAll(ALIASED_WIKILINK)) {
    const { target } = parseWikilinkTarget(match[1]);
    const from = match.index;
    if (
      !isFileTarget(target) &&
      isMissing({ form: "wikilink", target }) &&
      !inCode(tree.resolveInner(from, 1))
    ) {
      found.push({ from, to: from + match[0].length, mark: MISSING });
    }
  }
  return found;
}

export function inCode(at: SyntaxNode): boolean {
  for (let node: SyntaxNode | null = at; node; node = node.parent) {
    if (CODE.has(node.name)) {
      return true;
    }
  }
  return false;
}

function markTableCells(
  root: ParentNode,
  isMissing: (link: NoteLinkRef) => boolean,
): void {
  for (const link of root.querySelectorAll<HTMLElement>(
    ".cm-atomic-table-cell-source .cm-atomic-link-wrap",
  )) {
    const target = linkDestination(link.dataset.url ?? "");
    const toNote = noteLinkTarget(target) !== null;
    link.classList.toggle(NOTE_CLASS, toNote);
    link.classList.toggle(INERT_CLASS, !toNote && !leavesVault(target));
    link.classList.toggle(
      MISSING_CLASS,
      toNote && isMissing({ form: "markdown", target }),
    );
  }
}

function tableCellLinks(isMissing: (link: NoteLinkRef) => boolean): Extension {
  return ViewPlugin.fromClass(
    class {
      observer: MutationObserver;
      view: EditorView;

      constructor(view: EditorView) {
        this.view = view;
        // The widget redraws a cell on each keystroke, outside the editor's
        // own updates, so the DOM is what says when.
        this.observer = new MutationObserver(this.mark);
        this.observer.observe(view.contentDOM, {
          childList: true,
          subtree: true,
        });
        this.mark();
      }

      mark = () => markTableCells(this.view.contentDOM, isMissing);

      update(update: ViewUpdate) {
        if (
          update.transactions.some((tr) =>
            tr.effects.some((effect) => effect.is(assetsResolved)),
          )
        ) {
          this.mark();
        }
      }

      destroy() {
        this.observer.disconnect();
      }
    },
  );
}

export function missingNoteLinks(
  isMissing: (link: NoteLinkRef) => boolean,
): Extension {
  return [
    // Lower precedence draws outside, around the link's own mark.
    Prec.lowest(
      caretAwareField<FoundLink[]>({
        find: (state) => vaultLinksIn(state, isMissing),
        decorate: (_state, found) =>
          Decoration.set(
            found.map(({ from, to, mark }) => mark.range(from, to)),
            true,
          ),
        refindOn: assetsResolved,
        refindOnParse: true,
      }),
    ),
    tableCellLinks(isMissing),
  ];
}
