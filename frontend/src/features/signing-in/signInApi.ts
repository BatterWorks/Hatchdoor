// Setting up, signing in and signing out (ADR-58). The sign-in itself is a
// cookie the page's scripts cannot read, so nothing here holds a credential.

import { useSyncExternalStore } from "react";

import { apiFetch } from "../../api/api";
import {
  SIGNED_IN_AS_KEY,
  SIGNED_OUT_KEY,
  TOKEN_OF_2X_KEY,
} from "../../app/constants";
import {
  forgetSignedInPerson,
  noteSignedInPerson,
  signedInPerson,
} from "../../lib/appPerson";
import { safeGetItem, safeRemoveItem, safeSetItem } from "../../lib/storage";
import { noteVisiting } from "../../lib/visiting";

/** What the server says about whoever is asking. */
export type Session = {
  /** How many days "Keep me signed in" lasts at most. */
  sign_in_days?: number;
  /** The name of the outside service people can sign in with here. */
  sign_in_service?: string;
  /** Go there without a sign-in page in between. */
  sign_in_direct?: boolean;
} & (
  | { state: "signed_out" | "damaged" }
  | {
      state: "not_set_up";
      /** It was updated from 2.x, and its old web token opens the setup. */
      old_web_token?: boolean;
      /** Until when the agents of 2.x keep working with the token they share. */
      agents_of_2x_until?: string;
    }
  | { state: "signed_in"; person: Person }
  /** A public demo, where everybody looks around as this person. */
  | { state: "visiting"; person: Person }
);

/** Whether nobody set this server up since it ran 2.x with a web token, which
 * then opens the setup. */
export const wasJustUpdated = (session: Session | null): boolean =>
  session?.state === "not_set_up" && session.old_web_token === true;

/** "30 days", for how long the agents of 2.x keep working. Counted up: on the
 * first day the last moment is just under 30 days away. */
export function agentsOf2xLast(session: Session | null): string | null {
  const until =
    session?.state === "not_set_up" ? session.agents_of_2x_until : undefined;
  if (!until) {
    return null;
  }
  const days = Math.ceil(
    (Date.parse(until) - Date.now()) / (24 * 60 * 60 * 1000),
  );
  return days > 0 ? `${days} day${days === 1 ? "" : "s"}` : null;
}

/** `id` outlives a rename. */
export type Person = { id: string; sign_in_name: string; admin: boolean };

/** Why the server did not do what was asked. `field` names the field at
 * fault, when one is. `null` for a code means the answer was not Hatchdoor's:
 * it is away, or something in front of it answered. */
export type Refusal = {
  code: string | null;
  message: string;
  field?: string;
  /** Seconds to wait first, after too many wrong tries. */
  retryAfter?: number;
  /** For someone who has no authenticator app on file yet. */
  authenticator?: NewAuthenticator;
};

/** A key to add to an authenticator app, in its three forms: to type, as an
 * address that opens the app, and as a code to scan, one string of `0` and `1`
 * per row. It counts once it is sent back with the code the app shows. */
export type NewAuthenticator = { key: string; address: string; scan: string[] };

/** The answer to a sign-in: who that is, or why not. */
export type SignInAnswer =
  { person: Person; refused?: undefined } | { refused: Refusal };

export const NOT_REACHED: Refusal = {
  code: null,
  message: "Could not reach the Hatchdoor server. Try again in a moment.",
};

// The name this tab saw last, for a browser that stores nothing and for a tab
// that is still open after another one signed out.
let signedInAs: string | null = null;

// Whether that person is an admin, `null` until the server said so.
let amAdmin: boolean | null = null;
const adminListeners = new Set<() => void>();

function noteAdmin(next: boolean | null): void {
  amAdmin = next;
  adminListeners.forEach((listener) => listener());
}

function watchAdmin(listener: () => void): () => void {
  adminListeners.add(listener);
  return () => adminListeners.delete(listener);
}

/** Whether the reader is an admin, as last heard. It only decides what the
 * app shows: the server refuses the rest by itself. */
export const useAmAdmin = (): boolean | null =>
  useSyncExternalStore(watchAdmin, () => amAdmin);

// How many days a sign-in lasts at most, as last heard.
let signInDays = 30;
const daysListeners = new Set<() => void>();

function watchSignInDays(listener: () => void): () => void {
  daysListeners.add(listener);
  return () => daysListeners.delete(listener);
}

export const useSignInDays = (): number =>
  useSyncExternalStore(watchSignInDays, () => signInDays);

// That the reader signed out, for a browser with no room to keep it.
let signedOut = false;

/** This browser is signed in as `person` from now on. */
export function enterWith(person: Person): void {
  signedInAs = person.sign_in_name;
  noteAdmin(person.admin);
  signedOut = false;
  safeRemoveItem(SIGNED_OUT_KEY);
  // With no room for the new name, the one before must not stay.
  safeRemoveItem(SIGNED_IN_AS_KEY);
  safeSetItem(SIGNED_IN_AS_KEY, person.sign_in_name);
  noteSignedInPerson(person.id);
}

