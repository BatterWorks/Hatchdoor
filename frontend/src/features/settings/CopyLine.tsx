import { useState } from "react";

import { copyText } from "../../lib/clipboard";
import { ErrorLine } from "../signing-in";

/** One line to copy out of a dialog, which stays readable for whoever copies
 * it by hand. */
export function CopyLine({ text, what }: { text: string; what: string }) {
  const [copied, setCopied] = useState<boolean | null>(null);
  return (
    <>
      <div className="access-key settings-copy-line">
        <code>{text}</code>
        <button
          type="button"
          className="settings-mini"
          onClick={() => void copyText(text).then(setCopied)}
        >
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <ErrorLine
        message={
          copied === false
            ? `Could not copy it. Select the ${what} and copy it yourself.`
            : null
        }
      />
    </>
  );
}
