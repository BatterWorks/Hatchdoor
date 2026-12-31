// Central API access layer. Whoever uses the app is known by a cookie the
// browser sends along by itself and no script can read (ADR-58), so nothing
// here holds or attaches a credential.

import { appPerson } from "../lib/appPerson";
import { isUnattended } from "../lib/unattended";

export const DEFAULT_FETCH_TIMEOUT_MS = 15_000;

/** How often this page has signed in. A request sent before the last time
 * says nothing about who is signed in now. */
let signIns = 0;

/** Say that this page has just signed in. */
export function noteSignedIn(): void {
  signIns += 1;
}

const resumers = new Set<() => void>();

/** Say that whoever was signed in here is back, over an app that stayed as it
 * was. */
export function noteSignedInAgain(): void {
  noteSignedIn();
  for (const resume of [...resumers]) {
    resume();
  }
}

/** Hear of {@link noteSignedInAgain}. Returns the unsubscribe. */
export function onSignedInAgain(resume: () => void): () => void {
  resumers.add(resume);
  return () => {
    resumers.delete(resume);
  };
}

/** Put on a request once nobody has touched this page for a while, so that a
 * tab left open does not keep a sign-in going (`UNATTENDED_HEADER` in
 * src/auth.rs). */
const UNATTENDED_HEADER = "X-Hatchdoor-Unattended";

/** Whose page asks (`PERSON_HEADER` in src/auth.rs). The server refuses it once
 * the browser is signed in as somebody else, so nothing one person typed is
 * saved as another's (#1062). */
const PERSON_HEADER = "X-Hatchdoor-Person";

/** Who refused a request: Hatchdoor itself, which wants a sign-in, or a
 * sign-in proxy in front of it, which wants one of its own (#812). */
export type AuthRefusal = "hatchdoor" | "proxy";
type UnauthorizedHandler = (source: AuthRefusal) => void;
let unauthorizedHandler: UnauthorizedHandler | null = null;

/** The header Hatchdoor puts on its own authentication 401s
 * (`AUTH_REQUIRED_HEADER` in src/auth.rs). A 401 without it came from
 * something in front of Hatchdoor. */
const AUTH_REQUIRED_HEADER = "X-Hatchdoor-Auth";

/** Register a callback fired whenever a request is refused for want of
 * authentication, told which side refused it. */
export function onUnauthorized(handler: UnauthorizedHandler | null): void {
  unauthorizedHandler = handler;
}

/** On every refusal of plain HTTP (`HTTPS_NEEDED` in src/door.rs): `required`
 * from outside the home network, `required-everywhere` at home too. */
const HTTPS_HEADER = "X-Hatchdoor-Https";
let httpsNeededHandler: ((everywhere: boolean) => void) | null = null;

/** Register a callback fired when the server takes nothing from this page
 * because it came over plain HTTP. */
export function onHttpsNeeded(
  handler: ((everywhere: boolean) => void) | null,
): void {
  httpsNeededHandler = handler;
}

/** `RequestInit` plus an optional per-call timeout override. Slow-by-nature
 * requests (attachment uploads, note mutations on large vaults) need more than
 * the default read timeout. */
export type ApiFetchInit = RequestInit & { timeoutMs?: number };

/**
 * Fetch wrapper that gives up on a slow request and notifies the unauthorized
 * handler of a refused one.
 *
 * Redirects are not followed. Hatchdoor's API sends none, so one means a
 * sign-in proxy redirected the request to its login page. Followed, that
 * redirect would end in a cross-origin failure indistinguishable from being
 * offline; not followed, it arrives as an `opaqueredirect` response.
 */
export async function apiFetch(
  input: RequestInfo | URL,
  init?: ApiFetchInit,
): Promise<Response> {
  const { timeoutMs = DEFAULT_FETCH_TIMEOUT_MS, ...requestInit } = init ?? {};
  const said = {
    ...(isUnattended() && { [UNATTENDED_HEADER]: "1" }),
    ...(appPerson() !== null && { [PERSON_HEADER]: appPerson()! }),
  };
  if (Object.keys(said).length > 0) {
    const headers = new Headers(requestInit.headers);
    for (const [name, value] of Object.entries(said)) {
      headers.set(name, value);
    }
    requestInit.headers = headers;
  }
  const sentAfter = signIns;
  const timeoutController = new AbortController();
  const timeoutId = window.setTimeout(() => {
    timeoutController.abort(
      new DOMException("Request timed out", "AbortError"),
    );
  }, timeoutMs);
  const callerSignal = init?.signal;
  const abortFromCaller = () => {
    timeoutController.abort(
      callerSignal?.reason ?? new DOMException("Aborted", "AbortError"),
    );
  };
  if (callerSignal?.aborted) {
    abortFromCaller();
  } else {
    callerSignal?.addEventListener("abort", abortFromCaller, { once: true });
  }

  try {
    const res = await fetch(input, {
      ...requestInit,
      redirect: "manual",
      signal: timeoutController.signal,
    });
    const https = res.status === 403 ? res.headers.get(HTTPS_HEADER) : null;
    if (https) {
      httpsNeededHandler?.(https === "required-everywhere");
    }
    const source = refusalSource(res);
    // Answers still in flight from before a sign-in would otherwise ask for
    // the next one.
    if (source && sentAfter === signIns) {
      unauthorizedHandler?.(source);
    }
    return res;
  } finally {
    window.clearTimeout(timeoutId);
    callerSignal?.removeEventListener("abort", abortFromCaller);
  }
}

function refusalSource(res: Response): AuthRefusal | null {
  if (res.type === "opaqueredirect") {
    return "proxy";
  }
  if (res.status !== 401) {
    return null;
  }
  return res.headers.get(AUTH_REQUIRED_HEADER) === "required"
    ? "hatchdoor"
    : "proxy";
}

/** Say that nobody is signed in any more. */
export function notifyUnauthorized(): void {
  unauthorizedHandler?.("hatchdoor");
}
