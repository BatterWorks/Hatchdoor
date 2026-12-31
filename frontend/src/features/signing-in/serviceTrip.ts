// The trip of a browser to the outside sign-in service and back (ADR-58
// decision 13). It leaves this page and returns to `SERVICE_PATHS.callback`, where the
// app starts anew, so what the next page has to know waits in the tab's own
// storage. The server decides what the trip came to.

import { loadOwnPage, say } from "./ownPage";
import {
  enterWith,
  NOT_REACHED,
  send,
  type NewAuthenticator,
  type Person,
  type Refusal,
} from "./signInApi";

/** Where the service sends a browser back to, and where it tells the server that
 * somebody signed out there. */
export const SERVICE_PATHS = {
  callback: "/auth/callback",
  signedOut: "/auth/signed-out",
};

const TRIP_KEY = "hatchdoor_service_trip";
/** The page of the reader's own ways in, where they connect an account. */
const OWN_WAYS_IN = "/settings?page=you&open=sign-in";

/** `to`: the page to go on to. `ties`: to connect an account, not to sign
 * in. */
export type Trip = { to: string; ties: boolean; keep: boolean };

const FROM_NOWHERE: Trip = { to: "/", ties: false, keep: false };

const isTrip = (value: unknown): value is Trip =>
  typeof value === "object" &&
  value !== null &&
  // Never an address elsewhere.
  /^\/(?![/\\])/.test(String((value as Trip).to));

/** The trip this tab is on, or was on last. */
export function noted(): Trip {
  try {
    const trip: unknown = JSON.parse(sessionStorage.getItem(TRIP_KEY) ?? "");
    return isTrip(trip) ? trip : FROM_NOWHERE;
  } catch {
    return FROM_NOWHERE;
  }
}

function note(trip: Trip): void {
  try {
    sessionStorage.setItem(TRIP_KEY, JSON.stringify(trip));
  } catch {
    // Site data blocked: it goes on to the front page.
  }
}

// Why the last trip failed, for the page it goes on to.
export type TripFailure = Pick<Trip, "ties"> & {
  message: string;
  /** The account the reader came back with is somebody else's. */
  taken?: boolean;
};
let failure: TripFailure | null = null;
export const tripFailure = (): TripFailure | null => failure;
export const noteTripFailure = (next: TripFailure | null): void => {
  failure = next;
};

/** Leave for the service. Settles with why not, or with `null` once this page
 * is on screen again: the reader pressed Back there. */
async function leave(
  url: string,
  body: object,
  trip: Trip,
): Promise<Refusal | null> {
  const answer = await send(url, body);
  if (!(answer instanceof Response)) {
    return answer;
  }
  let address: string;
  try {
    ({ address } = (await answer.json()) as { address: string });
  } catch {
    return NOT_REACHED;
  }
  note(trip);
  failure = null;
  const isBack = new Promise<null>((settle) =>
    window.addEventListener("pageshow", () => settle(null), { once: true }),
  );
  window.location.assign(address);
  return isBack;
}

/** `another`: to pick another account than the one in use there. */
export function leaveToSignIn({
  keep,
  another = false,
}: {
  keep: boolean;
  another?: boolean;
}): Promise<Refusal | null> {
  const { pathname, search, hash } = window.location;
  const to =
    pathname === SERVICE_PATHS.callback
      ? noted().to
      : `${pathname}${search}${hash}`;
  return leave(
    "/api/v1/sign-in-service/leave",
    { keep_signed_in: keep, another_account: another },
    { to, ties: false, keep },
  );
}

/** `another` is as in `leaveToSignIn`. */
export async function leaveToTie(
  another: boolean,
  proof?: string,
): Promise<Refusal | null> {
  const refused = await leave(
    "/api/v1/me/sign-in-service/leave",
    { proof, another_account: another },
    { to: OWN_WAYS_IN, ties: true, keep: false },
  );
  if (refused) {
    if (refused.code === "no_sign_in_service") {
      // The question goes once the page knows, and its words with it.
      say(refused.message);
    }
    // The proof can have counted all the same.
    await loadOwnPage();
  }
  return refused;
}

/** Someone the service knows, who still has to give a code here. */
export type CodeNeeded = {
  service: string;
  sign_in_name: string;
  /** How they signed in there, in its own words. */
  words: string[];
  /** For someone who has no authenticator app on file yet. */
  authenticator?: NewAuthenticator;
};

/** What a trip came to. */
export type Arrival =
  | { state: "signed_in"; person: Person }
  | ({ state: "code_needed" } & CodeNeeded)
  | { state: "stranger"; service: string; account?: string }
  | { state: "tied"; service: string }
  | { state: "refused"; refused: Refusal };

/** Hand over what the service put behind the address. It counts once. */
export async function comeBack(search: string): Promise<Arrival> {
  const sent = new URLSearchParams(search);
  const text = (name: string) => sent.get(name) ?? undefined;
  const answer = await send(
    "/api/v1/sign-in-service/return",
    {
      code: text("code"),
      state: text("state"),
      error: text("error"),
      error_description: text("error_description"),
    },
    "POST",
    // The server asks the service in between.
    45_000,
  );
  if (!(answer instanceof Response)) {
    return { state: "refused", refused: answer };
  }
  try {
    const arrival = (await answer.json()) as Arrival;
    if (arrival.state === "signed_in") {
      enterWith(arrival.person);
    }
    return arrival;
  } catch {
    return { state: "refused", refused: NOT_REACHED };
  }
}
