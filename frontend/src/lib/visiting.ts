import { useSyncExternalStore } from "react";

/**
 * Whether this page is a visitor's, who looks around a public demo as its demo
 * person (ADR-63). `null` until the server said so. It only decides what the
 * app shows: the server leaves out what a visitor may not read, and refuses
 * every change by itself.
 */
let visiting: boolean | null = null;
const listeners = new Set<() => void>();

export function noteVisiting(next: boolean): void {
  if (visiting !== next) {
    visiting = next;
    listeners.forEach((listener) => listener());
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Whether the server said by now if this page is a visitor's. */
export const isVisitingKnown = (): boolean => visiting !== null;

export const isVisitor = (): boolean => visiting === true;

export const useVisiting = (): boolean | null =>
  useSyncExternalStore(subscribe, () => visiting);

export const useIsVisitor = (): boolean => useVisiting() === true;

/** Which of its fields a demo left out of an answer. Each of them reads
 * "hidden in a demo" where its value would be (`HiddenInDemo`). */
export type OnADemo = { hidden_in_a_demo?: string[] };

export const isHiddenInDemo = (
  answer: OnADemo | null | undefined,
  field: string,
): boolean => answer?.hidden_in_a_demo?.includes(field) ?? false;
