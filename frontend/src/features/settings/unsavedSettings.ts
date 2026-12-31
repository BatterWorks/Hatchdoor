import { useEffect, useSyncExternalStore } from "react";

let hasUnsaved = false;
const listeners = new Set<() => void>();

function note(next: boolean): void {
  hasUnsaved = next;
  listeners.forEach((listener) => listener());
}

function watch(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Whether Settings holds changes that are not saved, for what leaves the app
 * from there. A dialog that lies over Settings asks it too. */
export const useHasUnsavedSettings = () =>
  useSyncExternalStore(watch, () => hasUnsaved);

/** Says so for as long as the page is open. */
export function useNoteUnsavedSettings(next: boolean): void {
  useEffect(() => {
    note(next);
    return () => note(false);
  }, [next]);
}
