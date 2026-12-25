// Draws the wikilinks in table cells (#852). The table widget knows Markdown
// links only and showed `[[Note]]` as typed.
//
// Like `highlightColours.ts`, this is a pass over the widget's DOM, which lies
// outside the document's decorations. It wraps the parts of a link in spans
// and hides the brackets with CSS, so the cell's text, the source the widget
// reads back, is unchanged. A cell being typed in is left alone and shows its
// links as written.

import type { Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";

import { parseWikilinkTarget } from "../../../lib/markdown";
import { assetsResolved, isImageTarget } from "./imageWidgets";
import { wikilinkLabel } from "./noteLinks";
import { isPdfTarget } from "./renderedBlocks";
import { CELL_SOURCE, escapedAt } from "./tableCells";

export const LINK_CLASS = "live-editor-cell-link";
/** The part of a drawn link that shows. */
export const LINK_TEXT_CLASS = `${LINK_CLASS}-text`;
const WIKILINK = /(?<!!)\[\[([^\]\r\n]+)\]\]/g;
const CODE_SPAN = /(`+)(?!`).*?(?<!`)\1(?!`)/g;

/** The matches of `pattern` in a cell's text that are not written as code. */
export function matchesOutsideCode(
  text: string,
  pattern: RegExp,
): RegExpExecArray[] {
  const code = [...text.matchAll(CODE_SPAN)];
  return [...text.matchAll(pattern)].filter(
    ({ index }) =>
      !code.some(
        (match) => index > match.index && index < match.index + match[0].length,
      ),
  );
}

type CellLink = {
  /** As written, brackets included. */
  source: string;
  target: string;
  /** The text of its own a link shows, if it has one. */
  alias: string;
};

function readLink(source: string): CellLink {
  const body = source.slice(2, -2);
  const bar = body.indexOf("|");
  return {
    source,
    target: parseWikilinkTarget(body).target,
    alias: bar < 0 ? "" : body.slice(bar + 1).trim(),
  };
}

/** Whether the caret is in the cell that `element` is in. The editor's own
 * element is around every table and holds the focus while the caret is in the
 * text, so asking for any focused ancestor is not enough (#971). */
export const isTypedIn = (element: Element) =>
  element.closest(CELL_SOURCE)?.matches(":focus") === true;

const isFile = (target: string) => isImageTarget(target) || isPdfTarget(target);

function span(className: string, text: string): HTMLSpanElement {
  const element = document.createElement("span");
  element.className = className;
  element.textContent = text;
  return element;
}

/** Fill `element` with the link's source, cut around the part that shows. */
function drawParts(element: HTMLElement, source: string, label: string): void {
  const at = Math.max(2, source.lastIndexOf(label));
  element.replaceChildren(
    span(`${LINK_CLASS}-syntax`, source.slice(0, at)),
    span(LINK_TEXT_CLASS, source.slice(at, at + label.length)),
    span(`${LINK_CLASS}-syntax`, source.slice(at + label.length)),
  );
}

/** The part of `root` between two offsets in its text. */
export function rangeIn(root: HTMLElement, from: number, to: number): Range {
  const range = document.createRange();
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let start = 0;
  while (walker.nextNode()) {
    const text = walker.currentNode as Text;
    const end = start + text.length;
    if (from >= start && from < end) {
      range.setStart(text, from - start);
    }
    if (to > start && to <= end) {
      range.setEnd(text, to - start);
      break;
    }
    start = end;
  }
  return range;
}

