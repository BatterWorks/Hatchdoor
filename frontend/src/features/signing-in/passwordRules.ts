// What a new password needs, as the page counts it while someone types. The
// server decides, and it alone knows the list of common ones
// (`src/people/password_rules.rs`).

/** The fewest characters for someone who also has a code from their phone. */
export const WITH_A_CODE = 8;
/** The fewest for someone whose password lets them in alone. */
export const ALONE = 15;

/** Counted as the server counts them. */
export function missingChars(password: string, least: number): number {
  return least - [...password.normalize("NFC")].length;
}

export function tooShort(least: number): string {
  return `Use at least ${least} characters.`;
}

export function passwordHint(password: string, least: number): string {
  const missing = missingChars(password, least);
  const now =
    password === ""
      ? "A few words in a row work well."
      : missing > 0
        ? `${missing} more to go.`
        : "Long enough.";
  return `At least ${least} characters. ${now}`;
}
