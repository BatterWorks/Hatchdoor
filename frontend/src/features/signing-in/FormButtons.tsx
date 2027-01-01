import type { ReactNode } from "react";

import { RefusedOnADemo } from "./DemoRefusal";
import { sendLabel } from "./useSlowed";

/** The buttons under a form that is a page. All of them wait for an answer that
 * is on its way: it can hold a key that is shown this once. */
export function FormButtons({
  busy,
  wait = 0,
  action,
  isDanger = false,
  isRefusedOnADemo = false,
  onCancel,
  children,
}: {
  busy: boolean;
  /** Seconds until the form can be sent. */
  wait?: number;
  action: string;
  /** Whether it takes something away. */
  isDanger?: boolean;
  /** Whether a demo refused the form. Then the only thing left is to close it. */
  isRefusedOnADemo?: boolean;
  onCancel: () => void;
  /** Another thing to do from here, at the end. */
  children?: ReactNode;
}) {
  if (isRefusedOnADemo) {
    return <RefusedOnADemo onClose={onCancel} />;
  }
  return (
    <div className="settings-modal-actions">
      <button
        type="submit"
        className={`settings-btn settings-btn-${isDanger ? "danger" : "hot"}`}
        disabled={busy || wait > 0}
      >
        {sendLabel(wait, action)}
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
