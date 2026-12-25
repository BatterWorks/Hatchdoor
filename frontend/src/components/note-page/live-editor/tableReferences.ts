// Draws the links of a table cell that take their address from a definition
// elsewhere in the note, `[text][label]` and its shorter forms (#1004). The
// table widget knows `[text](address)` alone: it showed the others as typed,
// and drew the `[x](Note.md)` of `[1][x](Note.md)` where Reading has `[1][x]`.
//
// Like `tableLinks.ts`, this is a pass over the widget's DOM that leaves the
// cell's text, the source the widget reads back, unchanged. A cell being typed
// in is left alone. It builds a link as the widget does, so that its arrow,
// its marks and its colours are those of the links beside it.

import { markdownLanguage } from "@codemirror/lang-markdown";
import type { EditorState } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import type { MarkdownParser } from "@lezer/markdown";

import { treeGrew } from "./focusState";
import { referencesIn, type References } from "./imageWidgets";
import { linkBrackets } from "./linkBrackets";
import { readLink } from "./referenceLinks";
import { CELL_SOURCE, drawnParts } from "./tableCells";
import { isTypedIn, rangeIn } from "./tableLinks";
import { wikilinkSyntax } from "./wikilinkSyntax";

/** The widget's names for a link and what it is made of. */
const LINK_CLASS = "cm-atomic-link-wrap";
const TEXT_CLASS = "cm-atomic-link";
const MARK_CLASS = "cm-atomic-mark";
const ARROW_CLASS = "cm-atomic-link-icon";

type Part = { from: number; to: number };
type CellLink = Part & {
  text: Part;
  target: string;
  isReference: boolean;
};

let references: References = { get: () => undefined };
const cellParser = (markdownLanguage.parser as MarkdownParser).configure([
  linkBrackets(() => ({
    links: { has: (label) => references.get(label) !== undefined },
    footnotes: { has: () => false },
  })),
  wikilinkSyntax,
]);

/** The links in a cell's source, as Reading has them, but for a link around a
 * picture, which `tablePictures.ts` draws. */
function linksIn(raw: string, state: EditorState): CellLink[] {
  if (!raw.includes("[")) {
    return [];
  }
  references = referencesIn(state);
  // A word in front, so that a mark the cell starts with does not begin a
  // block, which it cannot in a table.
  const front = "x ";
  const written = (from: number, to: number) =>
    raw.slice(from - front.length, to - front.length);
  const part = (from: number, to: number) => ({
    from: from - front.length,
    to: to - front.length,
  });
  const links: CellLink[] = [];
  cellParser.parse(front + raw).iterate({
    enter: ({ name, from, to, node }) => {
      const link = name === "Link" ? readLink(node, written, references) : null;
      if (link && !node.getChild("Image")) {
        links.push({
          ...part(from, to),
          text: part(from + 1, link.textTo),
          target: link.target,
          isReference: link.isReference,
        });
      }
      // A link in a picture's alt text is none.
      return name !== "Image";
    },
  });
  return links;
}

function span(className: string, ...content: Array<Node | string>) {
  const element = document.createElement("span");
  element.className = className;
  element.append(...content);
  return element;
}

/** Show a drawn link as the text it is written as. */
function undraw(link: HTMLElement): void {
  for (const child of [...link.children]) {
    if (child.classList.contains(ARROW_CLASS)) {
      child.remove();
    } else {
      child.replaceWith(...child.childNodes);
    }
  }
  link.replaceWith(...link.childNodes);
}

/** Draw as a link what stands at `whole` in the cell's text. */
function draw(
  source: HTMLElement,
  whole: Part,
  text: Part,
  target: string,
): void {
  const range = rangeIn(source, whole.from, whole.to);
  const written = document.createElement("div");
  written.append(range.extractContents());
  const shown = rangeIn(written, text.from - whole.from, text.to - whole.from);
  const label = shown.extractContents();
  const rest = written.textContent ?? "";
  const arrow = span(ARROW_CLASS);
  arrow.contentEditable = "false";
  arrow.ariaHidden = "true";
  const link = span(
    LINK_CLASS,
    span(MARK_CLASS, rest.slice(0, 1)),
    span(TEXT_CLASS, label),
    span(MARK_CLASS, rest.slice(1)),
    arrow,
  );
  link.dataset.url = target;
  range.insertNode(link);
}

/** Where `element` stands in the text of `source`. */
function placeOf(source: HTMLElement, element: HTMLElement): Part {
  const before = document.createRange();
  before.selectNodeContents(source);
  before.setEndBefore(element);
  const from = before.toString().length;
  return { from, to: from + (element.textContent?.length ?? 0) };
}

function drawCell(source: HTMLElement, raw: string, links: CellLink[]): void {
  const shown = drawnParts(raw, source.textContent ?? "");
  if (!shown) {
    return;
  }
  const drawn = ({ from, to }: Part): Part => {
    const own = shown.filter(
      ({ sourceFrom, sourceTo }) => sourceFrom < to && sourceTo > from,
    );
    return { from: own[0].drawnFrom, to: own[own.length - 1].drawnTo };
  };
  const textOf = ({ text, from }: CellLink): Part => {
    if (text.from < text.to) {
      return drawn(text);
    }
    const bracket = drawn({ from, to: from + 1 }).to;
    return { from: bracket, to: bracket };
  };
  const wanted = links.map((link) => ({
    whole: drawn(link),
    text: textOf(link),
    target: link.target,
  }));
  const present = new Set<(typeof wanted)[number]>();
  for (const link of source.querySelectorAll<HTMLElement>(`.${LINK_CLASS}`)) {
    const { from, to } = placeOf(source, link);
    const same = wanted.find(
      ({ whole, target }) =>
        whole.from === from && whole.to === to && target === link.dataset.url,
    );
    if (same) {
      present.add(same);
    } else if (!link.textContent?.includes("![")) {
      undraw(link);
    }
  }
  source.normalize();
  for (const link of wanted) {
    if (!present.has(link)) {
      draw(source, link.whole, link.text, link.target);
    }
  }
}

export const tableReferences = ViewPlugin.fromClass(
  class {
    readonly view: EditorView;
    readonly observer: MutationObserver;
    /** The cells drawn here, which a definition that goes changes back. */
    readonly cells = new WeakSet<HTMLElement>();

    constructor(view: EditorView) {
      this.view = view;
      // The widget redraws a cell on each keystroke, outside the editor's own
      // updates, so the DOM is what says when.
      this.observer = new MutationObserver(this.draw);
      this.observer.observe(view.contentDOM, {
        childList: true,
        subtree: true,
      });
      view.contentDOM.addEventListener("focusout", this.onFocusOut);
      this.draw();
    }

    draw = () => {
      const { contentDOM, state } = this.view;
      for (const source of contentDOM.querySelectorAll<HTMLElement>(
        CELL_SOURCE,
      )) {
        if (isTypedIn(source)) {
          continue;
        }
        const raw = source.parentElement?.dataset.raw ?? "";
        const links = linksIn(raw, state);
        if (
          links.some(({ isReference }) => isReference) ||
          this.cells.has(source)
        ) {
          this.cells.add(source);
          drawCell(source, raw, links);
        }
      }
    };

    docViewUpdate() {
      this.draw();
    }

    update(update: ViewUpdate) {
      // Of a long note, a definition far below is parsed later.
      if (update.transactions.some(treeGrew)) {
        queueMicrotask(this.draw);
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
