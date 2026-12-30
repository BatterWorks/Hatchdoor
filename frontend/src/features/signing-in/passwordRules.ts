// What a new password needs, as the page counts it while someone types. The
// server decides, and it alone knows the list of common ones
// (`src/people/password_rules.rs`).

/** The fewest characters for someone who also has a code from their phone. */
const MIN_CHARS = 8;

/** Counted as the server counts them. */
export function missingChars(password: string): number {
  return MIN_CHARS - [...password.normalize("NFC")].length;
}

export function tooShort(): string {
  return `Use at least ${MIN_CHARS} characters.`;
}

export function passwordHint(password: string): string {
  const missing = missingChars(password);
  const now =
    password === ""
      ? "A few words in a row work well."
      : missing > 0
        ? `${missing} more to go.`
        : "Long enough.";
  return `At least ${MIN_CHARS} characters. ${now}`;
}
