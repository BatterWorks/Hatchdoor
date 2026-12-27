import { useEffect, useRef, type RefObject } from "react";

import { pathToNoteIdentity } from "../lib/notePath";
import { openNoteRow, scrollRowIntoView } from "../lib/treeRows";
import type { RecentNote } from "../types";

function reveal(nav: HTMLElement): boolean {
  const row = openNoteRow(nav);
  if (row) {
    scrollRowIntoView(row, "middle");
  }
  return row !== null;
}

/**
 * Scrolls the sidebar to the open note's row when the note opens (#847). The
 * row can come a while after the address changes: its Vault has to unfold, the
 * tree may still be loading, and a note just created is in no tree yet. So
 * the note stays owed until its row exists, and after that the scroll
 * position is the reader's own. Focus is never moved.
 */
export function useRevealOpenNote({
  scrollRef,
  currentPath,
  treeSettled,
  recentNotes,
  drawerOpen,
}: {
  scrollRef: RefObject<HTMLElement | null>;
  currentPath: string;
  /** False while the sidebar's lists are loading for a scope: the rows on
   * screen are about to be replaced, or to move. */
  treeSettled: boolean;
  recentNotes: RecentNote[];
  drawerOpen: boolean;
}) {
  /** The note already shown, where that left the sidebar, and whether
   * Recently viewed held the note by then. */
  const shownRef = useRef<{
    path: string;
    scrollTop: number;
    listed: boolean;
  } | null>(null);

  // After every render, because any of them can be the one that brings the
  // row; it costs a few comparisons once the note has been shown.
  useEffect(() => {
    const note = pathToNoteIdentity(currentPath);
    if (!note) {
      shownRef.current = null;
      return;
    }
    const nav = scrollRef.current;
    if (!nav || !treeSettled) {
      return;
    }
    const listed =
      recentNotes[0]?.slug === note.slug &&
      recentNotes[0].vaultId === note.vaultId;
    const shown = shownRef.current;
    if (shown?.path !== currentPath) {
      if (reveal(nav)) {
        shownRef.current = {
          path: currentPath,
          scrollTop: nav.scrollTop,
          listed,
        };
      }
      return;
    }
    // Recently viewed takes the note in once it has loaded, which can push
    // the tree down and the row out of view again. That happens once per
    // opening: every save also hands over a new list, and none of those may
    // take the sidebar from a reader who has moved on.
    if (listed && !shown.listed) {
      shown.listed = true;
      if (nav.scrollTop === shown.scrollTop) {
        reveal(nav);
      }
    }
  });

  // On a phone the sidebar is a drawer, and it opens on the open note.
  useEffect(() => {
    if (drawerOpen && scrollRef.current) {
      reveal(scrollRef.current);
    }
  }, [drawerOpen, scrollRef]);
}
