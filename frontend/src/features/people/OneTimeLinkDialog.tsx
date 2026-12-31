import { useRef, useState } from "react";

import { copyText } from "../../lib/clipboard";
import { SettingsModal } from "../settings";
import { ErrorLine } from "../signing-in";
import type { OneTimeLink } from "./people";

/** An invite link or a reset link, the only time anybody sees it. Escape does
 * not close it: the link would be gone. */
export function OneTimeLinkDialog({
  link: { opens, name, url, asksForCode },
  onClose,
}: {
  link: OneTimeLink;
  onClose: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [copied, setCopied] = useState<boolean | null>(null);
  const isReset = opens === "reset";
  const title = `${isReset ? "Reset" : "Invite"} link for ${name}`;
  return (
    <SettingsModal
      label={title}
      className="person-dialog"
      initialFocus={heading}
    >
      <h3 ref={heading} tabIndex={-1}>
        {title}
      </h3>
      <p>
        Send this to {name} yourself.{" "}
        {!isReset
          ? "They choose how they sign in, and you never see their password."
          : asksForCode
            ? "It asks for their authenticator code, then lets them choose a new password. The old password works until they do."
            : "It lets them choose a password."}
      </p>
      <div className="access-key one-time-link">
        <code>{url}</code>
        <button
          type="button"
          className="settings-mini"
          onClick={() => void copyText(url).then(setCopied)}
        >
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <ErrorLine
        message={
          copied === false
            ? "Could not copy it. Select the link and copy it yourself."
            : null
        }
      />
      <p>
        It works once, for {isReset ? "24 hours" : "7 days"}.{" "}
        <b>You see it only now.</b> If it gets lost, make a new one and this one
        stops working.
      </p>
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={onClose}
        >
          Done
        </button>
      </div>
    </SettingsModal>
  );
}
