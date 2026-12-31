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

/** "Signs in with a password and an authenticator code", for an admin who
 * looks at someone who has joined. */
export function waysIn({
  signs_in_with: ways = [],
  tie,
}: ListedPerson): string | null {
  const all = ways.map((way) => WAYS[way]);
  if (tie && !tie.waiting) {
    all.push(tie.account ? `${tie.service} (${tie.account})` : tie.service);
  }
  return all.length > 0 ? `Signs in with ${joinNames(all)}` : null;
}
