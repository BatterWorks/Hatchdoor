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
// The marker is also the loop guard. A page that arrives with it has already
// tried, so a refusal there gets the sign-in prompt instead of another trip,
// for as long as the page lives. Any request admitted in between proves
// nothing: a proxy may let some paths through and refuse the rest. A proxy
// that sends the browser back without the query would defeat the marker, so
// the trip is also noted in session storage for a minute. The marker alone
// still guards when the browser blocks site data.

/** The query parameter that marks a navigation meant for the proxy. Its
 * pattern in the worker's denylist must match it. */
export const SIGN_IN_MARKER = "hatchdoor-sign-in";

const TRIP_KEY = "hatchdoor_sign_in_trip";
/** How long a noted trip counts. Coming back from a proxy that already has a
 * session takes seconds; a later visit is a new expiry. */
const TRIP_WINDOW_MS = 60_000;

let tried = false;

/** The address with the marker added, its path, query and fragment kept. */
export function signInAddress(href: string = window.location.href): string {
  const url = new URL(href);
  url.searchParams.set(SIGN_IN_MARKER, "1");
  return url.toString();
}

/**
 * Remove the marker from the address and remember whether this page is back
 * from a trip to the proxy. Runs once, before the router reads the address,
 * so no route ever sees the marker.
 */
export function takeSignInMarker(): void {
  tried = takeNotedTrip();
  const url = new URL(window.location.href);
  if (!url.searchParams.has(SIGN_IN_MARKER)) {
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
  try {
    sessionStorage.setItem(TRIP_KEY, String(Date.now()));
  } catch {
    // Site data blocked: the marker still guards.
  }
  window.location.replace(signInAddress());
}

/** Whether a trip was noted within the window. A note counts once. */
function takeNotedTrip(): boolean {
  try {
    const noted = sessionStorage.getItem(TRIP_KEY);
    if (noted === null) {
      return false;
    }
    sessionStorage.removeItem(TRIP_KEY);
    return Date.now() - Number(noted) < TRIP_WINDOW_MS;
  } catch {
    return false;
  }
}

/** Test seam: forget any attempt. */
export function resetProxySignIn(): void {
  tried = false;
}
