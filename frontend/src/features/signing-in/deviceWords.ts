// A device and a date, in the words of a person's own page.

import { formatWhen } from "../settings";
import type { Device, OwnPage, OwnSignIn, OwnTie } from "./ownPage";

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
export function lastUsed(last_used_at: string): string {
  const day = 24 * 60 * 60 * 1000;
  return Date.now() - Date.parse(last_used_at) < day
    ? (formatWhen(last_used_at) ?? onDay(last_used_at))
    : onDay(last_used_at);
}

export const nameOf = ({ device }: Device) => device ?? "An unknown device";

/** How they signed in there, as the end of "Signed in on 2 December". */
export const wayIn = ({ way_in }: OwnSignIn, { tie }: OwnPage): string =>
  way_in === "service"
    ? `through ${tie?.service ?? "the sign-in service"}`
    : "with your password";

const PLACES = {
  home: "at home",
  outside: "from outside",
  proxy: "through a proxy",
};

/** "at home", where that is known. */
export const placeOf = ({ place }: Device) => (place ? PLACES[place] : null);

/** "192.168.1.20, at home". */
export function whereIs({ address, place }: Device): string {
  if (!address) {
    return "address unknown";
  }
  return place ? `${address}, ${PLACES[place]}` : address;
}

export const othersOf = (page: OwnPage) =>
  page.sign_ins.filter((signIn) => !signIn.this_device);

/** "Pocket ID: nora", or that it is connected where the service hides the
 * name. */
export const tieName = ({ service, account }: OwnTie) =>
  `${service}: ${account ?? "connected"}`;
