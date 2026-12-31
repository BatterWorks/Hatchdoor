// What one press in the table of who can open what did, by name.

import type { AccessPerson, GrantLevel, VaultAccess } from "../../types";
import { joinNames } from "../signing-in";
import {
  atLevel,
  grantOf,
  movesBetween,
  outranks,
  throughGroup,
  withGrant,
  withoutGrant,
  type Grantee,
} from "./reach";
import { canDo, LEVELS } from "./vaultAccess";

const named = (people: AccessPerson[]) =>
  joinNames(people.map(({ sign_in_name: name, you }) => (you ? "you" : name)));

const started = (names: string) => names.replace(/^you\b/, "You");

export type Pressed = {
  vaultName: string;
  access: VaultAccess;
  /** Whose square it is. */
  holder: Grantee;
  /** What was picked, or nothing for no access. */
  level: GrantLevel | null;
};

/** The words of the card. */
export function whatItDid({
  vaultName,
  access,
  holder,
  level,
}: Pressed): string {
  const after = level
    ? withGrant(access, atLevel(holder, level))
    : withoutGrant(access, holder);
  const { lose, drop, gain } = movesBetween(access, after);
  if ("group_id" in holder) {
    if (level) {
      const moved = [...gain, ...drop];
      return [
        `${holder.name} can ${drop.length > 0 ? "only " : ""}${canDo(level)} ${vaultName} now.`,
        ...(moved.length > 0 ? [`That counts for ${named(moved)}.`] : []),
      ].join(" ");
    }
    const said = [`No longer shared with ${holder.name}.`];
    if (lose.length > 0) {
      said.push(`${started(named(lose))} can no longer open ${vaultName}.`);
    }
    if (drop.length > 0) {
      said.push(
        `${started(named(drop))} can only read ${lose.length > 0 ? "it" : vaultName} now.`,
      );
    }
    if (said.length === 1) {
      said.push(
        holder.people.length > 0
          ? `Nobody loses ${vaultName}, they all get in another way.`
          : "Nobody was in it.",
      );
    }
    return said.join(" ");
  }
  const one = holder.you ? "You" : holder.sign_in_name;
  const group = throughGroup(access, holder.person_id);
  if (level) {
    if (group && outranks(group.level, level)) {
      return `${one} still ${holder.you ? "have" : "has"} ${LEVELS[group.level].toLowerCase()} in ${vaultName}, through ${group.name}.`;
    }
    const seen =
      holder.you && access.owner && !access.owner.you
        ? ` ${access.owner.sign_in_name} sees you in the list of who has access.`
        : "";
    return `${one} can ${drop.length > 0 ? "only " : ""}${canDo(level)} ${vaultName} now.${seen}`;
  }
  if (!group) {
    return `${one} can no longer open ${vaultName}.`;
  }
  return drop.length > 0
    ? `${one} can only read ${vaultName} now, through ${group.name}.`
    : `${one} still ${holder.you ? "get" : "gets"} into ${vaultName} through ${group.name}.`;
}

/** The level a holder's own grant gives, or nothing. */
export function ownLevel(
  access: VaultAccess,
  holder: Pressed["holder"],
): GrantLevel | null {
  return grantOf(access, holder)?.level ?? null;
}
