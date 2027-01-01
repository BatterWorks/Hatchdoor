import { useState, type Ref } from "react";

import { copyText } from "../../lib/clipboard";
import { useIsMobile } from "../../hooks/useIsMobile";
import { DigitsField } from "./AccessBox";
import { LOOKS } from "./looks";
import type { NewAuthenticator } from "./signInApi";

/** The empty squares a camera needs around a code to scan. */
const EDGE = 4;

/**
 * The three things someone does to add Hatchdoor to their authenticator app:
 * open one, give it the key, type what it shows. On a computer the key goes
 * over by scanning. On a phone the app is on the same screen, so a button that
 * opens it comes first, and the key to copy under it.
 */
export function AddAuthenticator({
  authenticator: { key, address, scan },
  digits,
  onDigits,
  digitsRef,
  look = "access",
  besides = "your password",
  isAnother = false,
  error = null,
}: {
  authenticator: NewAuthenticator;
  digits: string;
  onDigits: (digits: string) => void;
  digitsRef: Ref<HTMLInputElement>;
  /** On a Settings page, which says itself what this is for. */
  look?: keyof typeof LOOKS;
  /** What they sign in with first. */
  besides?: string;
  /** Whether it takes the place of the app on another phone. */
  isAnother?: boolean;
  /** What is wrong with the digits, said under them. */
  error?: string | null;
}) {
  const { hint, link, button, copy } = LOOKS[look];
  const onPhone = useIsMobile(640);
  // The key on a computer, the code to scan on a phone.
  const [otherShown, setOtherShown] = useState(false);
  const other = (label: string) => (
    <button type="button" className={link} onClick={() => setOtherShown(true)}>
      {label}
    </button>
  );
  return (
    <>
      {look === "settings" ? null : (
        <p className="access-text">
          Besides {besides}, Hatchdoor asks for six digits that only your phone
          shows. You set this up once.
        </p>
      )}
      <ol className="access-todo">
        <li>
          <b>
            Open an authenticator app on {isAnother ? "the new" : "your"} phone.
          </b>
          <p className={hint}>
            Any of them works, such as Aegis, 2FAS or Google Authenticator. On
            an iPhone, the Passwords app does it too.
          </p>
        </li>
        {onPhone ? (
          <li>
            <b>Add Hatchdoor to it.</b>
            <a className={button} href={address}>
              Open my authenticator app
            </a>
            <p className={hint}>
              Nothing opens, or the wrong app? Copy this key and paste it in
              yours.
            </p>
            <KeyToCopy value={key} copy={copy} />
            {otherShown ? (
              <CodeToScan rows={scan} />
            ) : (
              other("Scan with another phone instead")
            )}
          </li>
        ) : (
          <li>
            <b>Scan this with it.</b>
            <CodeToScan rows={scan} />
            {otherShown ? (
              <>
                <p className={hint}>Or type this key in the app.</p>
                <KeyToCopy value={key} copy={copy} />
              </>
            ) : (
              other("Can't scan it? Show the key")
            )}
          </li>
        )}
        <li>
          <b>Type the six digits it shows.</b>
          <DigitsField
            value={digits}
            onChange={onDigits}
            inputRef={digitsRef}
            error={error}
            label={isAnother ? "Six digits from the new phone" : undefined}
            labelHidden={look === "settings"}
            look={look}
            // On a phone the keyboard would cover what to do first.
            autoFocus={!onPhone}
          />
        </li>
      </ol>
    </>
  );
}

function CodeToScan({ rows }: { rows: string[] }) {
  const side = rows.length + 2 * EDGE;
  const dark = rows.flatMap((row, y) =>
    [...row].flatMap((square, x) =>
      square === "1" ? [`M${x + EDGE} ${y + EDGE}h1v1h-1z`] : [],
    ),
  );
  return (
    <svg
      className="access-scan"
      viewBox={`0 0 ${side} ${side}`}
      role="img"
      aria-label="Code to scan with your authenticator app"
      shapeRendering="crispEdges"
    >
      <path d={dark.join("")} />
    </svg>
  );
}

function KeyToCopy({ value, copy }: { value: string; copy: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="access-key">
      <code>{value.match(/.{1,4}/g)?.join(" ")}</code>
      <button
        type="button"
        className={copy}
        onClick={() => void copyText(value).then(setCopied)}
      >
        {copied ? "Copied" : "Copy"}
      </button>
    </div>
  );
}
