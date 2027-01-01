// A time this server was a public demo, in the words its admins read.

import { onDay } from "./deviceWords";

export type PublicTime = {
  from: string;
  to: string;
  /** Whom visitors looked around as. */
  person: string | null;
  /** With nobody picked: how many Vaults they could read. */
  vaults: number | null;
};

const clock = (moment: string) =>
  new Date(moment).toLocaleTimeString("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
  });

/** The words of a time, the days and hours apart: "from", "20 December,
 * 09:12", "to", "29 December, 22:40". */
export function partsOf({
  from,
  to,
}: PublicTime): { text: string; isWhen: boolean }[] {
  const word = (text: string) => ({ text, isWhen: false });
  const when = (text: string) => ({ text, isWhen: true });
  return onDay(from) === onDay(to)
    ? [
        word("on "),
        when(onDay(from)),
        word(", from "),
        when(clock(from)),
        word(" to "),
        when(clock(to)),
      ]
    : [
        word("from "),
        when(`${onDay(from)}, ${clock(from)}`),
        word(" to "),
        when(`${onDay(to)}, ${clock(to)}`),
      ];
}

export const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

/** "From 20 December, 09:12 to 29 December, 22:40", or "On 29 December, from
 * 21:55 to 22:40". */
export const whenPublic = (time: PublicTime): string =>
  capital(
    partsOf(time)
      .map(({ text }) => text)
      .join(""),
  );

/** What visitors could read with nobody picked: "the notes in all 3 Vaults".
 * `null` when no Vault was on. */
export const notesOpen = ({ vaults }: PublicTime): string | null =>
  vaults === 0
    ? null
    : vaults === 1
      ? "the notes in the one Vault here"
      : vaults === null
        ? "the notes in every Vault"
        : `the notes in all ${vaults} Vaults`;
