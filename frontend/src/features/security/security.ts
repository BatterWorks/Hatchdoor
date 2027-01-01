// What an admin should look at (`GET /api/v1/security`), and the mark on the
// Settings button that says there is something new. Every place shows one copy.

import { useEffect, useSyncExternalStore } from "react";

import { apiFetch } from "../../api/api";
import { isHiddenInDemo, isVisitor, type OnADemo } from "../../lib/visiting";
import { loadPeople } from "../people";
import { saveProved } from "../settings";
import {
  loadOwnPage,
  send,
  useAmAdmin,
  type HomeFolders,
  type Refusal,
  type PublicTime,
} from "../signing-in";

/** The address of the page. */
export const SECURITY = "/settings?page=security";

export type SecurityEvent = {
  at: string;
  what:
    | "guessing"
    | "admin_made"
    | "admin_key_made"
    | "second_step_lifted"
    | "way_in_reset"
    | "code_removed"
    | "account_removed"
    | "service_connected"
    | "service_changed"
    | "service_disconnected";
  /** Who did it. Left out for the server itself, and for guesses. */
  by?: string;
  person?: string;
  key?: string;
  /** The outside sign-in service it is about. */
  service?: string;
  tries?: number;
  /** Since this admin last had the page open. */
  is_new: boolean;
};

export type TriedName = {
  person_id: string;
  sign_in_name: string;
  has_code: boolean;
  tries: number;
  /** Of those, since yesterday. */
  lately: number;
};

/** The wrong guesses of the last 30 days. */
export type WrongTries = {
  passwords: number;
  codes: number;
  agent_keys: number;
  links: number;
  made_to_wait: number;
  plain_http: number;
  names: TriedName[];
  nobody: number;
  nobody_lately: number;
};

/** How this browser's own request got to the server. */
export type SeenArrival = OnADemo & {
  address: string | null;
  at_home: boolean;
  https: boolean;
  /** The program in front of Hatchdoor that passed it on. A public demo
   * leaves it out. */
  proxy?: string | null;
  proxy_is_named: boolean;
  /** What a program nobody named says the address is. */
  claimed_address?: string | null;
};

type Setting = OnADemo & {
  key: string;
  value?: string | null;
  locked: "environment" | "never" | "demo" | null;
};

/** The outside sign-in service, without its secret. */
export type ConnectedService = OnADemo & {
  name: string;
  /** A public demo leaves it out. */
  address?: string;
  client_id: string;
  strong_words: string[];
  /** People skip Hatchdoor's sign-in page and go straight there. */
  direct: boolean;
  /** By the environment, which wins over this page. */
  set_on_server: boolean;
  /** How many people connected their account. */
  people: number;
  /** The names of those who have no password. */
  only_way_in: string[];
};

export type SecurityReport = {
  as_of: string;
  events: SecurityEvent[];
  wrong_tries: WrongTries;
  /** This many tries in a day are nobody's mistake. */
  guessing_from: number;
  without_a_code: string[];
  agent_keys: number;
  /** The token agents share since 2.x, until it ends. */
  token_from_2x?: { ends_at: string; yours: boolean };
  home_folders: HomeFolders;
  service: ConnectedService | null;
  an_admin_has_a_password: boolean;
  /** The words for a strong sign-in that a new service begins with. */
  shipped_strong_words: string[];
  arrival: SeenArrival;
  settings: Setting[];
  /** `HATCHDOOR_PUBLIC_URL`. */
  public_url?: string;
  /** Whether this server is a public demo, and whom visitors look around as
   * while it is one. */
  public_demo: {
    on: boolean;
    person: string | null;
    /** The last time it was one, until the reader opened the page about it. */
    look_at?: PublicTime;
  };
};

export const SECOND_STEP = "HATCHDOOR_SECOND_STEP";
export const SIGN_IN_DAYS = "HATCHDOOR_SIGN_IN_DAYS";
export const TRUSTED_PROXY = "HATCHDOOR_TRUSTED_PROXY";
export const HTTPS_ONLY = "HATCHDOOR_HTTPS_ONLY";

