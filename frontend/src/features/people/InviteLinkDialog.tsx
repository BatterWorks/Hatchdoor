import { useRef, useState } from "react";

import { copyText } from "../../lib/clipboard";
import { SettingsModal } from "../settings";
import { ErrorLine } from "../signing-in";
import type { InviteLink } from "./people";

/** An invite link, the only time anybody sees it. Escape does not close it:
 * the link would be gone. */
export function InviteLinkDialog({
  link: { name, url },
  onClose,
}: {
  link: InviteLink;
  onClose: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [copied, setCopied] = useState<boolean | null>(null);
  const title = `Invite link for ${name}`;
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
        Send this to {name} yourself. They choose how they sign in, and you
        never see their password.
      </p>
      <div className="access-key invite-link">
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
        It works once, for 7 days. <b>You see it only now.</b> If it gets lost,
        make a new one and this one stops working.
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
