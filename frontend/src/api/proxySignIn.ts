// Getting a sign-in proxy (Cloudflare Access, an SSO gateway) to sign the
// browser in again when its session has expired (#812).
//
// The service worker answers navigations from its precached shell, so the
// proxy never sees a document request and cannot redirect to its login page.
// When the API is refused by something other than Hatchdoor, the app reopens
// the same address with a marker in its query. The worker's navigation
// denylist matches the marker (`NAVIGATION_DENYLIST` in
// `frontend/vite.config.ts`), so that one navigation reaches the network, and
// the proxy signs the browser in and sends it back to the marked address.
//
// A proxy may sign in through pages on this same address, so the worker also
// lets every other navigation through until the trip ends (#814,
// `frontend/public/sign-in-trip.js`). The marker's value is the trip's id: the
// page that comes back tells the worker which trip that was, and the trip of
// another tab goes on.
//
// The marker is also the loop guard. A page that arrives with it has already
// tried, so a refusal there gets the sign-in prompt instead of another trip,
// for as long as the page lives. Any request admitted in between proves
// nothing: a proxy may let some paths through and refuse the rest. A proxy
// that sends the browser back without the query would defeat the marker, so
// the trip is also noted in session storage for a minute. The marker alone
// still guards when the browser blocks site data.

import { noteOwnReload } from "../lib/unattended";

/** The query parameter that marks a navigation meant for the proxy. Its
 * pattern in the worker's denylist must match it. */
export const SIGN_IN_MARKER = "hatchdoor-sign-in";

/** The message that tells the worker a trip has ended. */
export const SIGN_IN_END = "hatchdoor-sign-in-end";

const TRIP_KEY = "hatchdoor_sign_in_trip";
/** How long a noted trip counts. Coming back from a proxy that already has a
 * session takes seconds; a later visit is a new expiry. */
const TRIP_WINDOW_MS = 60_000;

let tried = false;

/** The address with the trip's marker added, its path, query and fragment
 * kept. */
export function signInAddress(
  id: string,
  href: string = window.location.href,
): string {
  const url = new URL(href);
  url.searchParams.set(SIGN_IN_MARKER, id);
  return url.toString();
}

/**
 * Remove the marker from the address and remember whether this page is back
 * from a trip to the proxy. Runs once, before the router reads the address,
 * so no route ever sees the marker. Ends the trip for the worker too.
 */
export function takeSignInMarker(): void {
  const noted = takeNotedTrip();
  tried = noted !== null && Date.now() - startedAt(noted) < TRIP_WINDOW_MS;
  const url = new URL(window.location.href);
  const marked = url.searchParams.get(SIGN_IN_MARKER);
  for (const id of new Set([noted, marked])) {
    if (id !== null) {
      endWorkerTrip(id);
    }
  }
  if (marked === null) {
    return;
  }
  url.searchParams.delete(SIGN_IN_MARKER);
  window.history.replaceState(window.history.state, "", url.toString());
  tried = true;
}

/** Whether this page came back from a trip to the proxy. */
export function signInAlreadyTried(): boolean {
  return tried;
}

/** Leave for the marked address. `replace` keeps it out of the history, so
 * Back never returns to it. */
export function startProxySignIn(): void {
  // Not `crypto.randomUUID`, which plain HTTP on a LAN does not have.
  const id = `${Date.now()}.${Math.random().toString(36).slice(2)}`;
  try {
    sessionStorage.setItem(TRIP_KEY, id);
  } catch {
    // Site data blocked: the marker still guards.
  }
  noteOwnReload();
  window.location.replace(signInAddress(id));
}

/** The noted trip's id. A note counts once. */
function takeNotedTrip(): string | null {
  try {
    const noted = sessionStorage.getItem(TRIP_KEY);
    sessionStorage.removeItem(TRIP_KEY);
    return noted;
  } catch {
    return null;
  }
}

/** When a noted trip started: the part of its id before the dot. */
function startedAt(id: string): number {
  return Number(id.split(".")[0]);
}

/** Tell the worker the app is back, so it answers navigations again. Without
 * a worker nobody is told: `ready` never settles. */
function endWorkerTrip(id: string): void {
  void navigator.serviceWorker?.ready.then((registration) =>
    registration.active?.postMessage({ type: SIGN_IN_END, id }),
  );
}

/** Test seam: forget any attempt. */
export function resetProxySignIn(): void {
  tried = false;
}
