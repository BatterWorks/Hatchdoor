// The people of this instance (`GET /api/v1/people`) and what an admin does to
// them. The list in Settings and the page of each person show one copy of it,
// read again after every change.

import { useEffect, useSyncExternalStore } from "react";

import { apiFetch } from "../../api/api";
import {
  loadOwnPage,
  NOT_REACHED,
  readSession,
  say,
  send,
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
  /** For an admin only. */
  signs_in_with?: ("password" | "authenticator")[];
};

/** `answered` says whether the server was asked yet, whatever it said. */
type State = { people: ListedPerson[] | null; answered: boolean };

const UNKNOWN: State = { people: null, answered: false };
let state = UNKNOWN;
let reads = 0;
const listeners = new Set<() => void>();

function show(next: State): void {
  if (listeners.size > 0) {
    state = next;
    listeners.forEach((listener) => listener());
  }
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

/** Read the list again. A failure leaves what was on screen. */
export async function loadPeople(): Promise<void> {
  reads += 1;
  const read = reads;
  let people: ListedPerson[] | null = null;
  try {
    const response = await apiFetch("/api/v1/people");
    if (response.ok) {
      ({ people } = (await response.json()) as { people: ListedPerson[] });
    }
  } catch {
    // Away. The page shows what it has.
  }
  if (read === reads) {
    show({ people: people ?? state.people, answered: true });
  }
}

/** The people, read when this starts to look. */
export function usePeople(): State {
  const current = useSyncExternalStore(subscribe, () => state);
  useEffect(() => {
    void loadPeople();
  }, []);
  return current;
}

/** Send a change, and read again what it can have changed: the list, and the
 * proof the reader gave with it. */
async function change(
  url: string,
  body: object,
  method?: "POST" | "PUT",
): Promise<Response | Refusal> {
  const answer = await send(`/api/v1/people${url}`, body, method);
  await Promise.all([loadPeople(), loadOwnPage()]);
  const code = answer instanceof Response ? null : answer.code;
  if (code === "not_an_admin" || code === "person_not_found") {
    // The buttons or the whole page are gone, and the dialog went with them.
    say((answer as Refusal).message);
  }
  return answer;
}

const refusalOf = (answer: Response | Refusal) =>
  answer instanceof Response ? null : answer;

const at = ({ id }: ListedPerson, part: string) =>
  `/${encodeURIComponent(id)}/${part}`;

/** An invite link, which the server shows this once. */
export type InviteLink = { id: string; name: string; url: string };

async function linkIn(
  answer: Response | Refusal,
  known?: ListedPerson,
): Promise<InviteLink | Refusal> {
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
      id: known?.id ?? made.id ?? "",
      name: known?.sign_in_name ?? made.sign_in_name ?? "",
      // With no public address set, the one this page was opened at.
      url: made.link ?? `${window.location.origin}/invite#${made.code}`,
    };
  } catch {
    return NOT_REACHED;
  }
}

export const addPerson = async (name: string) =>
  linkIn(await change("", { sign_in_name: name }));

export const inviteAgain = async (person: ListedPerson) =>
  linkIn(await change(at(person, "invite"), {}), person);

export async function renamePerson(
  person: ListedPerson,
  name: string,
): Promise<Refusal | null> {
  const refusal = refusalOf(
    await change(at(person, "sign-in-name"), { sign_in_name: name }, "PUT"),
  );
  if (!refusal && person.you) {
    // The sign-in page greets them by the new one.
    await readSession();
  }
  return refusal;
}

/** `proof`: the code from the admin's phone, while one is needed. */
export const setAdmin = async (
  person: ListedPerson,
  admin: boolean,
  proof?: string,
) => refusalOf(await change(at(person, "admin"), { admin, proof }, "PUT"));

export const removePerson = async (person: ListedPerson, proof?: string) =>
  refusalOf(await change(at(person, "remove"), { proof }));
