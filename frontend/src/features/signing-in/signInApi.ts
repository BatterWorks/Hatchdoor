// Setting up, signing in and signing out (ADR-58). The sign-in itself is a
// cookie the page's scripts cannot read, so nothing here holds a credential.

import { apiFetch } from "../../api/api";

/** What the server says about whoever is asking. */
export type Session =
  | { state: "not_set_up" | "signed_out" | "damaged" }
  | { state: "signed_in"; person: Person };

export type Person = { sign_in_name: string; admin: boolean };

/** Why the server did not do what was asked. `field` names the field at
 * fault, when one is. `null` for a code means the answer was not Hatchdoor's:
 * it is away, or something in front of it answered. */
export type Refusal = { code: string | null; message: string; field?: string };

const NOT_REACHED: Refusal = {
  code: null,
  message: "Could not reach the Hatchdoor server. Try again in a moment.",
};

/** Who is signed in, or why nobody is. `null` when the server gave no such
 * answer: it is away, or it is a demo, which has no sign-in. */
export async function readSession(): Promise<Session | null> {
  try {
    const response = await apiFetch("/api/v1/session");
    return response.ok ? ((await response.json()) as Session) : null;
  } catch {
    return null;
  }
}

export type SetupLink = "live" | "dead" | "demo" | "damaged" | "unreachable";

/** Whether the code of a setup link still opens the setup. */
export async function checkSetupCode(code: string): Promise<SetupLink> {
  const refused = await post("/api/v1/setup/check", { code });
  if (refused === null) {
    return "live";
  }
  switch (refused.code) {
    case "setup_link_dead":
      return "dead";
    case "people_files_damaged":
      return "damaged";
    case "not_found":
      return "demo";
    default:
      return "unreachable";
  }
}

export type Credentials = {
  name: string;
  password: string;
  keep: boolean;
};

export function finishSetup(
  code: string,
  { name, password, keep }: Credentials,
): Promise<Refusal | null> {
  return post("/api/v1/setup", {
    code,
    sign_in_name: name,
    password,
    keep_signed_in: keep,
  });
}

export function signIn({
  name,
  password,
  keep,
}: Credentials): Promise<Refusal | null> {
  return post("/api/v1/sign-in", {
    sign_in_name: name,
    password,
    keep_signed_in: keep,
  });
}

export function signOut(): Promise<Refusal | null> {
  return post("/api/v1/sign-out", {});
}

/** Send `body`. `null` when it was done. */
async function post(url: string, body: object): Promise<Refusal | null> {
  let response: Response;
  try {
    response = await apiFetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch {
    return NOT_REACHED;
  }
  if (response.ok) {
    return null;
  }
  try {
    const refused = (await response.json()) as {
      code?: unknown;
      error?: unknown;
      field?: string;
    };
    if (typeof refused.code === "string") {
      return {
        code: refused.code,
        message: String(refused.error),
        field: refused.field,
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