export function forgetSignedInAs(): void {
  signedInAs = null;
  noteAdmin(null);
  safeRemoveItem(SIGNED_IN_AS_KEY);
  forgetSignedInPerson();
}

/** The sign-in name last signed in here, in any tab: they share the sign-in.
 * Nobody once they signed out in this tab. */
export function lastSignedInAs(): string | null {
  signedInAs = safeGetItem(SIGNED_IN_AS_KEY) ?? signedInAs;
  return signedInAs;
}

/** Who is signed in, or why nobody is. `null` when the server gave no such
 * answer: it is away, or it is a demo that shows notes alone. */
export async function readSession(): Promise<Session | null> {
  const before = signedInPerson();
  try {
    const response = await apiFetch("/api/v1/session");
    if (!response.ok) {
      if (response.status === 404) {
        noteVisiting(false);
      }
      return null;
    }
    const session = (await response.json()) as Session;
    signInDays = session.sign_in_days ?? signInDays;
    daysListeners.forEach((listener) => listener());
    if (signedInPerson() !== before) {
      // Somebody signed in or out meanwhile, maybe in another tab, and this
      // answer can be from before that.
      return await readSession();
    }
    noteVisiting(session.state === "visiting");
    if (session.state === "signed_in") {
      enterWith(session.person);
    } else if (session.state === "visiting") {
      // Nothing about them is kept in this browser.
      noteAdmin(session.person.admin);
    }
    if (session.state === "signed_in" || session.state === "signed_out") {
      // Set up, so the token of 2.x opens nothing any more.
      safeRemoveItem(TOKEN_OF_2X_KEY);
    }
    return session;
  } catch {
    return null;
  }
}

/** Whether this server is a demo, which has nobody to sign in. */
export async function isDemo(): Promise<boolean> {
  try {
    const response = await apiFetch("/api/v1/session");
    if (!response.ok) {
      return response.status === 404;
    }
    return ((await response.json()) as Session).state === "visiting";
  } catch {
    return false;
  }
}

/** Trade the web token of 2.x for the code of a setup link. */
export async function tradeOldToken(
  token: string,
): Promise<{ code: string; refused?: undefined } | { refused: Refusal }> {
  const answer = await send("/api/v1/setup/old-token", { token });
  if (!(answer instanceof Response)) {
    return { refused: answer };
  }
  try {
    const { code } = (await answer.json()) as { code: string };
    return { code };
  } catch {
    return { refused: NOT_REACHED };
  }
}

/** The token this browser kept from 2.x. */
export const keptOldToken = () => safeGetItem(TOKEN_OF_2X_KEY);

export const forgetOldToken = () => safeRemoveItem(TOKEN_OF_2X_KEY);

export type SetupLink = "live" | "dead" | "demo" | "damaged" | "unreachable";

/** Whether the code of a setup link still opens the setup. */
export async function checkSetupCode(code: string): Promise<SetupLink> {
  const refused = await post("/api/v1/setup/check", { code });
  return refused === null ? "live" : whyNot(refused);
}

/** Why a one-time link opens nothing. */
function whyNot(refused: Refusal): Exclude<SetupLink, "live"> {
  switch (refused.code) {
    case "setup_link_dead":
    case "invite_link_dead":
    case "reset_link_dead":
    case "too_many_tries": // A link that works never waits.
      return "dead";
    case "people_files_damaged":
      return "damaged";
    case "demo_read_only":
    case "not_found":
      return "demo";
    default:
      return "unreachable";
  }
}

/** Whom an invite link is for, and who sent it. */
export type Invited = {
  sign_in_name: string;
  invited_by: string;
  /** An admin excused them from a code, if they choose a longer password. */
  code_optional?: boolean;
  /** The outside service they can choose in place of a password. */
  sign_in_service?: string;
};

/** Whom a reset link is for, and whether it asks for the code from their phone
 * before a new password. Without that they add a phone after it. */
export type GettingBackIn = {
  sign_in_name: string;
  authenticator_code_needed: boolean;
  /** As for an invite. Never while they have a code. */
  code_optional?: boolean;
};

export type CheckedLink<T> = T | Exclude<SetupLink, "live">;

/** What a link with this code is for. Asking does not use it up. */
async function checkLink<T>(
  url: string,
  code: string,
): Promise<CheckedLink<T>> {
  const answer = await send(url, { code });
  if (!(answer instanceof Response)) {
    return whyNot(answer);
  }
  try {
    return (await answer.json()) as T;
  } catch {
    return "unreachable";
  }
}

export const checkInvite = (code: string) =>
  checkLink<Invited>("/api/v1/invite/check", code);

export const checkReset = (code: string) =>
  checkLink<GettingBackIn>("/api/v1/reset/check", code);

