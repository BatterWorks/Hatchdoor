import { joinNames } from "../signing-in";
import type { ListedPerson } from "./people";

/** Their name, and that it is the reader's own. */
export const shownName = ({
  sign_in_name: name,
  you,
}: Pick<ListedPerson, "sign_in_name" | "you">) =>
  you ? `${name} (you)` : name;

const HOUR = 60 * 60 * 1000;

/** "5 days", to go after "It runs out in". */
export function timeLeft(until: string): string {
  const hours = (Date.parse(until) - Date.now()) / HOUR;
  if (hours < 1) {
    return "less than an hour";
  }
  const [count, unit] =
    Math.round(hours) <= 24
      ? [Math.round(hours), "hour"]
      : [Math.round(hours / 24), "day"];
  return `${count} ${unit}${count === 1 ? "" : "s"}`;
}

const WAYS: Record<string, string> = {
  password: "a password",
  authenticator: "an authenticator code",
};

/** Whether someone who has joined can sign in at all. An authenticator code
 * alone opens nothing, and neither does a tie that waits. */
export const hasNoWayIn = ({
  signs_in_with: ways,
  tie,
  invite,
}: ListedPerson) =>
  !invite &&
  ways !== undefined &&
  !ways.includes("password") &&
  tie?.waiting !== false;

/** "Signs in with a password and an authenticator code", for an admin who
 * looks at someone who has joined. */
export function waysIn(person: ListedPerson): string | null {
  if (hasNoWayIn(person)) {
    return "Has no way in now";
  }
  const { signs_in_with: ways = [], tie } = person;
  const all = ways.map((way) => WAYS[way]);
  if (tie && !tie.waiting) {
    all.push(tie.account ? `${tie.service} (${tie.account})` : tie.service);
  }
  return all.length > 0 ? `Signs in with ${joinNames(all)}` : null;
}