export const valueOf = ({ settings }: SecurityReport, key: string): string =>
  settings.find((setting) => setting.key === key)?.value ?? "";
export const isOn = (report: SecurityReport, key: string) =>
  valueOf(report, key) === "true";
/** Whether it has a value that a public demo keeps from its visitors. */
export const isHiddenValue = ({ settings }: SecurityReport, key: string) =>
  isHiddenInDemo(
    settings.find((setting) => setting.key === key),
    "value",
  );
/** Whether a program in front of Hatchdoor passed this browser's request on,
 * which a visitor to a demo is told without its address. */
export const cameThroughProxy = (arrival: SeenArrival) =>
  Boolean(arrival.proxy) || isHiddenInDemo(arrival, "proxy");
/** Set in the environment, which wins over this page. */
export const isLocked = ({ settings }: SecurityReport, key: string) =>
  Boolean(settings.find((setting) => setting.key === key)?.locked);

/** `answered` says whether the server was asked yet, whatever it said. */
type State = { report: SecurityReport | null; answered: boolean };

const UNKNOWN: State = { report: null, answered: false };
let state = UNKNOWN;
let reads = 0;
/** What was new at some point of this visit. It stays marked until the reader
 * leaves, although the server has heard by then that they saw it. */
let newThisVisit = new Set<string>();
const listeners = new Set<() => void>();

const show = (next: State) => {
  if (listeners.size > 0) {
    state = next;
    listeners.forEach((listener) => listener());
  }
};

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      // The next one to look may be somebody else.
      reads += 1;
      state = UNKNOWN;
      newThisVisit = new Set();
    }
  };
}

/** What tells one event from another. */
export const idOf = ({ at, what, person, key, service }: SecurityEvent) =>
  [at, what, person, key, service].join("|");

/** Read the page again, and tell the server that it was seen. A failure leaves
 * what was on screen. */
export async function loadSecurity(): Promise<SecurityReport | null> {
  reads += 1;
  const read = reads;
  let report: SecurityReport | null = null;
  try {
    const response = await apiFetch("/api/v1/security");
    report = response.ok ? ((await response.json()) as SecurityReport) : null;
  } catch {
    // Away. The page shows what it has.
  }
  if (read !== reads) {
    return report;
  }
  if (!report) {
    show({ ...state, answered: true });
    return null;
  }
  const hadNews = report.events.some((event) => event.is_new);
  for (const event of report.events.filter(({ is_new }) => is_new)) {
    newThisVisit.add(idOf(event));
  }
  const events = report.events.map((event) => ({
    ...event,
    is_new: newThisVisit.has(idOf(event)),
  }));
  show({ report: { ...report, events }, answered: true });
  if (hadNews && !isVisitor()) {
    const seen = await send("/api/v1/security/seen", { as_of: report.as_of });
    if (seen instanceof Response) {
      await lookForNews();
    }
  }
  return report;
}

/** The reader read on the page about the public demo when this server last was
 * one, so the checklist has no more to say of it. Sent whatever the report here
 * says: a page that was open through the restart holds an older one. */
export async function sawPublicDemo(): Promise<void> {
  const seen = await send("/api/v1/security/demo/seen", {});
  if (seen instanceof Response) {
    await Promise.all([loadSecurity(), lookForNews()]);
  }
}

/** The page, read when this starts to look. */
export function useSecurity(): State {
  const current = useSyncExternalStore(subscribe, () => state);
  useEffect(() => {
    void loadSecurity();
  }, []);
  return current;
}

// The mark.

let hasNews = false;
const newsListeners = new Set<() => void>();

const setNews = (news: boolean) => {
  if (news !== hasNews) {
    hasNews = news;
    newsListeners.forEach((listener) => listener());
  }
};

async function lookForNews(): Promise<void> {
  try {
    const response = await apiFetch("/api/v1/security/news");
    if (response.ok) {
      const { news } = (await response.json()) as { news?: boolean };
      setNews(news === true);
    } else if (response.status === 403) {
      setNews(false);
    }
  } catch {
    // Away. The mark stays as it is.
  }
}

