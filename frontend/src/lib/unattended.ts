// Whether anybody is at this page. A tab that is only left open must not keep
// a sign-in going that ends after a day without use, so its requests say so
// (`api/api.ts`).

const AFTER_MS = 10 * 60_000;
const LAST_TOUCHED_KEY = "hatchdoor.lastTouchedAt";

let lastTouchedAt = lastTouchedBeforeReload() ?? Date.now();

for (const touch of ["pointerdown", "keydown", "wheel", "touchstart"]) {
  window.addEventListener(
    touch,
    () => {
      lastTouchedAt = Date.now();
    },
    { capture: true, passive: true },
  );
}

/** Whether nobody has touched the page for ten minutes. */
export function isUnattended(): boolean {
  return Date.now() - lastTouchedAt > AFTER_MS;
}

/** Load the page again, which nobody asked for: the next one goes on from
 * here. A visit by a person starts afresh. */
export function reloadByItself(): void {
  noteOwnReload();
  window.location.reload();
}

/** The half of {@link reloadByItself} the next page reads. */
export function noteOwnReload(): void {
  try {
    window.sessionStorage.setItem(LAST_TOUCHED_KEY, String(lastTouchedAt));
  } catch {
    // Site data is blocked: the reload counts as a visit.
  }
}

function lastTouchedBeforeReload(): number | null {
  try {
    const noted = window.sessionStorage.getItem(LAST_TOUCHED_KEY);
    window.sessionStorage.removeItem(LAST_TOUCHED_KEY);
    return noted === null ? null : Number(noted);
  } catch {
    return null;
  }
}
