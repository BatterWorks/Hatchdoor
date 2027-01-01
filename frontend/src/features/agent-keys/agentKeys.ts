// Agent keys: what one can do, and what a person or an admin does to one. A
// person's own come with their page (`GET /api/v1/me`), everyone's with the
// people (`GET /api/v1/people`), where only an admin gets them.

import type { GrantLevel, VaultId } from "../../types";
import { changePeople, timeLeft } from "../people";
import { NOT_REACHED, onDay, type Refusal } from "../signing-in";
import { LEVELS } from "../vault-access";

/** The most a key lets its agent do, each including the one before it. */
export type KeyLevel = GrantLevel | "manage" | "admin";

export const KEY_LEVELS: Record<KeyLevel, string> = {
  ...LEVELS,
  manage: "Manage",
  admin: "Admin",
};

/** Which Vaults a key reaches, of those its person does. */
export type KeyVaults = "every" | { picked: VaultId[] };

export type AgentKey = {
  id: string;
  person_id: string;
  name: string;
  level: KeyLevel;
  /** Without a picked one that its person does not reach now. */
  vaults: KeyVaults;
  made_at: string;
  /** Who made it, when that was neither its person nor an agent of theirs. */
  made_by: string | null;
  ends_at: string | null;
  ended: boolean;
  last_used_at: string | null;
  /** The token this server had on 2.x, which its agents share. It can only be
   * cancelled, end sooner, do less or reach less. */
  from_2x?: boolean;
};

/** What a notice says of the key it is about. */
export type NoticedKey = Pick<AgentKey, "id" | "name" | "level" | "vaults"> & {
  /** Only for the token of 2.x: when it ends now. */
  ends_at?: string;
};

/** The two switches of the server over every key. */
export type AgentSwitches = { connect: boolean; change_notes: boolean };

/** Whose a key is, or will be. */
export type KeyOwner = { id: string; name: string; you: boolean };

export type KeyDraft = {
  name: string;
  level: KeyLevel;
  vaults: KeyVaults;
  ends_at: string | null;
};

/** A key just made, which the server shows this once. */
export type MadeKey = {
  id: string;
  name: string;
  key: string;
  address: string;
};

/** Without an answer nobody saw the key, which can be there all the same. */
const NO_ANSWER: Refusal = {
  ...NOT_REACHED,
  message:
    "No answer came back. The key can have been made all the same: if it is in the list, cancel it there and make a new one.",
};

/** "made on 4 November by nora", without a name when its person or an agent of theirs
 * made it. */
export const madeOn = (key: AgentKey) =>
  `made on ${onDay(key.made_at)}${key.made_by ? ` by ${key.made_by}` : ""}`;

/** Whether the server's switch lets the key do less than its own level. */
export const isHeld = (key: AgentKey, switches: AgentSwitches) =>
  switches.connect &&
  !switches.change_notes &&
  !key.ended &&
  key.level !== "read";

const WEEK = 7 * 24 * 60 * 60 * 1000;

/** "6 days", for a key in its last week, and for the token of 2.x from the
 * start: every agent that has it needs another key by then. */
export const endsIn = ({ ends_at, ended, from_2x }: AgentKey): string | null =>
  ends_at && !ended && (from_2x || Date.parse(ends_at) - Date.now() < WEEK)
    ? timeLeft(ends_at)
    : null;

const RANK: Record<KeyLevel, number> = {
  read: 1,
  read_write: 2,
  manage: 3,
  admin: 4,
};

/** The levels that are no more than `level`. */
export const isAtMost = (level: KeyLevel, most: KeyLevel) =>
  RANK[level] <= RANK[most];

/** The token of 2.x, while agents work with it. */
export const tokenFrom2x = (keys: AgentKey[]) =>
  keys.find(({ from_2x, ended }) => from_2x && !ended);

/** Whether `to` is more than `from`, which asks for the proof. */
export const givesMore = (
  from: Pick<KeyDraft, "level" | "vaults">,
  to: Pick<KeyDraft, "level" | "vaults">,
) => RANK[to.level] > RANK[from.level] || isWider(from.vaults, to.vaults);

function isWider(from: KeyVaults, to: KeyVaults): boolean {
  if (from === "every") {
    return false;
  }
  return to === "every" || to.picked.some((id) => !from.picked.includes(id));
}

export const areSameVaults = (one: KeyVaults, other: KeyVaults) =>
  one === "every" || other === "every"
    ? one === other
    : !isWider(one, other) && !isWider(other, one);

const keysOf = ({ id, you }: Pick<KeyOwner, "id" | "you">) =>
  you ? "me/agent-keys" : `people/${encodeURIComponent(id)}/agent-keys`;

const at = (key: AgentKey, you: boolean) =>
  `${keysOf({ id: key.person_id, you })}/${encodeURIComponent(key.id)}`;

const refusalOf = (answer: Response | Refusal) =>
  answer instanceof Response ? null : answer;

/** `proof`: the code from the reader's phone, while one is needed. */
export async function makeKey(
  owner: Pick<KeyOwner, "id" | "you">,
  draft: KeyDraft,
  proof?: string,
): Promise<MadeKey | Refusal> {
  const answer = await changePeople(keysOf(owner), { ...draft, proof }, "POST");
  if (!(answer instanceof Response)) {
    return answer === NOT_REACHED ? NO_ANSWER : answer;
  }
  try {
    const made = (await answer.json()) as {
      id: string;
      key: string;
      address: string | null;
    };
    return {
      id: made.id,
      name: draft.name,
      key: made.key,
      // With no public address set, the one this page was opened at.
      address: made.address ?? `${window.location.origin}/mcp`,
    };
  } catch {
    return NO_ANSWER;
  }
}

/** Change a key of the reader's own. What is left out stays. */
export const changeKey = async (
  key: AgentKey,
  changes: Partial<KeyDraft>,
  proof?: string,
) =>
  refusalOf(await changePeople(at(key, true), { ...changes, proof }, "PATCH"));

/** Cancel a key, or take one that has ended off the list. `you`: whether it is
 * the reader's own. */
export async function cancelKey(
  key: AgentKey,
  you: boolean,
): Promise<Refusal | null> {
  const refusal = refusalOf(await changePeople(at(key, you), {}, "DELETE"));
  // Gone meanwhile, which is what was asked for.
  return refusal?.code === "agent_key_not_found" ? null : refusal;
}
