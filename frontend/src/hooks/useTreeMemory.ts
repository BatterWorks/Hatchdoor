import { useCallback, useMemo, useRef, useState, type RefObject } from "react";

const NO_FOLDERS: ReadonlySet<string> = new Set();

/** What the sidebar's folder tree remembers for as long as the page is open.
 * None of it is stored. */
export type TreeMemory = {
  /** The folders above the open note that the reader closed while it was
   * open. */
  closedByReader: ReadonlySet<string>;
  /** Records the reader opening or closing a folder above the open note. */
  setClosedByReader: (path: string, closed: boolean) => void;
  /** The row last used in each tree, by the tree's label. */
  lastRowsRef: RefObject<Map<string, string>>;
};

/**
 * Held above `FolderTree`, which unmounts whenever its Vault folds or the
 * scope changes, so a folder closed by hand is still closed when the tree
 * comes back (#847).
 *
 * The tree opens a note's folders to show it without saving that (#365), so
 * the reader's close belongs to that one note too: when `notePath` changes the
 * closed folders are forgotten, and one holding the new note opens to show it.
 */
export function useTreeMemory(notePath: string | null): TreeMemory {
  const [closed, setClosed] = useState({ notePath, paths: NO_FOLDERS });
  // Forget them as soon as the note changes, not merely while it differs:
  // returning to a note later is opening it again, and must show its folders.
  if (closed.notePath !== notePath) {
    setClosed({ notePath, paths: NO_FOLDERS });
  }
  const closedByReader =
    closed.notePath === notePath ? closed.paths : NO_FOLDERS;

  const setClosedByReader = useCallback((path: string, isClosed: boolean) => {
    setClosed((previous) => {
      const paths = new Set(previous.paths);
      if (isClosed) {
        paths.add(path);
      } else {
        paths.delete(path);
      }
      return { ...previous, paths };
    });
  }, []);

  const lastRowsRef = useRef(new Map<string, string>());

  return useMemo(
    () => ({ closedByReader, setClosedByReader, lastRowsRef }),
    [closedByReader, setClosedByReader],
  );
}
