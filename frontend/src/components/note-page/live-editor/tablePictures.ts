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

import { markdownLanguage } from "@codemirror/lang-markdown";
import type { Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { assetsResolved, type ResolveAssetSrc } from "./imageWidgets";
import { linkDestination } from "./missingNoteLinks";
import { CELL_SOURCE, drawnParts } from "./tableCells";
import { isTypedIn, rangeIn } from "./tableLinks";

const PICTURE_CLASS = "live-editor-cell-picture";
/** On the source of a cell that has text as well as a picture. */
const BESIDE_CLASS = "live-editor-cell-beside-picture";
const CELL_IMAGE = "img.cm-atomic-table-cell-image";
/** A picture as the widget finds one, with its path up to the first `)`. */
const PICTURE = /!\[[^\]]*\]\(([^\s)"']+)(?:\s+["'][^)]*["'])?\)/g;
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
  // An arrow comes last in its link, after the last text there is to hide.
  for (const arrow of source.querySelectorAll(".cm-atomic-link-icon")) {
    if (arrow.previousSibling && range.intersectsNode(arrow.previousSibling)) {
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

type Picture = {
  path: string;
  /** What stands for it in the cell's source: its own Markdown, and the
   * brackets and the address of a link around it. */
  parts: Array<{ from: number; to: number }>;
};

/** The pictures the widget draws for a cell's source, in its order. It looks
 * for them with a pattern; where each one ends, and what is a link, the
 * Markdown parser knows. */
function picturesIn(
  raw: string,
  isReference: (label: string) => boolean,
): Picture[] {
  const tree = markdownLanguage.parser.parse(raw);
  return [...raw.matchAll(PICTURE)].map(({ index, 1: found }) => {
    let node: SyntaxNode | null = tree.resolveInner(index, 1);
    while (node && !(node.name === "Image" && node.from === index)) {
      node = node.parent;
    }
    if (!node) {
      // In code, or after a backslash: no picture, though the widget has one.
      return { path: found, parts: [] };
    }
    const url = node.getChildren("URL").pop();
    const parts = [{ from: node.from, to: node.to }];
    for (let link = node.parent; link; link = link.parent) {
      const label = link.getChild("LinkLabel");
      const close = link.getChildren("LinkMark")[1];
      if (
        link.name === "Link" &&
        close &&
        (link.getChildren("URL").some(({ from }) => from > close.from) ||
          (label && isReference(raw.slice(label.from + 1, label.to - 1))))
      ) {
        parts.push(
          { from: link.from, to: link.from + 1 },
          { from: close.from, to: link.to },
        );
      }
    }
    return {
      path: url ? linkDestination(raw.slice(url.from, url.to)) : found,
      parts,
    };
  });
}

/** Whether the note says where the link label `label` leads. */
function hasReference(note: string, label: string): boolean {
  const flat = (text: string) => text.trim().replace(/\s+/g, " ").toLowerCase();
  return [...note.matchAll(/^[ >]*\[([^\]\n]+)\]:/gm)].some(
    ([, defined]) => flat(defined) === flat(label),
  );
}

function drawCell(source: HTMLElement, raw: string, pictures: Picture[]): void {
  if (!source.querySelector(`.${PICTURE_CLASS}`)) {
    const drawn = drawnParts(raw, source.textContent ?? "") ?? [];
    for (const { from, to } of pictures.flatMap(({ parts }) => parts)) {
      const own = drawn.filter(
        ({ sourceFrom, sourceTo }) => sourceFrom < to && sourceTo > from,
      );
      if (own.length > 0) {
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
        for (const source of contentDOM.querySelectorAll<HTMLElement>(
          CELL_SOURCE,
        )) {
          const cell = source.parentElement!;
          if (!cell.dataset.hasImage) {
            source.classList.remove(BESIDE_CLASS);
            continue;
          }
          const raw = cell.dataset.raw ?? "";
          const pictures = picturesIn(raw, (label) =>
            hasReference(this.view.state.doc.toString(), label),
          );
          cell
            .querySelectorAll<HTMLImageElement>(CELL_IMAGE)
            .forEach((img, index) => {
              if (!this.paths.has(img)) {
                this.paths.set(img, pictures[index]?.path ?? "");
                this.address(img);
              }
            });
          if (!isTypedIn(source)) {
            drawCell(source, raw, pictures);
          }
        }
      };

      /** Before anything measures the rows, whose height this changes. The
       * observer covers what the widget draws by itself. */
      docViewUpdate() {
        this.draw();
      }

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
            CELL_IMAGE,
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
