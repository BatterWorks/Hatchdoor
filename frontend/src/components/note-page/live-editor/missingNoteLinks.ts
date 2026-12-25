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

import { linkDestination, noteLinkTarget } from "../markdownLinks";
import { isFileTarget, type NoteLinkRef } from "../missingLinks";
import { caretAwareField, treeSoFar } from "./focusState";
import { assetsResolved } from "./imageWidgets";
import { wikilinksIn } from "./noteWikilinks";
import { linkTarget } from "./referenceLinks";

type FoundLink = { from: number; to: number; mark: Decoration };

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
  treeSoFar(state).iterate({
    enter: (node) => {
      if (node.name !== "Link") {
        return;
      }
      const target = linkTarget(state, node.node);
      if (target === null) {
        return;
      }
      if (noteLinkTarget(target)) {
        const missing = isMissing({ form: "markdown", target });
        const mark = missing ? MISSING : NOTE;
        found.push({ from: node.from, to: node.to, mark });
      } else if (!leavesVault(target)) {
        found.push({ from: node.from, to: node.to, mark: INERT });
      }
    },
  });
  // The others show whether their note is there by themselves.
  for (const { from, to, target, text } of wikilinksIn(state)) {
    if (
      text &&
      !isFileTarget(target) &&
      isMissing({ form: "wikilink", target })
    ) {
      found.push({ from, to, mark: MISSING });
    }
  }
  return found;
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
