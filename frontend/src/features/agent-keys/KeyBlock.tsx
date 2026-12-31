import { useState } from "react";

import { copyText } from "../../lib/clipboard";
import { ErrorLine } from "../signing-in";
import { blocksFor, type AppId } from "./agentApps";
import type { MadeKey } from "./agentKeys";

/** A key just made, ready to paste into one of the common agents. */
export function KeyBlock({
  made,
  onDone,
}: {
  made: MadeKey;
  /** For a page that goes on from here. */
  onDone?: () => void;
}) {
  const [app, setApp] = useState<AppId>("claude");
  const [copied, setCopied] = useState<"block" | "key" | "failed" | null>(null);
  const blocks = blocksFor(made.address, made.key);
  const block = blocks.find(({ id }) => id === app) ?? blocks[0];
  const copy = async (what: "block" | "key") =>
    setCopied(
      (await copyText(what === "block" ? block.text : made.key))
        ? what
        : "failed",
    );
  return (
    <>
      <div className="settings-field">
        <span className="settings-row-label">Where does it go?</span>
        <div
          className="settings-segmented settings-segmented-stackable key-apps"
          role="group"
          aria-label="Agent app"
        >
          {blocks.map(({ id, label }) => (
            <button
              key={id}
              type="button"
              aria-pressed={id === app}
              onClick={() => {
                setApp(id);
                setCopied(null);
              }}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      <p className="settings-row-help">{block.where}</p>
      <pre className="settings-report-body key-block" tabIndex={0}>
        {block.text}
      </pre>
      <ErrorLine
        message={
          copied === "failed"
            ? "Could not copy it. Select the text and copy it yourself."
            : null
        }
      />
      <div className="settings-modal-actions key-block-actions">
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={() => void copy("block")}
        >
          {copied === "block" ? "Copied" : "Copy this block"}
        </button>
        <button
          type="button"
          className="settings-btn"
          onClick={() => void copy("key")}
        >
          {copied === "key" ? "Copied" : "Copy only the key"}
        </button>
      </div>
      {onDone ? (
        <div className="settings-modal-actions key-block-actions is-done">
          <button
            type="button"
            className="settings-btn settings-btn-hot"
            onClick={onDone}
          >
            Done
          </button>
        </div>
      ) : null}
    </>
  );
}
