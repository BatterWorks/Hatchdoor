// A person's own page (`GET /api/v1/me`): how they sign in, where, and what
// they still have to be told. The page in Settings and the dialog at the next
// visit show one copy of it, read again after every change.

import { useEffect, useSyncExternalStore, type ReactNode } from "react";

import { apiFetch } from "../../api/api";
import { isVisitor, type OnADemo } from "../../lib/visiting";
import type { AgentKey, AgentSwitches, NoticedKey } from "../agent-keys";
import {
  NOT_REACHED,
  send,
  type NewAuthenticator,
  type Refusal,
} from "./signInApi";
import type { PublicTime } from "./publicTime";

/** A device as its person can recognise it. */
export type Device = OnADemo & {
  /** "Firefox on Linux", or `null` when it did not say. */
  device: string | null;
  /** A public demo leaves it out. */
  address?: string | null;
  /** `proxy`: the address is that of a proxy, which hides where the device
   * is. */
  place: "home" | "outside" | "proxy" | null;
};

export type OwnSignIn = Device & {
  id: string;
  this_device: boolean;
  way_in: "password" | "service";
  signed_in_at: string;
  last_used_at: string;
  /** "Keep me signed in on this device". */
  kept: boolean;
  ends_at: string | null;
};

export type Notice = Device & {
  id: string;
  /** The same for two notices about one device. */
  device_id: string;
  what:
    | "new_device"
    | "password_changed"
    | "password_added"
    | "password_removed"
    | "authenticator_added"
    | "authenticator_replaced"
    | "authenticator_removed"
    | "code_given_up"
    | "password_reset"
    | "password_reset_from_server"
    | "key_made"
    | "key_changed"
    | "key_cancelled"
    | "key_from_2x"
    | "tie_made"
    | "tie_removed"
    | "public_demo";
  at: string;
  /** The admin behind it, where one was. */
  by: string | null;
  /** The reader's own agent that did it, by the name of its key. `by` is then
   * the reader. */
  by_agent?: string;
  /** The key as it was then, for a notice about one. */
  key?: NoticedKey;
  /** The outside sign-in service it is about. */
  service?: string;
  /** When this server was a public demo, which only admins are told. */
  public_demo?: PublicTime;
};

/** The reader's account at an outside sign-in service. */
export type OwnTie = {
  service: string;
  /** Its name there, unless the service hides it. */
  account?: string;
  /** That service is not connected to this server any more. */
  waiting: boolean;
};

/** Whether people can have Vaults of their own on this server (ADR-60). */
export type HomeFolders = OnADemo & {
  ready: boolean;
  /** For an admin: the lines the setup file needs. */
  to_add?: { volume: string; variable?: string };
  /** For an admin: the Vaults that are where the home folders go. */
  in_the_way?: { vault_id: string; name: string }[];
};

export type OwnPage = {
  sign_in_name: string;
  admin: boolean;
  other_admins: string[];
  home_folders: HomeFolders;
  password: { changed_at: string | null } | null;
  /** Without one their password is the proof before a change, or a fresh sign-in
   * at the outside service. */
  authenticator: { added_at: string | null } | null;
  /** Whether they have to have one. */
  code_needed: boolean;
  tie: OwnTie | null;
  /** The name of the outside service that is connected here. */
  sign_in_service: string | null;
  /** Until when no change asks for proof on this device. */
  proved_until: string | null;
  sign_ins: OwnSignIn[];
  agent_keys: AgentKey[];
  /** What the server lets every key do at most. */
  agents: AgentSwitches;
  notices: Notice[];
};

/** `answered` says whether the server was asked yet, whatever it said. */
type State = {
  page: OwnPage | null;
  answered: boolean;
  /** What the last change did, until it is closed. */
  said: ReactNode;
  /** What takes that change back, where something can. */
  undo: Undo | null;
};

export type Undo = () => Promise<Refusal | null>;

const UNKNOWN: State = { page: null, answered: false, said: null, undo: null };
let state = UNKNOWN;
let reads = 0;
/** How far this device's clock is ahead of the server's, in milliseconds. */
let ahead = 0;
const listeners = new Set<() => void>();

function show(next: Partial<State>): void {
  if (listeners.size === 0) {
    return;
  }
  state = { ...state, ...next };
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      // The next one to look may be somebody else.
      reads += 1;
      state = UNKNOWN;
    }
  };
}

/** What stays at the top of the page after a change. */
export const say = (said: ReactNode, undo: Undo | null = null) =>
  show({ said, undo });

/** Take back the change the page tells of. What was said since then stays. */
export async function takeBack(): Promise<void> {
  const { undo } = state;
  const refusal = undo && (await undo());
  if (refusal || state.undo === undo) {
    say(refusal?.message ?? null);
  }
}