export function tableLinks(options: {
  resolveNote: (
    target: string,
  ) => Promise<{ label: string; missing: boolean } | null>;
  onOpen: (target: string) => void;
}): Extension {
  return ViewPlugin.fromClass(
    class {
      readonly view: EditorView;
      readonly observer: MutationObserver;
      /** The drawn links, with what each was drawn from. */
      readonly links = new WeakMap<HTMLElement, CellLink>();

      constructor(view: EditorView) {
        this.view = view;
        const { contentDOM } = view;
        // The widget redraws a cell on each keystroke, outside the editor's
        // own updates, so the DOM is what says when.
        this.observer = new MutationObserver(this.draw);
        this.observer.observe(contentDOM, { childList: true, subtree: true });
        contentDOM.addEventListener("focusout", this.onFocusOut);
        contentDOM.addEventListener("mousedown", this.onMouseDown, true);
        contentDOM.addEventListener("click", this.onClick, true);
        this.draw();
      }

      drawn() {
        return this.view.contentDOM.querySelectorAll<HTMLElement>(
          `.${LINK_CLASS}`,
        );
      }

      draw = () => {
        for (const source of this.view.contentDOM.querySelectorAll<HTMLElement>(
          CELL_SOURCE,
        )) {
          if (
            source !== document.activeElement &&
            source.textContent?.includes("[[")
          ) {
            this.drawCell(source);
          }
        }
      };

      drawCell(source: HTMLElement) {
        for (const drawn of source.querySelectorAll<HTMLElement>(
          `.${LINK_CLASS}`,
        )) {
          // Typed in since: not the link it was drawn as.
          if (drawn.textContent !== this.links.get(drawn)?.source) {
            drawn.replaceWith(drawn.textContent ?? "");
          }
        }
        const text = source.textContent ?? "";
        const raw = source.parentElement?.dataset.raw ?? "";
        // From the last one back, so that each cut leaves the rest in place.
        for (const { 0: written, index } of matchesOutsideCode(
          text,
          WIKILINK,
        ).reverse()) {
          const link = readLink(written);
          // A link to a file stays as written, as it does in a paragraph.
          // `\[\[Note\]\]` shows brackets, and is no link.
          const escaped =
            escapedAt(raw, text, index) || escapedAt(raw, text, index + 1);
          if (escaped || !link.target || (!link.alias && isFile(link.target))) {
            continue;
          }
          const range = rangeIn(source, index, index + written.length);
          if (
            range.startContainer.parentElement?.closest(
              `.${LINK_CLASS}, .cm-atomic-link-wrap`,
            )
          ) {
            continue;
          }
          const element = span(`${LINK_CLASS} cm-atomic-wiki-link`, "");
          this.links.set(element, link);
          drawParts(
            element,
            written,
            link.alias || wikilinkLabel(link.target, false),
          );
          range.deleteContents();
          range.insertNode(element);
          void this.resolve(element);
        }
      }

      async resolve(element: HTMLElement) {
        const link = this.links.get(element);
        if (!link || isFile(link.target)) {
          return;
        }
        const note = await options
          .resolveNote(link.target)
          .catch(() => undefined);
        if (note === undefined || !element.isConnected) {
          return;
        }
        element.classList.toggle(
          "cm-atomic-wiki-link-missing",
          note === null || note.missing,
        );
        // An archived note shows its path.
        if (
          !link.alias &&
          note &&
          !note.missing &&
          link.source.includes(note.label) &&
          element.textContent === link.source &&
          !isTypedIn(element)
        ) {
          drawParts(element, link.source, note.label);
        }
      }

      update(update: ViewUpdate) {
        if (
          update.transactions.some((tr) =>
            tr.effects.some((effect) => effect.is(assetsResolved)),
          )
        ) {
          for (const element of this.drawn()) {
            void this.resolve(element);
          }
        }
      }

      /** The link an event would open: not in a cell being typed in, and not
       * with a key that selects. */
      linkFor(event: MouseEvent): CellLink | undefined {
        if (event.button !== 0 || event.shiftKey || event.altKey) {
          return undefined;
        }
        const element =
          event.target instanceof Element
            ? event.target.closest<HTMLElement>(`.${LINK_CLASS}`)
            : null;
        return element && !isTypedIn(element)
          ? this.links.get(element)
          : undefined;
      }

      // Pressing a link opens it and leaves the caret where it is.
      onMouseDown = (event: MouseEvent) => {
        if (this.linkFor(event)) {
          event.preventDefault();
          event.stopPropagation();
        }
      };

      onClick = (event: MouseEvent) => {
        const link = this.linkFor(event);
        if (link) {
          event.preventDefault();
          event.stopPropagation();
          options.onOpen(link.target);
        }
      };

      // The cell that held the caret is drawn once it has let go of it.
      onFocusOut = () => {
        queueMicrotask(this.draw);
      };

      destroy() {
        const { contentDOM } = this.view;
        this.observer.disconnect();
        contentDOM.removeEventListener("focusout", this.onFocusOut);
        contentDOM.removeEventListener("mousedown", this.onMouseDown, true);
        contentDOM.removeEventListener("click", this.onClick, true);
      }
    },
  );
}
