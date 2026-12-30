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
