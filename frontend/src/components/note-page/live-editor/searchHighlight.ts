// Marks the words of a `?q=` search query inside the editor, the way the
// rendered page marks them with `mark.search-hit`, so arriving from search
// lands on the same highlights whichever view the note opens in.
//
// The current match is a mark too, never a selection: the inline preview shows
// the raw Markdown of whatever is selected, so stepping to a match inside a
// link used to undo the link (#855).
//
// A match in a table is `tableSearchHits.ts`'s: the table widget draws in
// place of the text these marks are on.

import {
  Prec,
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
} from "@codemirror/state";
import { Decoration, EditorView, type DecorationSet } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import {
  caretTouches,
  focusChanged,
  focusField,
  treeGrew,
  inCode,
  treeSoFar,
} from "./focusState";
import { WIKILINK_OPEN } from "../../../lib/markdown";
import { isImageTarget } from "./imageWidgets";
import { labelEnd } from "./referenceLinks";
import { isPdfTarget } from "./renderedBlocks";

export type SearchHit = { from: number; to: number };

function queryRegExp(query: string): RegExp | null {
  const terms = query
    .split(/\s+/)
    .map((term) => term.trim())
    .filter((term) => term.length > 0)
    .map((term) => term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  return terms.length > 0 ? new RegExp(terms.join("|"), "giu") : null;
}

/** Every hit of `query` in `doc`, in document order. */
export function findSearchHits(doc: string, query: string): SearchHit[] {
  const regexp = queryRegExp(query);
  if (!regexp) {
    return [];
  }
  const hits: SearchHit[] = [];
  for (const match of doc.matchAll(regexp)) {
    if (match[0].length > 0) {
      hits.push({ from: match.index, to: match.index + match[0].length });
    }
  }
  return hits;
}

type HiddenIn = {
  from: number;
  to: number;
  /** The caret is in the link, which shows as written. */
  raw: boolean;
};

const WIKILINK = new RegExp(
  String.raw`${WIKILINK_OPEN}([^\]|]+)(?:\|([^\]]*))?\]\]`,
  "g",
);

/**
 * The link whose drawing leaves `hit` out: a match in the target of a link,
 * which shows only its text, or anywhere in a `[[Note]]`, which shows the
 * note's title in place of what is written.
 */
function linkHiding(state: EditorState, hit: SearchHit): HiddenIn | null {
  const at = treeSoFar(state).resolveInner(hit.from, 1);
  if (inCode(at)) {
    return null;
  }
  for (let node: SyntaxNode | null = at; node; node = node.parent) {
    if (
      node.name === "Link" &&
      (node.getChild("URL") || node.getChild("LinkLabel"))
    ) {
      const { from, to } = node;
      const label = labelEnd(state, node);
      return label !== null && hit.from >= label
        ? {
            from,
            to,
            raw: state.field(focusField) && caretTouches(state, from, to),
          }
        : null;
    }
  }
  const line = state.doc.lineAt(hit.from);
  for (const match of line.text.matchAll(WIKILINK)) {
    const from = line.from + match.index;
    const to = from + match[0].length;
    if (hit.from >= to || hit.to <= from) {
      continue;
    }
    const [, target, label] = match;
    // With no text of its own, a link to a file stays as written.
    const shown = label
      ? hit.from >= from + 2 + target.length + 1
      : isImageTarget(target) || isPdfTarget(target);
    // The wikilink extension asks for a caret inside, focused or not.
    return shown
      ? null
      : { from, to, raw: caretTouches(state, from + 1, to - 1) };
  }
  return null;
}

type Search = {
  query: string;
  /** Index of the match the reader is on. */
  current: number;
  hits: SearchHit[];
  /** The matches themselves. */
  words: DecorationSet;
  /** The links with a match in what they do not show. */
  links: DecorationSet;
};

const setSearch = StateEffect.define<{ query: string; current: number }>();

function mark(isCurrent: boolean, wholeLink: boolean) {
  return Decoration.mark({
    class: isCurrent ? "search-hit active-hit" : "search-hit",
    // What the editor draws for a `[[Note]]` sits at the link's end.
    inclusiveEnd: wholeLink,
  });
}

function drawMarks(
  state: EditorState,
  hits: SearchHit[],
  current: number,
): Pick<Search, "words" | "links"> {
  const words = hits.map((hit, index) =>
    mark(index === current, false).range(hit.from, hit.to),
  );
  // One mark per link, however many matches it hides: of two on the same
  // text, only the inner one shows.
  const links = new Map<number, { to: number; isCurrent: boolean }>();
  hits.forEach((hit, index) => {
    const link = linkHiding(state, hit);
    if (link && !link.raw) {
      const isCurrent =
        index === current || links.get(link.from)?.isCurrent === true;
      links.set(link.from, { to: link.to, isCurrent });
    }
  });
  return {
    words: Decoration.set(words, true),
    links: Decoration.set(
      Array.from(links, ([from, { to, isCurrent }]) =>
        mark(isCurrent, true).range(from, to),
      ),
      true,
    ),
  };
}

const searchField = StateField.define<Search>({
  create: () => ({
    query: "",
    current: 0,
    hits: [],
    words: Decoration.none,
    links: Decoration.none,
  }),
  update(value, tr) {
    let { query, current, hits } = value;
    let redraw = tr.docChanged || tr.selection !== undefined || treeGrew(tr);
    for (const effect of tr.effects) {
      if (effect.is(setSearch)) {
        ({ query, current } = effect.value);
        redraw = true;
      } else if (effect.is(focusChanged)) {
        redraw = true;
      }
    }
    if (!redraw || (query === "" && value.query === "")) {
      return value;
    }
    if (tr.docChanged || query !== value.query) {
      hits = findSearchHits(tr.state.doc.toString(), query);
    }
    return { query, current, hits, ...drawMarks(tr.state, hits, current) };
  },
  // Higher precedence draws inside. A match goes inside a link's own mark,
  // which it would otherwise cut into two links with an arrow each.
  provide: (field) => [
    Prec.highest(EditorView.decorations.from(field, (value) => value.words)),
    Prec.lowest(EditorView.decorations.from(field, (value) => value.links)),
  ],
});

export const searchHighlight: Extension = searchField;

/** The matches and which one the reader is on. `hits` is a new array whenever
 * the matches may have moved. */
export function currentSearch(
  state: EditorState,
): Readonly<Pick<Search, "hits" | "current">> {
  return state.field(searchField);
}

/** The matches as marked, in document order. */
export function searchHits(state: EditorState): SearchHit[] {
  return state.field(searchField).hits;
}

export function showSearch(
  view: EditorView,
  query: string,
  current: number,
): void {
  view.dispatch({ effects: setSearch.of({ query, current }) });
}