const lookAgain = () => {
  if (document.visibilityState !== "hidden") {
    void lookForNews();
  }
};

function subscribeToNews(listener: () => void): () => void {
  if (newsListeners.size === 0) {
    void lookForNews();
    window.addEventListener("focus", lookAgain);
    document.addEventListener("visibilitychange", lookAgain);
  }
  newsListeners.add(listener);
  return () => {
    newsListeners.delete(listener);
    if (newsListeners.size === 0) {
      window.removeEventListener("focus", lookAgain);
      document.removeEventListener("visibilitychange", lookAgain);
      hasNews = false;
    }
  };
}

const subscribeToNothing = () => () => {};

/** Whether something happened that this admin has not seen on the Security page
 * yet. Never for anyone else. Looked up when the app opens, and each time the
 * reader comes back to it. */
export function useSecurityNews(): boolean {
  const amAdmin = useAmAdmin() === true;
  return useSyncExternalStore(
    amAdmin ? subscribeToNews : subscribeToNothing,
    () => amAdmin && hasNews,
  );
}

// Changes.

/** Save settings of the page, and read again what that can have changed. */
export async function saveSecurity(
  updates: Record<string, string>,
  proof?: string,
): Promise<{ report: SecurityReport | null } | { refused: Refusal }> {
  const answer = await saveProved(updates, proof);
  // Refused or not, it can have taken the proof.
  const [report] = await Promise.all([loadSecurity(), loadOwnPage()]);
  return "refused" in answer ? answer : { report };
}

/** What an admin fills in about a service. */
export type GivenService = {
  name: string;
  address: string;
  client_id: string;
  client_secret: string;
  strong_words: string[];
};

const SERVICE = "/api/v1/security/sign-in-service";

/** The page as it is after a change, or why there was none. */
type Answer = {
  report?: SecurityReport | null;
  refused?: Refusal;
};

/** Connect an outside sign-in service. */
export async function connectService(
  given: GivenService & { proof?: string },
): Promise<Answer> {
  // The server asks the service in between.
  const answer = await send(SERVICE, given, "POST", 30_000);
  const [report] = await Promise.all([loadSecurity(), loadOwnPage()]);
  return answer instanceof Response ? { report } : { refused: answer };
}

/** Change it. An empty secret keeps the one it has, at the same address.
 * `current_address` is of the one on screen, which another admin can have moved
 * since. `sign_out` ends the sign-ins made through it, but for this one, when it
 * moves to another address. */
export async function changeService(
  given: GivenService & {
    current_address: string;
    sign_out?: boolean;
    proof?: string;
  },
): Promise<Answer> {
  const answer = await send(SERVICE, given, "PUT", 30_000);
  const [report] = await Promise.all([loadSecurity(), loadOwnPage()]);
  return answer instanceof Response ? { report } : { refused: answer };
}

/** Go without the one at `address`. `signOut` is as `sign_out` above. */
export async function disconnectService(
  address: string,
  signOut: boolean,
  proof?: string,
): Promise<Refusal | null> {
  const answer = await send(`${SERVICE}/disconnect`, {
    current_address: address,
    sign_out: signOut,
    proof,
  });
  await Promise.all([loadSecurity(), loadOwnPage()]);
  return answer instanceof Response ? null : answer;
}

/** Send people straight to the service, or show them the sign-in page first. */
export async function goStraight(
  direct: boolean,
  proof?: string,
): Promise<Refusal | null> {
  const answer = await send(`${SERVICE}/direct`, { direct, proof });
  await Promise.all([loadSecurity(), loadOwnPage()]);
  return answer instanceof Response ? null : answer;
}

/** End every sign-in on this server but this one. */
export async function signEveryoneOut(proof?: string): Promise<Refusal | null> {
  const answer = await send("/api/v1/security/sign-everyone-out", { proof });
  await Promise.all([loadSecurity(), loadOwnPage(), loadPeople()]);
  return answer instanceof Response ? null : answer;
}
