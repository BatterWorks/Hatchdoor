/**
 * What a public demo says to a change (#1027): one sentence, wherever the
 * visitor is looking. A form says it above its buttons (`DemoRefusal`). A change
 * made with one press has no form, so the app's corner card says it.
 */
export const NOTHING_CHANGES = "This is a demo. Nothing can be changed here.";

/** The stable code of every refusal of a demo (`demo_read_only_response` in
 * `src/handlers/vaults.rs`, `Refused::Demo` in `src/people/refusals.rs`). */
const DEMO_READ_ONLY_CODE = "demo_read_only";

/** Whether the server refused because it is a demo. Takes a refusal, or the
 * body of an answer. */
export const isDemoRefusal = (
  refusal: { code?: unknown } | null | undefined,
): boolean => refusal?.code === DEMO_READ_ONLY_CODE;

const listeners = new Set<() => void>();

/** Say it in the corner card. */
export function sayNothingChanges(): void {
  listeners.forEach((listener) => listener());
}

/** For the one that shows the corner card. Gives the way to stop listening. */
export function onNothingChanges(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Say why a change made with one press was refused: a demo's refusal in the
 * corner card, any other with `otherwise`, where the page says such things. */
export function sayRefusal(
  refusal: { code?: unknown; message: string },
  otherwise: (message: string) => void,
): void {
  if (isDemoRefusal(refusal)) {
    sayNothingChanges();
  } else {
    otherwise(refusal.message);
  }
}
