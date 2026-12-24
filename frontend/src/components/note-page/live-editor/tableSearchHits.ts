// Marks the matches of a `?q=` search in table cells (#885). The table widget
// draws in place of the table's text, so the editor's own marks
// (`searchHighlight.ts`) have nothing to sit on there.
//
// The marks are painted with the CSS Custom Highlight API, over ranges of what
// the widget drew. The other passes over cells wrap text in spans; this one
// changes nothing in a cell, so it cannot move the caret, cut a drawn link in
// two or end up in what the cell is read back as. A browser without the API
// shows the table with no marks.

import type { Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";

import { currentSearch } from "./searchHighlight";
import { CELL_SOURCE, cellsIn, drawnParts, drawnTables } from "./tableCells";
import { LINK_CLASS, LINK_TEXT_CLASS, rangeIn } from "./tableLinks";

/** The names `note-content.css` styles. */
const HIT = "table-search-hit";
const ACTIVE_HIT = "table-search-hit-active";
type HitName = typeof HIT | typeof ACTIVE_HIT;

/** The highlight under a name, which every editor on the page adds to. */
function highlightFor(name: HitName): Highlight {
  let highlight = CSS.highlights.get(name);
  if (!highlight) {
    highlight = new Highlight();
    // Of two matches in what one link hides, the current one shows.
    highlight.priority = name === ACTIVE_HIT ? 1 : 0;
    CSS.highlights.set(name, highlight);
  }
  return highlight;
}

const MARKDOWN_LINK = "cm-atomic-link-wrap";

/** Whether a link in a cell shows as written: a Markdown link while the caret
 * is in it, a wikilink while the caret is anywhere in the cell. */
const isRaw = (link: Element) =>
  link.classList.contains(MARKDOWN_LINK)
    ? link.classList.contains("active")
    : link.closest(CELL_SOURCE)?.matches(":focus");

/** The text of the link around `range`, when the match is in a part of the
 * link that the cell does not show. */
function linkTextFor(range: Range): Range | null {
  const link = range.startContainer.parentElement?.closest(
    `.${MARKDOWN_LINK}, .${LINK_CLASS}`,
  );
  const text = link?.querySelector(`.cm-atomic-link, .${LINK_TEXT_CLASS}`);
  if (!link || !text || isRaw(link) || range.intersectsNode(text)) {
    return null;
  }
  const whole = document.createRange();
  whole.selectNodeContents(text);
  return whole;
}

export const tableSearchHits: Extension = ViewPlugin.fromClass(
  class {
    readonly view: EditorView;
    readonly observer: MutationObserver;
    painted: Array<{ highlight: Highlight; range: Range }> = [];
    isDue = false;
    destroyed = false;

    constructor(view: EditorView) {
      this.view = view;
      // The widget redraws a cell on each keystroke, and opens a link to the
      // caret, outside the editor's own updates, so the DOM is what says when.
      this.observer = new MutationObserver((records) => {
        if (
          records.some(
            ({ type, target }) =>
              type === "childList" ||
              (target as Element).classList.contains(MARKDOWN_LINK),
          )
        ) {
          this.schedule();
        }
      });
      this.observer.observe(view.contentDOM, {
        childList: true,
        subtree: true,
        attributeFilter: ["class"],
      });
      view.contentDOM.addEventListener("focusin", this.schedule);
      view.contentDOM.addEventListener("focusout", this.schedule);
    }

    update(update: ViewUpdate) {
      const before = currentSearch(update.startState);
      const now = currentSearch(update.state);
      if (before.hits !== now.hits || before.current !== now.current) {
        this.schedule();
      }
    }

    /** Paint once what is going on now is done: the tables are drawn after
     * `update`, and a key in a cell both draws it and changes the note. */
    schedule = () => {
      if (!this.isDue) {
        this.isDue = true;
        queueMicrotask(this.paint);
      }
    };

    paint = () => {
      this.isDue = false;
      this.clear();
      const { hits, current } = currentSearch(this.view.state);
      if (this.destroyed || hits.length === 0 || !globalThis.CSS?.highlights) {
        return;
      }
      // Both run in the note's order, and no match runs over a line's end.
      let next = 0;
      for (const { rows } of drawnTables(this.view)) {
        for (const { line, tr } of rows) {
          while (next < hits.length && hits[next].from < line.from) {
            next += 1;
          }
          const first = next;
          while (
            next < hits.length &&
            hits[next].from < line.from + line.text.length
          ) {
            next += 1;
          }
          if (next > first) {
            this.paintRow(
              line.text,
              tr,
              hits.slice(first, next).map((hit, index) => ({
                from: hit.from - line.from,
                to: hit.to - line.from,
                name: first + index === current ? ACTIVE_HIT : HIT,
              })),
            );
          }
        }
      }
    };

    /** Mark the matches in one row, given by where they are in its line. */
    paintRow(
      line: string,
      tr: HTMLTableRowElement,
      hits: Array<{ from: number; to: number; name: HitName }>,
    ) {
      cellsIn(line).forEach(({ textFrom, text }, column) => {
        const own = hits.filter(
          ({ from, to }) => from < textFrom + text.length && to > textFrom,
        );
        const source =
          tr.children[column]?.querySelector<HTMLElement>(CELL_SOURCE);
        const parts =
          own.length > 0 && source
            ? drawnParts(text, source.textContent ?? "")
            : null;
        if (!source || !parts) {
          return;
        }
        for (const { from, to, name } of own) {
          const shown = parts.filter(
            ({ sourceFrom, sourceTo }) =>
              sourceFrom < to - textFrom && sourceTo > from - textFrom,
          );
          if (shown.length === 0) {
            continue;
          }
          const range = rangeIn(
            source,
            shown[0].drawnFrom,
            shown[shown.length - 1].drawnTo,
          );
          this.mark(name, range);
          const linkText = linkTextFor(range);
          if (linkText) {
            this.mark(name, linkText);
          }
        }
      });
    }

    mark(name: HitName, range: Range) {
      const highlight = highlightFor(name);
      highlight.add(range);
      this.painted.push({ highlight, range });
    }

    clear() {
      for (const { highlight, range } of this.painted) {
        highlight.delete(range);
      }
      this.painted = [];
    }

    destroy() {
      this.destroyed = true;
      this.observer.disconnect();
      this.view.contentDOM.removeEventListener("focusin", this.schedule);
      this.view.contentDOM.removeEventListener("focusout", this.schedule);
      this.clear();
    }
  },
);
