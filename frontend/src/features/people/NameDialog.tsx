import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";

import { SettingsModal } from "../settings";
import { ErrorLine, type Refusal } from "../signing-in";

/** A dialog that asks for a sign-in name, for someone new or in place of the
 * one somebody has. */
export function NameDialog({
  title,
  label,
  help,
  initial = "",
  action,
  run,
  onCancel,
  children,
}: {
  title: string;
  label: string;
  help?: string;
  initial?: string;
  /** What the button says. */
  action: string;
  /** Do it with the name, in small letters, and close the dialog when it is
   * done. */
  run: (name: string) => Promise<Refusal | null>;
  onCancel: () => void;
  children?: ReactNode;
}) {
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(initial);
  const [error, setError] = useState<Pick<Refusal, "message" | "field"> | null>(
    null,
  );
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    setError(null);
    setBusy(true);
    const typed = name.trim();
    const refusal =
      typed === ""
        ? { message: "Type a sign-in name.", field: "sign_in_name" }
        : // One they have already stays as it is.
          await run(typed === initial ? typed : typed.toLowerCase());
    setBusy(false);
    if (refusal) {
      setError(refusal);
      field.current?.focus();
    }
  };
  const isAboutName = error?.field === "sign_in_name";
  return (
    <SettingsModal
      label={title}
      className="person-dialog"
      onClose={onCancel}
      closeDisabled={busy}
      initialFocus={field}
    >
      <form
        className="settings-form"
        onSubmit={(event) => void submit(event)}
        noValidate
      >
        <h3>{title}</h3>
        <div className="settings-field">
          <label className="settings-row-label" htmlFor={id}>
            {label}
          </label>
          {help ? (
            <span id={`${id}-help`} className="settings-row-help">
              {help}
            </span>
          ) : null}
          <input
            ref={field}
            id={id}
            className="settings-input"
            type="text"
            // Somebody else's name, so no password manager fills it in.
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            aria-invalid={isAboutName || undefined}
            aria-describedby={
              [isAboutName ? `${id}-error` : "", help ? `${id}-help` : ""]
                .filter(Boolean)
                .join(" ") || undefined
            }
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
          <ErrorLine
            id={`${id}-error`}
            message={isAboutName ? error.message : null}
          />
        </div>
        {children}
        <ErrorLine message={error && !isAboutName ? error.message : null} />
        <div className="settings-modal-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={onCancel}
            disabled={busy}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="settings-btn settings-btn-hot"
            disabled={busy}
          >
            {action}
          </button>
        </div>
      </form>
    </SettingsModal>
  );
}
