// Draws the pictures of a table cell, and shows the text beside them (#971).
// The table widget draws a cell's pictures under its source and hides that
// source whole, the words around the picture included.
//
// Like `tableLinks.ts`, this is a pass over the widget's DOM: it wraps the
// Markdown of each picture in spans that CSS hides, so the cell's text, the
// source the widget reads back, is unchanged. A cell being typed in is left
// alone and shows its pictures as written. A cell with nothing but pictures
// keeps its source hidden.
//
// The widget finds pictures with a pattern: it knows no `![[picture]]`, takes
// one written as code for a picture, and asks for each by its path as written,
// which is no address of the app's. So the pictures it draws are replaced by
// those the Markdown parser finds (#981), at the address the page resolves.

import { markdownLanguage } from "@codemirror/lang-markdown";
import type { Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import type { MarkdownConfig, MarkdownParser } from "@lezer/markdown";

import { parseWikilinkTarget } from "../../../lib/markdown";
import { isCanvasHref, isPdfHref, noteLinkTarget } from "../markdownLinks";

import {
  assetsResolved,
  isImageTarget,
  readMarkdownImage,
  type ResolveAssetSrc,
} from "./imageWidgets";
import { CELL_SOURCE, drawnParts } from "./tableCells";
import { isTypedIn, rangeIn } from "./tableLinks";

const PICTURE_CLASS = "live-editor-cell-picture";
/** On the source of a cell that has text as well as a picture. */
const BESIDE_CLASS = "live-editor-cell-beside-picture";
/** The widget's names for a cell's pictures. It takes the element away itself
 * each time it draws the cell. */
const PREVIEW_CLASS = "cm-atomic-table-cell-preview";
const IMAGE_CLASS = "cm-atomic-table-cell-image";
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
  form: Parameters<ResolveAssetSrc>[1];
  alt: string;
  /** What stands for it in the cell's source: its own Markdown, and the
   * brackets and the address of a link around it. */
  parts: Array<{ from: number; to: number }>;
};

const BANG = "!".charCodeAt(0);
const EMBED = /^!\[\[([^\]\r\n]+)\]\]/;

/** `![[file]]` as a syntax of its own. To Markdown its inside is a link, and a
 * link around the embed is then none. */
const embedSyntax: MarkdownConfig = {
  defineNodes: ["Embed"],
  parseInline: [
    {
      name: "Embed",
      before: "Link",
      parse(cx, next, pos) {
        const match = next === BANG ? EMBED.exec(cx.slice(pos, cx.end)) : null;
        return match
          ? cx.addElement(cx.elt("Embed", pos, pos + match[0].length))
          : -1;
      },
    },
  ],
};
const cellParser = (markdownLanguage.parser as MarkdownParser).configure(
  embedSyntax,
);

/** Whether a Markdown path names what Reading draws as something else. */
const isFile = (path: string) =>
  isPdfHref(path) || isCanvasHref(path) || noteLinkTarget(path) !== null;

/** What the Markdown of a picture names. `null` when it is no picture: one by
 * reference, or an embed of a note, a PDF or a canvas. */
function readPicture(
  node: SyntaxNode,
  written: (from: number, to: number) => string,
): Omit<Picture, "parts"> | null {
  if (node.name === "Embed") {
    const [, body] = EMBED.exec(written(node.from, node.to))!;
    const path = parseWikilinkTarget(body).target.split("#")[0].trim();
    return isImageTarget(path) ? { path, form: "wikilink", alt: path } : null;
  }
  const image = readMarkdownImage(node, written);
  return image && !isFile(image.path) ? { ...image, form: "markdown" } : null;
}

/** The pictures in a cell's source, as the Markdown parser reads it: none in
 * code or after a backslash. */
function picturesIn(
  raw: string,
  isReference: (label: string) => boolean,
): Picture[] {
  if (!raw.includes("![")) {
    return [];
  }
  // A word in front, so that a tag or a mark the cell starts with does not
  // begin a block, which it cannot in a table.
  const front = "x ";
  const written = (from: number, to: number) =>
    raw.slice(from - front.length, to - front.length);
  const pictures: Picture[] = [];
  const add = (node: SyntaxNode): boolean => {
    const picture = readPicture(node, written);
    if (!picture) {
      return false;
    }
    const parts = [{ from: node.from, to: node.to }];
    for (let link = node.parent; link; link = link.parent) {
      const label = link.getChild("LinkLabel");
      const close = link.getChildren("LinkMark")[1];
      if (
        link.name === "Link" &&
        close &&
        (link.getChildren("URL").some(({ from }) => from > close.from) ||
          (label && isReference(written(label.from, label.to).slice(1, -1))))
      ) {
        parts.push(
          { from: link.from, to: link.from + 1 },
          { from: close.from, to: link.to },
        );
      }
    }
    pictures.push({
      ...picture,
      parts: parts.map(({ from, to }) => ({
        from: from - front.length,
        to: to - front.length,
      })),
    });
    return true;
  };
  cellParser.parse(front + raw).iterate({
    // A picture in another's alt text is not drawn.
    enter: (node) =>
      !((node.name === "Image" || node.name === "Embed") && add(node.node)),
  });
  return pictures;
}

