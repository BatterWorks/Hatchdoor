// Marks matches in table cells: those of a `?q=` search (#885), and those of
// the find bar while it is open (#981). The table widget draws in place of the
// table's text, so the editor's own marks (`searchHighlight.ts`, and
// CodeMirror's for the bar) have nothing to sit on there.
//
// The marks are painted with the CSS Custom Highlight API, over ranges of what
// the widget drew. The other passes over cells wrap text in spans; this one
// changes nothing in a cell, so it cannot move the caret, cut a drawn link in
// two or end up in what the cell is read back as. A browser without the API
// shows the table with no marks.
//
// Stepping to a match scrolls to what is drawn for it too (`centreTableHit`,
// #971).

import { getSearchQuery, searchPanelOpen } from "@codemirror/search";
import type { EditorState, Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";

import { paneOf } from "./place";
import { currentSearch, type SearchHit } from "./searchHighlight";
import {
  CELL_SOURCE,
  cellsIn,
  drawnParts,
  drawnTables,
  type DrawnTable,
} from "./tableCells";
import { isTypedIn, LINK_CLASS, LINK_TEXT_CLASS, rangeIn } from "./tableLinks";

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

/** What a reader does that ends the hold on a match. */
const READER_ACTS = ["wheel", "touchstart", "pointerdown", "keydown"] as const;

/** What ends the hold each editor has on a match, if it has one. */
const holds = new WeakMap<EditorView, () => void>();

const MARKDOWN_LINK = "cm-atomic-link-wrap";

/** Whether a link in a cell shows as written: a Markdown link while the caret
 * is in it, a wikilink while the caret is anywhere in the cell. */
const isRaw = (link: Element) =>
  link.classList.contains(MARKDOWN_LINK)
    ? link.classList.contains("active")
    : isTypedIn(link);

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

/** The cells of a row that draw what stands between two offsets of its text,
 * and what they draw for it, none of which may show. */
function rangesDrawnFor(
  row: string,
  tr: HTMLTableRowElement,
  from: number,
  to: number,
): Array<{ source: HTMLElement; ranges: Range[] }> {
  return cellsIn(row).flatMap(({ textFrom, text }, column) => {
    // A cell the header has no column for is not there, or hidden.
    const source = tr.children[column]?.querySelector<HTMLElement>(
      `:not([hidden]) > ${CELL_SOURCE}`,
    );
    if (!source || from >= textFrom + text.length || to <= textFrom) {
      return [];
    }
    const shown = (drawnParts(text, source.textContent ?? "") ?? []).filter(
      ({ sourceFrom, sourceTo }) =>
        sourceFrom < to - textFrom && sourceTo > from - textFrom,
    );
    if (shown.length === 0) {
      return [{ source, ranges: [] }];
    }
    const range = rangeIn(
      source,
      shown[0].drawnFrom,
      shown[shown.length - 1].drawnTo,
    );
    const linkText = linkTextFor(range);
    return [{ source, ranges: linkText ? [range, linkText] : [range] }];
  });
}

type DrawnRow = DrawnTable["rows"][number];

/** The row drawn for a match in a table. The match may be in what no row
 * draws: the mark in front of one, or the dashes, which stand between the
 * header and the first row. */
function rowDrawnFor(view: EditorView, hit: SearchHit): DrawnRow | undefined {
  const { doc } = view.state;
  return drawnTables(view)
    .find(({ table }) => {
      const from = doc.lineAt(table.from).from;
      return hit.from >= from && hit.from < table.to;
    })
    ?.rows.findLast(({ from }) => hit.from >= doc.lineAt(from).from);
}

/** Where a match shows in the row drawn for it. One that does not show, such
 * as a picture's path, has no size: its cell stands in for it, and the row for
 * a cell the header has no column for. */
function rectIn({ from, text, tr }: DrawnRow, hit: SearchHit): DOMRect {
  const [cell] = rangesDrawnFor(text, tr, hit.from - from, hit.to - from);
  return (
    cell?.ranges
      .map((range) => range.getBoundingClientRect())
      .find(({ width }) => width > 0) ??
    (cell?.source.parentElement ?? tr).getBoundingClientRect()
  );
}

/** Where a match in a drawn table shows, or `null` for one elsewhere. */
export function drawnRectOf(view: EditorView, hit: SearchHit): DOMRect | null {
  const row = rowDrawnFor(view, hit);
  return row ? rectIn(row, hit) : null;
}

/**
 * Bring a match in a drawn table to the middle of the pane (#971). The editor
 * takes a whole table for one place, so its own scrolling ends at the table's
 * edge. Call it after asking for that. Does nothing for a match elsewhere.
 * Pictures in the rows above load once they are near and push the match away,
 * so it is held there for two seconds, or until the reader does something.
 */
export function centreTableHit(view: EditorView, hit: SearchHit): void {
  // Asking for a place on screen has the editor do the scrolling it was asked
  // for, which draws a table that was far away.
  view.coordsAtPos(hit.from);
  holds.get(view)?.();
  const pane = paneOf(view);
  const row = rowDrawnFor(view, hit);
  if (!pane || !row) {
    return;
  }
  const { tr } = row;
  const wrap = tr.closest(".cm-atomic-table")!;
  const centre = () => {
    // Asked again each time: a link is drawn a moment after its table.
    const rect = rectIn(row, hit);
    const paneRect = pane.getBoundingClientRect();
    const drift =
      rect.top + rect.height / 2 - (paneRect.top + paneRect.height / 2);
    if (Math.abs(drift) > 1) {
      pane.scrollTop += drift;
    }
    // A wide table scrolls sideways on its own.
    const wrapRect = wrap.getBoundingClientRect();
    if (rect.left < wrapRect.left || rect.right > wrapRect.right) {
      wrap.scrollLeft +=
        rect.left + rect.width / 2 - (wrapRect.left + wrapRect.width / 2);
    }
  };
  centre();

  const deadline = performance.now() + 2000;
  let frame = 0;
  const stop = () => {
    cancelAnimationFrame(frame);
    for (const type of READER_ACTS) {
      window.removeEventListener(type, stop, true);
    }
  };
  const hold = () => {
    if (performance.now() > deadline || !tr.isConnected) {
      stop();
      return;
    }
    centre();
    frame = requestAnimationFrame(hold);
  };
  for (const type of READER_ACTS) {
    window.addEventListener(type, stop, { capture: true, passive: true });
  }
  frame = requestAnimationFrame(hold);
  holds.set(view, stop);
}

type MarkedHit = SearchHit & { name: HitName };

/** The find bar's matches in a stretch of the note: the selected ones, one of
 * which it is on, and the others while it is open. Closed, it still steps with
 * `F3`. */
function findBarHits(state: EditorState, from: number, to: number) {
  const query = getSearchQuery(state);
  if (!query.valid) {
    return { selected: [], others: [] };
  }
  const isSame = (a: SearchHit, b: SearchHit) =>
    a.from === b.from && a.to === b.to;
  const matches: SearchHit[] = [];
  const cursor = query.getCursor(state, from, to);
  for (let next = cursor.next(); !next.done; next = cursor.next()) {
    const match = { from: next.value.from, to: next.value.to };
    // A regular expression can match nothing at all.
    if (match.to > match.from) {
      matches.push(match);
    }
  }
  const selected = state.selection.ranges.filter((range) => {
    if (range.empty || range.from < from || range.from >= to) {
      return false;
    }
    if (matches.some((match) => isSame(match, range))) {
      return true;
    }
    // Going back, the bar may be on a match that overlaps the one before it.
    const first = query.getCursor(state, range.from, to).next();
    return !first.done && isSame(first.value, range);
  });
  const others = searchPanelOpen(state)
    ? matches.filter((match) => !selected.some((range) => isSame(match, range)))
    : [];
  const named = (hits: readonly SearchHit[], name: HitName) =>
    hits.map<MarkedHit>(({ from, to }) => ({ from, to, name }));
  return { selected: named(selected, ACTIVE_HIT), others: named(others, HIT) };
}

/** Whether the find bar may have other matches after an update. */
function findBarChanged(update: ViewUpdate): boolean {
  const { startState, state } = update;
  const query = getSearchQuery(state);
  const before = getSearchQuery(startState);
  return (
    !query.eq(before) ||
    searchPanelOpen(state) !== searchPanelOpen(startState) ||
    (query.valid && (update.docChanged || update.selectionSet))
  );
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
      if (
        before.hits !== now.hits ||
        before.current !== now.current ||
        findBarChanged(update)
      ) {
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
      const { state } = this.view;
      if (this.destroyed || !globalThis.CSS?.highlights) {
        return;
      }
      const { hits, current } = currentSearch(state);
      const searchHits = hits.map<MarkedHit>(({ from, to }, index) => ({
        from,
        to,
        name: index === current ? ACTIVE_HIT : HIT,
      }));
      const isFinding = getSearchQuery(state).valid;
      if (searchHits.length === 0 && !isFinding) {
        return;
      }
      for (const { table, rows } of drawnTables(this.view)) {
        const { selected, others } = findBarHits(state, table.from, table.to);
        [searchHits, others, selected].forEach((marked) =>
          this.paintRows(rows, marked),
        );
      }
    };

    /** Mark what a table's rows draw for `hits`. They are in the note's order. */
    paintRows(rows: DrawnTable["rows"], hits: MarkedHit[]) {
      let next = 0;
      for (const { from, text, tr } of rows) {
        while (next < hits.length && hits[next].to <= from) {
          next += 1;
        }
        // The last one may go on in the next row.
        for (
          let at = next;
          at < hits.length && hits[at].from < from + text.length;
          at += 1
        ) {
          const hit = hits[at];
          for (const { ranges } of rangesDrawnFor(
            text,
            tr,
            hit.from - from,
            hit.to - from,
          )) {
            ranges.forEach((range) => this.mark(hit.name, range));
          }
        }
      }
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
