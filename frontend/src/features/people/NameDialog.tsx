import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";

import { isDemoRefusal } from "../../lib/nothingChanges";
import { SettingsModal } from "../settings";
import { ErrorLine, RefusedOnADemo, type Refusal } from "../signing-in";

/** What a name is for: the field the server names in a refusal, what an empty
 * one is told, and how it is sent. */
const NAMES = {
  person: {
    field: "sign_in_name",
    missing: "Type a sign-in name.",
    kept: (typed: string) => typed.toLowerCase(),
  },
  group: {
    field: "name",
    missing: "Type a name.",
    kept: (typed: string) => typed,
  },
};

/** A dialog that asks for the name of a person or a group, for a new one or in
 * place of the one it has. */
export function NameDialog({
  kind = "person",
  title,
  label,
  help,
  initial = "",
  action,
  run,
  onCancel,
  children,
}: {
  /** Whose name it is. */
  kind?: keyof typeof NAMES;
  title: string;
  label: string;
  help?: string;
  initial?: string;
  /** What the button says. */
  action: string;
  /** Do it with the name, a person's in small letters, and close the dialog
   * when it is done. */
  run: (name: string) => Promise<Refusal | null>;
  onCancel: () => void;
  children?: ReactNode;
}) {
  const id = useId();
  const { field: about, missing, kept } = NAMES[kind];
  const field = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(initial);
  const [error, setError] = useState<Refusal | null>(null);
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
        ? { code: null, message: missing, field: about }
        : // One they have already stays as it is.
          await run(typed === initial ? typed : kept(typed));
    setBusy(false);
    if (refusal) {
      setError(refusal);
      if (!isDemoRefusal(refusal)) {
        field.current?.focus();
      }
    }
  };
  const isAboutName = error?.field === about;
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
        {isDemoRefusal(error) ? (
          <RefusedOnADemo onClose={onCancel} />
        ) : (
          <>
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
          </>
        )}
      </form>
    </SettingsModal>
  );
}
