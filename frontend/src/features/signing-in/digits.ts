// The six digits an authenticator app shows, as someone types them.

const LENGTH = 6;

/** What counts of `typed`: many apps show a space in the middle, and it comes
 * along when the code is pasted. */
export const onlyDigits = (typed: string) =>
  typed.replace(/\D/g, "").slice(0, LENGTH);

export const isWholeCode = (digits: string) => digits.length === LENGTH;

export const NOT_A_CODE = "Type the six digits your app shows.";
