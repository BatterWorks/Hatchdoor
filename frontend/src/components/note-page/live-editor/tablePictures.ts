// Shows the text beside a picture in a table cell (#971). The table widget
// draws a cell's pictures under its source and hides that source whole, the
// words around the picture included.
//
// Like `tableLinks.ts`, this is a pass over the widget's DOM: it wraps the
// Markdown of each picture in spans that CSS hides, so the cell's text, the
// source the widget reads back, is unchanged. A cell being typed in is left
// alone and shows its pictures as written. A cell with nothing but pictures
// stays as the widget draws it.
//
// The widget also asks for a picture by its path as written, which is no
// address of the app's, so the same pass gives it the one the page resolves.

import type { Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";

import { assetsResolved, type ResolveAssetSrc } from "./imageWidgets";
import { CELL_SOURCE, drawnParts } from "./tableCells";
import { CODE_SPAN, isTypedIn, rangeIn } from "./tableLinks";

const PICTURE_CLASS = "live-editor-cell-picture";
/** On the source of a cell that has text as well as a picture. */
const BESIDE_CLASS = "live-editor-cell-beside-picture";
/** A picture as the widget finds one, with the link around it if it has one. */
const IMAGE = /!\[[^\]]*\]\([^\s)"']+(?:\s+["'][^)]*["'])?\)/.source;
const PICTURE = new RegExp(`\\[${IMAGE}\\]\\([^\\s()]*\\)|${IMAGE}`, "g");
const LINE_BREAK = /<br\s*\/?>/gi;

/** Wrap what `range` holds of each text in it, and take its arrows along. */
function hide(source: HTMLElement, range: Range): void {
  const walker = document.createTreeWalker(source, NodeFilter.SHOW_TEXT);
  const texts: Text[] = [];
  while (walker.nextNode()) {
    if (range.intersectsNode(walker.currentNode)) {
      texts.push(walker.currentNode as Text);
    }
  }
  for (const arrow of source.querySelectorAll(".cm-atomic-link-icon")) {
    if (range.intersectsNode(arrow)) {
      arrow.classList.add(PICTURE_CLASS);
    }
  }
  const { startContainer, startOffset, endContainer, endOffset } = range;
  for (const text of texts) {
    const part = document.createRange();
    part.selectNodeContents(text);
    if (text === startContainer) {
      part.setStart(text, startOffset);
    }
    if (text === endContainer) {
      part.setEnd(text, endOffset);
    }
    if (!part.collapsed) {
      const span = document.createElement("span");
      span.className = PICTURE_CLASS;
      part.surroundContents(span);
    }
  }
}

/** Whether a cell shows anything but its pictures. */
function hasTextBeside(source: HTMLElement): boolean {
  const walker = document.createTreeWalker(source, NodeFilter.SHOW_TEXT);
  let text = "";
  while (walker.nextNode()) {
    if (
      !walker.currentNode.parentElement?.closest(
        `.${PICTURE_CLASS}, .cm-atomic-mark`,
      )
    ) {
      text += walker.currentNode.textContent;
    }
  }
  return text.replace(LINE_BREAK, "").trim() !== "";
}

function drawCell(source: HTMLElement, raw: string): void {
  if (!source.querySelector(`.${PICTURE_CLASS}`)) {
    const parts = drawnParts(raw, source.textContent ?? "") ?? [];
    const code = [...raw.matchAll(CODE_SPAN)];
    // From the last one back, so that each cut leaves the rest in place.
    for (const { 0: written, index } of [...raw.matchAll(PICTURE)].reverse()) {
      const own = parts.filter(
        ({ sourceFrom, sourceTo }) =>
          sourceFrom < index + written.length && sourceTo > index,
      );
      const inCode = code.some(
        (match) => index > match.index && index < match.index + match[0].length,
      );
      if (own.length > 0 && !inCode) {
        hide(
          source,
          rangeIn(source, own[0].drawnFrom, own[own.length - 1].drawnTo),
        );
      }
    }
  }
  source.classList.toggle(BESIDE_CLASS, hasTextBeside(source));
}

export function tablePictures(resolve: ResolveAssetSrc): Extension {
  return ViewPlugin.fromClass(
    class {
      readonly view: EditorView;
      readonly observer: MutationObserver;
      /** The pictures given an address, with the path each was written as. */
      readonly paths = new WeakMap<HTMLImageElement, string>();

      constructor(view: EditorView) {
        this.view = view;
        // The widget redraws a cell on each keystroke, outside the editor's
        // own updates, so the DOM is what says when.
        this.observer = new MutationObserver(this.draw);
        this.observer.observe(view.contentDOM, {
          childList: true,
          subtree: true,
        });
        view.contentDOM.addEventListener("focusout", this.onFocusOut);
        this.draw();
      }

      draw = () => {
        const { contentDOM } = this.view;
        for (const img of contentDOM.querySelectorAll<HTMLImageElement>(
          "img.cm-atomic-table-cell-image",
        )) {
          if (!this.paths.has(img)) {
            this.paths.set(img, img.getAttribute("src") ?? "");
            this.address(img);
          }
        }
        for (const source of contentDOM.querySelectorAll<HTMLElement>(
          CELL_SOURCE,
        )) {
          const { hasImage, raw } = source.parentElement?.dataset ?? {};
          if (!hasImage) {
            source.classList.remove(BESIDE_CLASS);
          } else if (!isTypedIn(source)) {
            drawCell(source, raw ?? "");
          }
        }
      };

      address(img: HTMLImageElement) {
        const src = resolve(this.paths.get(img) ?? "", "markdown");
        if (img.getAttribute("src") !== src) {
          img.src = src;
        }
      }

      update(update: ViewUpdate) {
        if (
          update.transactions.some((tr) =>
            tr.effects.some((effect) => effect.is(assetsResolved)),
          )
        ) {
          for (const img of this.view.contentDOM.querySelectorAll<HTMLImageElement>(
            "img.cm-atomic-table-cell-image",
          )) {
            if (this.paths.has(img)) {
              this.address(img);
            }
          }
        }
      }

      // The cell that held the caret is drawn once it has let go of it.
      onFocusOut = () => {
        queueMicrotask(this.draw);
      };

      destroy() {
        this.observer.disconnect();
        this.view.contentDOM.removeEventListener("focusout", this.onFocusOut);
      }
    },
  );
}
