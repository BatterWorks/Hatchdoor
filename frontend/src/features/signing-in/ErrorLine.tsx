import type { Slowed } from "./useSlowed";

/** What went wrong, in a line at the thing it is about. */
export function ErrorLine({
  id,
  message,
}: {
  id?: string;
  message: string | null;
}) {
  return message ? (
    <p id={id} className="settings-error" role="alert">
      {message}
    </p>
  ) : null;
}

/** That a form on a Settings page has to wait. */
export function SlowedLine({ slowed }: { slowed: Slowed }) {
  return slowed.message ? (
    <p className="settings-notice settings-notice-warn" role="status">
      {slowed.message}
    </p>
  ) : null;
}
