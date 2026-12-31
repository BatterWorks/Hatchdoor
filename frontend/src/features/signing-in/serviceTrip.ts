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
/** The sign-in page, also on a server that skips it. */
export const SIGN_IN_PATH = "/sign-in";

const TRIP_KEY = "hatchdoor_service_trip";
/** The page of the reader's own ways in, where they connect an account. */
const OWN_WAYS_IN = "/settings?page=you&open=sign-in";

/** What a trip is for: to sign in, to connect an account, to show that it is
 * them, or to come in by a setup or invite link. */
type Purpose = "sign-in" | "tie" | "proof" | "link";

export type Trip = {
  /** The page to go on to. */
  to: string;
  purpose: Purpose;
  keep: boolean;
  /** The sign-in name chosen on the page of a setup link. */
  name?: string;
};

const FROM_NOWHERE: Trip = { to: "/", purpose: "sign-in", keep: false };

const isTrip = (value: unknown): value is Trip =>
  typeof value === "object" &&
  value !== null &&
  // Never an address elsewhere.
  /^\/(?![/\\])/.test(String((value as Trip).to));

/** The trip this tab is on, or was on last. */
export function noted(): Trip {
  try {
    const trip: unknown = JSON.parse(sessionStorage.getItem(TRIP_KEY) ?? "");
    return isTrip(trip) ? { ...FROM_NOWHERE, ...trip } : FROM_NOWHERE;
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

/** The reader begins again on the page the last trip left. */
export function forgetTrip(): void {
  try {
    sessionStorage.removeItem(TRIP_KEY);
  } catch {
    // Site data blocked: nothing was noted.
  }
}

// Why the last trip failed, for the page it goes on to.
export type TripFailure = Pick<Trip, "purpose"> & {
  message: string;
  /** The account the reader came back with is somebody else's. */
  taken?: boolean;
};
let failure: TripFailure | null = null;
export const tripFailure = (): TripFailure | null => failure;
export const noteTripFailure = (next: TripFailure | null): void => {
  failure = next;
};

// What a trip for a proof came to, for the page it goes back to.
let proofNews: string | null = null;
export const noteProofNews = (news: string | null): void => {
  proofNews = news;
};
export const lastProofNews = (): string | null => proofNews;

/** Leave for the service. Settles with why not, or with `null` once this page
 * is on screen again: the reader pressed Back there. `isByItself`: nobody
 * pressed anything, so Back passes this page by. */
async function leave(
  url: string,
  body: object,
  trip: Trip,
  isByItself = false,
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
  const isBack = new Promise<null>((settle) => {
    const show = ({ persisted }: PageTransitionEvent) => {
      // The other one is this page itself, done loading.
      if (persisted) {
        window.removeEventListener("pageshow", show);
        settle(null);
      }
    };
    window.addEventListener("pageshow", show);
  });
  if (isByItself) {
    window.location.replace(address);
  } else {
    window.location.assign(address);
  }
  return isBack;
}

/** The page the reader is on. */
function here(): string {
  const { pathname, search, hash } = window.location;
  return pathname === SERVICE_PATHS.callback
    ? noted().to
    : pathname === SIGN_IN_PATH
      ? "/"
      : `${pathname}${search}${hash}`;
}

/** `another`: to pick another account than the one in use there. */
export function leaveToSignIn({
  keep,
  another = false,
  isByItself,
}: {
  keep: boolean;
  another?: boolean;
  isByItself?: boolean;
}): Promise<Refusal | null> {
  return leave(
    "/api/v1/sign-in-service/leave",
    { keep_signed_in: keep, another_account: another },
    { to: here(), purpose: "sign-in", keep },
    isByItself,
  );
}

/** For whoever holds a setup link, with the sign-in name they chose. `another`
 * is as in `leaveToSignIn`. */
export const leaveToSetUp = (code: string, name: string, another: boolean) =>
  leave(
    "/api/v1/setup/leave",
    { code, sign_in_name: name, another_account: another },
    { to: `/setup#${code}`, purpose: "link", keep: false, name },
  );

/** The same for the person an invite link is for. */
export const leaveToJoin = (code: string, another: boolean) =>
  leave(
    "/api/v1/invite/leave",
    { code, another_account: another },
    { to: `/invite#${code}`, purpose: "link", keep: false },
  );

/** To sign in there once more, as the proof before a change. `to`: where to go
 * on, when that is not this page. */
export async function leaveToProve(to = here()): Promise<Refusal | null> {
  const refused = await leave(
    "/api/v1/me/proof/leave",
    {},
    { to, purpose: "proof", keep: false },
  );
  if (refused) {
    await loadOwnPage();
  }
  return refused;
}

/** `another` is as in `leaveToSignIn`. */
export async function leaveToTie(
  another: boolean,
  proof?: string,
): Promise<Refusal | null> {
  const refused = await leave(
    "/api/v1/me/sign-in-service/leave",
    { proof, another_account: another },
    { to: OWN_WAYS_IN, purpose: "tie", keep: false },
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
  | { state: "tied" | "proved"; service: string }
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
