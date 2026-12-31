import type { ReactNode } from "react";

/** The buttons under a form that is a page. All of them wait for an answer that
 * is on its way: it can hold a key that is shown this once. */
export function FormButtons({
  busy,
  action,
  onCancel,
  children,
}: {
  busy: boolean;
  action: string;
  onCancel: () => void;
  /** Another thing to do from here, at the end. */
  children?: ReactNode;
}) {
  return (
    <div className="settings-modal-actions">
      <button
        type="submit"
        className="settings-btn settings-btn-hot"
        disabled={busy}
      >
        {action}
      </button>
      <button
        type="button"
        className="settings-btn"
        disabled={busy}
        onClick={onCancel}
      >
        Cancel
      </button>
      {children}
    </div>
  );
}