/** Whether the note says where the link label `label` leads. */
function hasReference(note: string, label: string): boolean {
  const flat = (text: string) => text.trim().replace(/\s+/g, " ").toLowerCase();
  return [...note.matchAll(/^[ >]*\[([^\]\n]+)\]:/gm)].some(
    ([, defined]) => flat(defined) === flat(label),
  );
}

/** Take the spans of `hide` out again. */
function showAll(source: HTMLElement): void {
  for (const hidden of source.querySelectorAll(`.${PICTURE_CLASS}`)) {
    if (hidden.matches(".cm-atomic-link-icon")) {
      hidden.classList.remove(PICTURE_CLASS);
    } else {
      hidden.replaceWith(...hidden.childNodes);
    }
  }
  source.normalize();
}

/** Which parts of its source each cell was last drawn without. */
const hiddenIn = new WeakMap<HTMLElement, string>();

function drawCell(source: HTMLElement, raw: string, pictures: Picture[]): void {
  const parts = pictures.flatMap((picture) => picture.parts);
  // A reference written below the table can make a link of what was text.
  const wanted = JSON.stringify(parts);
  const isDrawn = source.querySelector(`.${PICTURE_CLASS}`) !== null;
  if (!isDrawn || hiddenIn.get(source) !== wanted) {
    if (isDrawn) {
      showAll(source);
    }
    hiddenIn.set(source, wanted);
    const drawn = drawnParts(raw, source.textContent ?? "") ?? [];
    for (const { from, to } of parts) {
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
      /** The pictures drawn here, and what each element of them shows. */
      readonly drawn = new WeakMap<HTMLImageElement, Picture>();
      readonly previews = new WeakMap<Element, string>();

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
          const raw = cell.dataset.raw ?? "";
          const pictures = picturesIn(raw, (label) =>
            hasReference(this.view.state.doc.toString(), label),
          );
          this.drawPictures(cell, pictures);
          if (pictures.length === 0) {
            if (source.querySelector(`.${PICTURE_CLASS}`)) {
              showAll(source);
            }
            source.classList.remove(BESIDE_CLASS);
            continue;
          }
          if (!isTypedIn(source)) {
            drawCell(source, raw, pictures);
          }
        }
      };

      /** Put a cell's pictures under its source, in place of the widget's. */
      drawPictures(cell: HTMLElement, pictures: Picture[]) {
        const old = cell.querySelector(`.${PREVIEW_CLASS}`);
        const wanted = JSON.stringify(
          pictures.map(({ path, form, alt }) => [path, form, alt]),
        );
        if (old ? this.previews.get(old) === wanted : pictures.length === 0) {
          return;
        }
        old?.remove();
        if (pictures.length === 0) {
          delete cell.dataset.hasImage;
          return;
        }
        cell.dataset.hasImage = "true";
        const preview = document.createElement("div");
        preview.className = PREVIEW_CLASS;
        preview.contentEditable = "false";
        this.previews.set(preview, wanted);
        for (const picture of pictures) {
          const img = document.createElement("img");
          img.className = IMAGE_CLASS;
          img.alt = picture.alt;
          img.loading = "lazy";
          this.drawn.set(img, picture);
          this.address(img);
          preview.append(img);
        }
        // A press on it puts the caret in the cell: the widget does that for
        // any press beside the source.
        cell.append(preview);
      }

      /** Before anything measures the rows, whose height this changes. The
       * observer covers what the widget draws by itself. */
      docViewUpdate() {
        this.draw();
      }

      address(img: HTMLImageElement) {
        const picture = this.drawn.get(img);
        if (!picture) {
          return;
        }
        const src = resolve(picture.path, picture.form);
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
          this.view.contentDOM
            .querySelectorAll<HTMLImageElement>(`.${IMAGE_CLASS}`)
            .forEach((img) => this.address(img));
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
