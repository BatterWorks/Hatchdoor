// The people and the groups of this instance (`GET /api/v1/people`) and what an
// admin does to them. The lists in Settings, the page of each and the table of
// who can open what show one copy of it, read again after every change.

import { useEffect, useSyncExternalStore } from "react";

import { apiFetch } from "../../api/api";
import type { AgentKey } from "../agent-keys";
import {
  getVaultCollectionSnapshot,
  refreshVaultCollection,
  subscribeVaultCollection,
} from "../../vaults";
import {
  loadOwnPage,
  NOT_REACHED,
  readSession,
  say,
  send,
  type OwnTie,
  type Refusal,
} from "../signing-in";

export type ListedPerson = {
  /** Outlives a rename. */
  id: string;
  sign_in_name: string;
  admin: boolean;
  /** Whether it is whoever asked. */
  you: boolean;
  /** The link they have not joined with yet. */
  invite?: { ends_at: string; ran_out: boolean };
  /** The reset link they have not used yet, for an admin only. */
  reset_link?: { ends_at: string; made_on_server: boolean };
  /** For an admin only. */
  signs_in_with?: ("password" | "authenticator")[];
  /** Their account at an outside sign-in service. For an admin only. */
  tie?: OwnTie;
  /** An admin excused them from a code. For an admin only. */
  code_optional?: boolean;
  /** For an admin only. */
  agent_keys?: AgentKey[];
  /** Visitors look around as them while this server is a public demo, and
   * where that is set. For an admin only. */
  demo_person?: "here" | "on_server";
};

export type ListedGroup = {
  /** Outlives a rename. */
  id: string;
  name: string;
  /** The IDs of the people in it. */
  people: string[];
};

type Listed = { people: ListedPerson[]; groups: ListedGroup[] };

/** `answered` says whether the server was asked yet, whatever it said. */
type State = {
  people: ListedPerson[] | null;
  groups: ListedGroup[];
  answered: boolean;
};

const UNKNOWN: State = { people: null, groups: [], answered: false };
let state = UNKNOWN;
let reads = 0;
/** The read whose answer is on screen. An older one that comes in later says
 * nothing new. */
let shown = 0;
const listeners = new Set<() => void>();

function show(next: State): void {
  if (listeners.size > 0) {
    state = next;
    listeners.forEach((listener) => listener());
  }
}

/** Read again when the Vaults moved: somebody else's change to a person or a
 * group moves both. One watch for everyone who looks. */
function watchVaults(): () => void {
  let before = getVaultCollectionSnapshot();
  return subscribeVaultCollection(() => {
    const now = getVaultCollectionSnapshot();
    const isMoved =
      now.revision !== before.revision ||
      now.allVaults !== before.allVaults ||
      now.unreadableVaults !== before.unreadableVaults;
    // The first list says nothing about what was read beside it.
    if (isMoved && before.readState !== "loading") {
      void loadPeople();
    }
    before = now;
  });
}

let stopWatching = () => {};

function subscribe(listener: () => void): () => void {
  if (listeners.size === 0) {
    stopWatching = watchVaults();
  }
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      // The next one to look may be somebody else.
      stopWatching();
      reads += 1;
      shown = reads;
      state = UNKNOWN;
    }
  };
}

/** Read the list again. A failure leaves what was on screen. */
export async function loadPeople(): Promise<void> {
  reads += 1;
  const read = reads;
  let listed: Listed | null = null;
  try {
    const response = await apiFetch("/api/v1/people");
    if (response.ok) {
      listed = (await response.json()) as Listed;
    }
  } catch {
    // Away. The page shows what it has.
  }
  if (read > shown) {
    if (listed) {
      shown = read;
    }
    show({
      people: listed?.people ?? state.people,
      groups: listed?.groups ?? state.groups,
      answered: true,
    });
  }
}

/** The people and the groups, read when this starts to look, and again when
 * the Vaults moved. */
export function usePeople(): State {
  const current = useSyncExternalStore(subscribe, () => state);
  useEffect(() => {
    void loadPeople();
  }, []);
  return current;
}

/** The people in a group, in the order of the list. */
export const membersOf = (group: ListedGroup, people: ListedPerson[]) =>
  people.filter(({ id }) => group.people.includes(id));

/** Whether somebody is in a group by what was read last, where anything was. */
export const isInNow = (group: ListedGroup, person: ListedPerson) =>
  state.groups.find(({ id }) => id === group.id)?.people.includes(person.id);

/** Send a change, and read again what it can have changed: the list, and the
 * proof the reader gave with it. */
export async function change(
  url: string,
  body: object,
  method?: "POST" | "PUT" | "PATCH" | "DELETE",
): Promise<Response | Refusal> {
  const answer = await send(`/api/v1/${url}`, body, method);
  await Promise.all([loadPeople(), loadOwnPage()]);
  const code = answer instanceof Response ? null : answer.code;
  if (
    code === "not_an_admin" ||
    code === "person_not_found" ||
    code === "group_not_found"
  ) {
    // The buttons or the whole page are gone, and the dialog went with them.
    say((answer as Refusal).message);
  }
  return answer;
}

export const hasPassword = ({ signs_in_with: ways }: ListedPerson) =>
  ways?.includes("password") ?? false;

