// Where a reader is in the note, by its text rather than by pixels (#855).
//
// The editor draws only the lines near the view and estimates the height of
// the rest, so the same pixel is another line a moment later. A line and its
// distance from the top of the pane stay true whatever the estimate says.

import type { Text } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

export type EditorPlace = {
  /** 1-based line of the note body, the first with text at the pane's top. */
  line: number;
  /** What the line says, to find it again in a note that changed since. */
  text: string;
  /** From the pane's top down to the line's, negative when it is above. */
  offset: number;
};

/** A place with what the page around the editor adds to it. */
export type NotePlace = EditorPlace & {
  /** The space under the note that a heading jump adds was there. */
  tail: boolean;
};

/** How the shell, which remembers a position per history entry, asks the
 * note page for one and gives it back. */
export type NotePlaceHandle = {
  /** Null when no editor shows the note. */
  read: () => NotePlace | null;
  /** `loading` while the note is still being read, `no-editor` once it is
   * shown another way. */
  returnTo: (place: NotePlace) => "there" | "loading" | "no-editor";
};

export function paneOf(view: EditorView): Element | null {
  return view.dom.closest(".note-pane");
}

/** The line a place names, or the nearest one that says the same. */
export function findPlace(doc: Text, place: EditorPlace): number {
  const line = Math.min(place.line, doc.lines);
  for (let away = 0; away < doc.lines; away += 1) {
    for (const candidate of [line - away, line + away]) {
      if (
        candidate >= 1 &&
        candidate <= doc.lines &&
        doc.line(candidate).text === place.text
      ) {
        return candidate;
      }
    }
  }
  return line;
}

/** Where a line is on screen: as drawn, or as estimated when it is not. */
function topOnScreen(view: EditorView, pos: number): number {
  return (
    view.coordsAtPos(pos, 1)?.top ??
    view.documentTop + view.lineBlockAt(pos).top
  );
}

export function readPlace(view: EditorView): EditorPlace | null {
  const pane = paneOf(view);
  if (!pane) {
    return null;
  }
  const { doc } = view.state;
  const paneTop = pane.getBoundingClientRect().top;
  const block = view.lineBlockAtHeight(paneTop - view.documentTop);
  // An empty line says nothing to find it by.
  let line = doc.lineAt(block.from);
  while (line.text.trim() === "" && line.number < doc.lines) {
    line = doc.line(line.number + 1);
  }
  return {
    line: line.number,
    text: line.text,
    offset: topOnScreen(view, line.from) - paneTop,
  };
}

/** Put a place back where it was. Does nothing when it already is there. */
export function returnToPlace(view: EditorView, place: EditorPlace): void {
  const pane = paneOf(view);
  if (!pane) {
    return;
  }
  const pos = view.state.doc.line(findPlace(view.state.doc, place)).from;
  if (pos < view.viewport.from || pos > view.viewport.to) {
    // Draws the lines around it, so that their heights are real.
    view.dispatch({ effects: EditorView.scrollIntoView(pos, { y: "start" }) });
  }
  const drift =
    topOnScreen(view, pos) - pane.getBoundingClientRect().top - place.offset;
  if (Math.abs(drift) > 1) {
    pane.scrollTop += drift;
  }
}