/** Read it again. A failure leaves what was on screen. */
export async function loadOwnPage(): Promise<OwnPage | null> {
  reads += 1;
  const read = reads;
  let page: OwnPage | null = null;
  try {
    const response = await apiFetch("/api/v1/me");
    const there = Date.parse(response.headers.get("Date") ?? "");
    ahead = Number.isNaN(there) ? 0 : Date.now() - there;
    page = response.ok ? ((await response.json()) as OwnPage) : null;
  } catch {
    // Away. The caller shows what it has.
  }
  if (read === reads) {
    show({ page: page ?? state.page, answered: true });
  }
  return page;
}

/** The page as last read, for one that asks for it itself. */
export const useOwnPageAsRead = (): State =>
  useSyncExternalStore(subscribe, () => state);

/** The page, read when this starts to look. */
export function useOwnPage(): State {
  const current = useOwnPageAsRead();
  useEffect(() => {
    void loadOwnPage();
  }, []);
  return current;
}

/** Whether a change needs no proof now, as far as can be told here. The server
 * asks when it disagrees. A demo asks for none. */
export const proofStands = ({ proved_until }: OwnPage) =>
  isVisitor() ||
  (proved_until !== null && Date.now() - ahead < Date.parse(proved_until));

/** The outside service the reader can sign in at today, by name. */
export const workingTie = ({ tie }: OwnPage): string | null =>
  tie && !tie.waiting ? tie.service : null;

/** Whether an admin excused them from the code they have. The password then
 * stands alone, so there has to be one. */
export const mayStopCodes = (page: OwnPage) =>
  page.authenticator !== null && page.password !== null && !page.code_needed;

/** Send a change. Refused or not, it can have taken the proof, so the page is
 * read again before the answer is given. `null` when it was done. */
async function change(
  url: string,
  body: object,
  method?: "POST" | "PUT",
): Promise<Refusal | null> {
  const answer = await send(`/api/v1/me/${url}`, body, method);
  await loadOwnPage();
  return answer instanceof Response ? null : answer;
}

/** `proof`: the code from the person's phone, or the password of someone
 * without one, while it is needed. */
export const prove = (proof: string) => change("proof", { proof });

export const changePassword = (given: {
  current: string;
  fresh: string;
  signOutOthers: boolean;
  proof?: string;
}) =>
  change(
    "password",
    {
      current_password: given.current,
      new_password: given.fresh,
      sign_out_others: given.signOutOthers,
      proof: given.proof,
    },
    "PUT",
  );

/** For someone who has none yet. */
export const addPassword = (fresh: string, proof?: string) =>
  change("password", { new_password: fresh, proof });

export const removePassword = (proof?: string) =>
  change("password/remove", { proof });

export const replaceAuthenticator = (given: {
  key: string;
  digits: string;
  signOutOthers: boolean;
}) =>
  change(
    "authenticator",
    {
      authenticator_key: given.key,
      authenticator_code: given.digits,
      sign_out_others: given.signOutOthers,
    },
    "PUT",
  );

export const giveUpCode = (given: {
  fresh: string;
  signOutOthers: boolean;
  proof?: string;
}) =>
  change("authenticator/remove", {
    new_password: given.fresh,
    sign_out_others: given.signOutOthers,
    proof: given.proof,
  });

/** Take the reader's account at the outside sign-in service off file. */
export const untie = (proof?: string) =>
  change("sign-in-service/remove", { proof });

export const endSignIn = (id: string, proof?: string) =>
  change("sign-ins/end", { id, proof });

export const endOtherSignIns = (proof?: string) =>
  change("sign-ins/end-others", { proof });

const SETTLED_AT_ONCE = 200;

/** The person has read these, so no device shows them again. `mine` when they
 * say that it was them, which makes a new device one of theirs. */
export async function settleNotices(
  notices: Notice[],
  mine: boolean,
): Promise<Refusal | null> {
  // The server takes about 450 at once, and an agent can have made more keys.
  const ids = notices.map(({ id }) => id);
  for (let from = 0; from < ids.length; from += SETTLED_AT_ONCE) {
    const some = ids.slice(from, from + SETTLED_AT_ONCE);
    const refusal = await change("notices/settle", { ids: some, mine });
    if (refusal) {
      return refusal;
    }
  }
  return null;
}

/** A key for the app on a new phone. */
export async function offerAuthenticator(): Promise<
  NewAuthenticator | Refusal
> {
  const answer = await send("/api/v1/me/authenticator/new-key", {});
  if (!(answer instanceof Response)) {
    return answer;
  }
  try {
    return (await answer.json()) as NewAuthenticator;
  } catch {
    return NOT_REACHED;
  }
}
