// A device and a date, in the words of a person's own page.

import { formatWhen } from "../settings";
import type { Device, OwnPage, OwnSignIn } from "./ownPage";

/** "28 December", with the year when it is another one. */
export function onDay(moment: string): string {
  const date = new Date(moment);
  return date.toLocaleDateString("en-GB", {
    day: "numeric",
    month: "long",
    year:
      date.getFullYear() === new Date().getFullYear() ? undefined : "numeric",
  });
}

/** "2 hours ago", and the day once it is longer than a day. */
export function lastUsed({ last_used_at }: OwnSignIn): string {
  const day = 24 * 60 * 60 * 1000;
  return Date.now() - Date.parse(last_used_at) < day
    ? (formatWhen(last_used_at) ?? onDay(last_used_at))
    : onDay(last_used_at);
}

export const nameOf = ({ device }: Device) => device ?? "An unknown device";

/** How somebody signed in, as the end of "Signed in on 2 December". */
export const WAYS_IN = { password: "with your password" };

const PLACES = {
  home: "at home",
  outside: "from outside",
  proxy: "through a proxy",
};

/** "192.168.1.20, at home". */
export function whereIs({ address, place }: Device): string {
  if (!address) {
    return "address unknown";
  }
  return place ? `${address}, ${PLACES[place]}` : address;
}

export const othersOf = (page: OwnPage) =>
  page.sign_ins.filter((signIn) => !signIn.this_device);
