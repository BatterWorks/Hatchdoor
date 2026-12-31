// Who reaches a Vault by which route, read off its access list. The server
// decides (`Records::reach` in `src/people/vault_access.rs`). This says the
// same of a list the reader has on screen, and of one a change would leave.

import type {
  AccessPerson,
  Grant,
  GrantLevel,
  GroupGrant,
  PersonGrant,
  VaultAccess,
} from "../../types";

export type Level = NonNullable<VaultAccess["level"]>;

/** Whom a Vault is shared with. */
export type Holder = { person_id: string } | { group_id: string };

/** Whom a Vault is shared with, with what a grant says of them. */
export type Grantee = Omit<PersonGrant, "level"> | Omit<GroupGrant, "level">;

export const isGroup = (grant: Grant): grant is GroupGrant =>
  "group_id" in grant;

export const nameOf = (grant: Grant) =>
  isGroup(grant) ? grant.name : grant.sign_in_name;

export const keyOf = (holder: Holder) =>
  "group_id" in holder
    ? `group:${holder.group_id}`
    : `person:${holder.person_id}`;

const RANK: Record<Level, number> = { read: 1, read_write: 2, owner: 3 };

/** Whether `one` is more than `other`, where no level is the least. */
export const outranks = (one?: Level, other?: Level) =>
  (one ? RANK[one] : 0) > (other ? RANK[other] : 0);

export const grantOf = ({ shared_with }: VaultAccess, holder: Holder) =>
  shared_with.find((grant) => keyOf(grant) === keyOf(holder));

/** The grant of the group that gives somebody the most. */
export function throughGroup(
  { shared_with }: VaultAccess,
  personId: string,
): GroupGrant | undefined {
  let best: GroupGrant | undefined;
  for (const grant of shared_with) {
    if (
      isGroup(grant) &&
      grant.people.some((person) => person.person_id === personId) &&
      outranks(grant.level, best?.level)
    ) {
      best = grant;
    }
  }
  return best;
}

/** The group that gives somebody the level they have, where their own grant
 * does not give more. */
export function groupBehind(
  access: VaultAccess,
  personId: string,
): GroupGrant | undefined {
  const group = throughGroup(access, personId);
  const own = grantOf(access, { person_id: personId });
  return outranks(own?.level, group?.level) ? undefined : group;
}

/** What somebody can do with the Vault: the highest of their routes. */
export function levelOf(
  access: VaultAccess,
  personId: string,
): Level | undefined {
  if (access.owner?.person_id === personId) {
    return "owner";
  }
  const own = grantOf(access, { person_id: personId })?.level;
  const group = throughGroup(access, personId)?.level;
  return outranks(own, group) ? own : group;
}

export const withoutGrant = (
  access: VaultAccess,
  holder: Holder,
): VaultAccess => ({
  ...access,
  shared_with: access.shared_with.filter(
    (grant) => keyOf(grant) !== keyOf(holder),
  ),
});

export const withGrant = (access: VaultAccess, grant: Grant): VaultAccess => ({
  ...access,
  shared_with: [...withoutGrant(access, grant).shared_with, grant],
});

export const withoutMember = (
  access: VaultAccess,
  groupId: string,
  personId: string,
): VaultAccess => ({
  ...access,
  shared_with: access.shared_with.map((grant) =>
    isGroup(grant) && grant.group_id === groupId
      ? {
          ...grant,
          people: grant.people.filter(
            (person) => person.person_id !== personId,
          ),
        }
      : grant,
  ),
});

/** Everyone the list names, once each. */
function everyoneIn({ owner, shared_with }: VaultAccess): AccessPerson[] {
  const named = new Map<string, AccessPerson>();
  const all = [
    ...(owner ? [owner] : []),
    ...shared_with.flatMap((grant): AccessPerson[] =>
      isGroup(grant) ? grant.people : [grant as PersonGrant],
    ),
  ];
  for (const person of all) {
    if (!named.has(person.person_id)) {
      named.set(person.person_id, person);
    }
  }
  return [...named.values()];
}

/** Who is affected by a change to a Vault's list, and how. */
export type Moves = {
  /** They could open it, and no longer can. */
  lose: AccessPerson[];
  /** They could change it, and can now only read it. */
  drop: AccessPerson[];
  /** They can do more than before. */
  gain: AccessPerson[];
};

export function movesBetween(before: VaultAccess, after: VaultAccess): Moves {
  const moves: Moves = { lose: [], drop: [], gain: [] };
  for (const person of everyoneIn({
    ...before,
    shared_with: [...before.shared_with, ...after.shared_with],
  })) {
    const had = levelOf(before, person.person_id);
    const has = levelOf(after, person.person_id);
    if (outranks(has, had)) {
      moves.gain.push(person);
    } else if (outranks(had, has)) {
      moves[has ? "drop" : "lose"].push(person);
    }
  }
  return moves;
}

/** The grant somebody would have at `level`. */
export const atLevel = (grantee: Grantee, level: GrantLevel): Grant => ({
  ...grantee,
  level,
});