/** Give the code from the phone on the page of a reset link. The proof this
 * brings goes with the new password. */
export async function proveForReset(
  code: string,
  digits: string,
): Promise<{ proof: string } | Refusal> {
  const answer = await send("/api/v1/reset/prove", {
    code,
    authenticator_code: digits,
  });
  if (!(answer instanceof Response)) {
    return answer;
  }
  try {
    return (await answer.json()) as { proof: string };
  } catch {
    return NOT_REACHED;
  }
}

export type Credentials = {
  name: string;
  password: string;
  keep: boolean;
  /** The six digits the authenticator app shows, once they are asked for. */
  digits?: string;
  /** The key given to that app, from someone who had none on file. */
  key?: string;
  /** Someone who may do without a code wants one. */
  withCode?: boolean;
};

const fields = ({
  name,
  password,
  keep,
  digits,
  key,
  withCode,
}: Credentials) => ({
  sign_in_name: name,
  password,
  keep_signed_in: keep,
  authenticator_code: digits,
  authenticator_key: key,
  with_a_code: withCode,
});

/** Without digits it finishes nothing: the server checks the name and the
 * password, and its refusal brings the key for the authenticator app. */
export function finishSetup(
  code: string,
  chosen: Credentials,
): Promise<SignInAnswer> {
  return enter("/api/v1/setup", { code, ...fields(chosen) });
}

/** The same for whoever holds an invite link. The name is the one an admin
 * chose, and the server refuses when it is another one by now. */
export function join(code: string, chosen: Credentials): Promise<SignInAnswer> {
  return enter("/api/v1/invite", { code, ...fields(chosen) });
}

/** The same for whoever holds a reset link, with the proof where that link asks
 * for one. */
export function finishReset(
  code: string,
  chosen: Credentials,
  proof?: string,
): Promise<SignInAnswer> {
  return enter("/api/v1/reset", { code, proof, ...fields(chosen) });
}

/** Without digits it signs nobody in: a right password is refused with what is
 * needed next. */
export function signIn(given: Credentials): Promise<SignInAnswer> {
  return enter("/api/v1/sign-in", fields(given));
}

/** The code from the phone, for someone whose sign-in at the outside service
 * is not enough alone. */
export const signInAfterService = (given: {
  digits: string;
  key?: string;
  keep: boolean;
}): Promise<SignInAnswer> =>
  enter("/api/v1/sign-in-service/code", {
    authenticator_code: given.digits,
    authenticator_key: given.key,
    keep_signed_in: given.keep,
  });

export async function signOut(): Promise<Refusal | null> {
  const refused = await post("/api/v1/sign-out", {});
  if (refused === null) {
    forgetSignedInAs();
    safeSetItem(SIGNED_OUT_KEY, "1");
    signedOut = safeGetItem(SIGNED_OUT_KEY) === null;
  }
  return refused;
}

/** Whether the reader signed out in this browser and nobody signed in since. */
export const signedOutHere = () =>
  signedOut || safeGetItem(SIGNED_OUT_KEY) !== null;

async function enter(url: string, body: object): Promise<SignInAnswer> {
  const answer = await send(url, body);
  if (!(answer instanceof Response)) {
    return { refused: answer };
  }
  try {
    const { person } = (await answer.json()) as { person: Person };
    enterWith(person);
    return { person };
  } catch {
    return { refused: NOT_REACHED };
  }
}

/** Send `body`. `null` when it was done. */
async function post(url: string, body: object): Promise<Refusal | null> {
  const answer = await send(url, body);
  return answer instanceof Response ? null : answer;
}

/** The seconds to wait, when the server slows the reader down. */
export const retryAfter = ({ headers }: Response) =>
  Number(headers.get("Retry-After")) || undefined;

/** Send `body`, for the answer when it was done. `timeoutMs`: for a change that
 * takes longer than most. */
export async function send(
  url: string,
  body: object,
  method: "POST" | "PUT" | "PATCH" | "DELETE" = "POST",
  timeoutMs?: number,
): Promise<Response | Refusal> {
  let response: Response;
  try {
    response = await apiFetch(url, {
      method,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      timeoutMs,
    });
  } catch {
    return NOT_REACHED;
  }
  if (response.ok) {
    return response;
  }
  try {
    const refused = (await response.json()) as {
      code?: unknown;
      error?: unknown;
      /** Where a Vault's own refusal has its words. */
      message?: unknown;
      field?: string;
      authenticator?: NewAuthenticator;
    };
    if (typeof refused.code === "string") {
      return {
        code: refused.code,
        message: String(refused.error ?? refused.message),
        field: refused.field,
        retryAfter: retryAfter(response),
        authenticator: refused.authenticator,
      };
    }
  } catch {
    // Not Hatchdoor's words.
  }
  // A demo has none of these routes, and says so with one of the two.
  return response.status === 404 || response.status === 405
    ? { ...NOT_REACHED, code: "not_found" }
    : NOT_REACHED;
}
