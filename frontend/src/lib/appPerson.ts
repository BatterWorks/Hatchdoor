import { SIGNED_IN_ID_KEY } from "../app/constants";
import { safeGetItem, safeRemoveItem, safeSetItem } from "./storage";

/**
 * Whose app this page is, by the id that outlives a rename (#1062). What
 * someone typed and has not saved is kept for them alone, so the page belongs
 * to one person from the moment it knows whom until it loads again. When
 * somebody else signs in, here or in another tab, `App.tsx` loads it afresh:
 * a save or a read still on its way would go on as the first person's. Until
 * then the server refuses what it asks, by the id `api/api.ts` sends along.
 */
let person = safeGetItem(SIGNED_IN_ID_KEY);

// For a browser that stores nothing.
let signedIn: string | null = null;

/** The person last signed in to this browser, in any tab. */
export const signedInPerson = (): string | null =>
  safeGetItem(SIGNED_IN_ID_KEY) ?? signedIn;

/** The person this page is for, or `null` while it does not know. */
export const appPerson = (): string | null => person;

export function noteSignedInPerson(id: string): void {
  signedIn = id;
  // With no room for the new one, the one before must not stay.
  safeRemoveItem(SIGNED_IN_ID_KEY);
  safeSetItem(SIGNED_IN_ID_KEY, id);
}

export function forgetSignedInPerson(): void {
  signedIn = null;
  safeRemoveItem(SIGNED_IN_ID_KEY);
}

let onKnown: (() => void)[] = [];

/** Settles once the page knows its person. Nothing can be typed before that
 * (`useWriteMode`), or the text of a page whose person is unknown would go to
 * whoever signs in next. */
export const appPersonKnown = (): Promise<void> =>
  person !== null
    ? Promise.resolve()
    : new Promise((resolve) => onKnown.push(resolve));

/** Make this page the app of whoever signed in, unless it is somebody's. */
export function takeAppPerson(): void {
  person ??= signedInPerson();
  if (person !== null) {
    onKnown.forEach((resolve) => resolve());
    onKnown = [];
  }
}

/** Whether this browser is somebody else's by now, in this tab or another. */
export function isSomeoneElseSignedIn(): boolean {
  const now = signedInPerson();
  return person !== null && now !== null && now !== person;
}

/** Test seam: a page that was just loaded. */
export function resetAppPerson(): void {
  signedIn = null;
  person = safeGetItem(SIGNED_IN_ID_KEY);
}