export const hasCode = ({ signs_in_with: ways }: ListedPerson) =>
  ways?.includes("authenticator") ?? false;

const refusalOf = (answer: Response | Refusal) =>
  answer instanceof Response ? null : answer;

const at = ({ id }: ListedPerson, part: string) =>
  `people/${encodeURIComponent(id)}/${part}`;

/** An invite link or a reset link, which the server shows this once. */
export type OneTimeLink = {
  opens: "invite" | "reset";
  id: string;
  name: string;
  url: string;
  /** Whether a reset link asks for the code from their phone. */
  asksForCode: boolean;
};

async function linkIn(
  opens: OneTimeLink["opens"],
  answer: Response | Refusal,
  known?: ListedPerson,
): Promise<OneTimeLink | Refusal> {
  if (!(answer instanceof Response)) {
    return answer;
  }
  try {
    const made = (await answer.json()) as {
      id?: string;
      sign_in_name?: string;
      code: string;
      link: string | null;
    };
    return {
      opens,
      id: known?.id ?? made.id ?? "",
      name: known?.sign_in_name ?? made.sign_in_name ?? "",
      // With no public address set, the one this page was opened at.
      url: made.link ?? `${window.location.origin}/${opens}#${made.code}`,
      asksForCode: known ? hasCode(known) : false,
    };
  } catch {
    return NOT_REACHED;
  }
}

/** `groupIds`: the groups they are in from the start. */
export const addPerson = async (name: string, groupIds: string[]) =>
  linkIn(
    "invite",
    await change("people", { sign_in_name: name, group_ids: groupIds }),
  );

export const inviteAgain = async (person: ListedPerson) =>
  linkIn("invite", await change(at(person, "invite"), {}), person);

/** `proof` is as in `setAdmin`. */
export const makeResetLink = async (person: ListedPerson, proof?: string) =>
  linkIn("reset", await change(at(person, "reset-link"), { proof }), person);

export const cancelResetLink = async (person: ListedPerson) =>
  refusalOf(await change(at(person, "reset-link/cancel"), {}));

/** Take the authenticator app they lost off file. */
export const removeCode = async (person: ListedPerson, proof?: string) =>
  refusalOf(await change(at(person, "authenticator/remove"), { proof }));

/** Take their account at the outside sign-in service off file. */
export const removeTie = async (person: ListedPerson, proof?: string) =>
  refusalOf(await change(at(person, "sign-in-service/remove"), { proof }));

/** End every sign-in of theirs. */
export const signOutPerson = async (person: ListedPerson, proof?: string) =>
  refusalOf(await change(at(person, "sign-ins/end"), { proof }));

export async function renamePerson(
  person: ListedPerson,
  name: string,
): Promise<Refusal | null> {
  const refusal = refusalOf(
    await change(at(person, "sign-in-name"), { sign_in_name: name }, "PUT"),
  );
  if (!refusal) {
    // The lists of who can open what name them. The sign-in page greets
    // whoever renames themselves by the new one.
    await Promise.all([
      refreshVaultCollection(),
      person.you ? readSession() : null,
    ]);
  }
  return refusal;
}

/** `proof`: the code from the admin's phone, while one is needed. */
export const setAdmin = async (
  person: ListedPerson,
  admin: boolean,
  proof?: string,
) => {
  const refusal = refusalOf(
    await change(at(person, "admin"), { admin, proof }, "PUT"),
  );
  if (!refusal && person.you) {
    // The app offers them less from now on, and lists fewer Vaults.
    await Promise.all([readSession(), refreshVaultCollection()]);
  }
  return refusal;
};

export const removePerson = async (person: ListedPerson, proof?: string) =>
  refusalOf(await change(at(person, "remove"), { proof }));

/** Send a change to the groups, which can move who reaches which Vault. */
async function changeGroups(
  url: string,
  body: object,
  method: "POST" | "PUT" | "DELETE",
): Promise<Response | Refusal> {
  const answer = await change(url, body, method);
  await refreshVaultCollection();
  return answer;
}

const inGroup = ({ id }: ListedGroup, part = "") =>
  `groups/${encodeURIComponent(id)}${part}`;

/** The new group's ID, or why there is none. */
export async function addGroup(
  name: string,
  personIds: string[],
): Promise<{ id: string } | Refusal> {
  const answer = await changeGroups(
    "groups",
    { name, person_ids: personIds },
    "POST",
  );
  if (!(answer instanceof Response)) {
    return answer;
  }
  try {
    return (await answer.json()) as { id: string };
  } catch {
    return NOT_REACHED;
  }
}

export const renameGroup = async (group: ListedGroup, name: string) =>
  refusalOf(await changeGroups(inGroup(group, "/name"), { name }, "PUT"));

export const removeGroup = async (group: ListedGroup) =>
  refusalOf(await changeGroups(inGroup(group), {}, "DELETE"));

const placeOf = (group: ListedGroup, person: ListedPerson) =>
  inGroup(group, `/people/${encodeURIComponent(person.id)}`);

export const putInGroup = async (group: ListedGroup, person: ListedPerson) =>
  refusalOf(await changeGroups(placeOf(group, person), {}, "PUT"));

export const takeOutOfGroup = async (
  group: ListedGroup,
  person: ListedPerson,
) => refusalOf(await changeGroups(placeOf(group, person), {}, "DELETE"));
