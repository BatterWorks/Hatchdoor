import { useState } from "react";

import type {
  WriteNoticeAction,
  WriteNoticeState,
} from "../hooks/useWriteMode";
import { UiButton } from "./ui";

/**
 * The corner card that reports what a write just did, with the Vault's
 * standing warnings above it. A notice may carry one action, such as Undo
 * after a delete (#848); it stays until it is closed or replaced, so there is
 * no countdown to race.
 *
 * The status region is always on the page and only its content comes and
 * goes: a screen reader announces what changes inside a region it already
 * knows, and often says nothing for a region that arrives already filled.
 */
export function WriteNotice({
  warnings,
  notice,
  onDismiss,
}: {
  warnings: string[];
  notice: WriteNoticeState | null;
  onDismiss: () => void;
}) {
  return (
    <div role="status">
      {warnings.length > 0 || notice ? (
        <div className="write-notice is-toast">
          <div className="write-notice-messages">
            {warnings.map((warning) => (
              <span key={warning}>{warning}</span>
            ))}
            {notice ? <span>{notice.message}</span> : null}
          </div>
          {notice?.action ? (
            <NoticeActionButton action={notice.action} />
          ) : null}
          <button
            type="button"
            className="write-notice-dismiss"
            aria-label="Dismiss notice"
            onClick={onDismiss}
          >
            ×
          </button>
        </div>
      ) : null}
    </div>
  );
}

function NoticeActionButton({ action }: { action: WriteNoticeAction }) {
  // Which action is running, not whether one is: a newer notice can put its
  // own action on this button before the older one has finished.
  const [runningAction, setRunningAction] = useState<WriteNoticeAction | null>(
    null,
  );
  const running = runningAction === action;
  // `aria-disabled` rather than `disabled`, which would drop the keyboard
  // focus from a button that is still there to press again when the action
  // is refused.
  return (
    <UiButton
      type="button"
      aria-disabled={running}
      onClick={() => {
        if (running) return;
        setRunningAction(action);
        void action
          .run()
          .finally(() =>
            setRunningAction((current) =>
              current === action ? null : current,
            ),
          );
      }}
    >
      {action.label}
    </UiButton>
  );
}
