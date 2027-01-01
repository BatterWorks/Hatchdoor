import { useEffect, useRef, useState, type ReactNode } from "react";

import { isUnderIndex } from "./underIndex";

export type Back = { label: string; onClick: () => void };

/** The way back to the page this one was opened from. */
export const BackLink = ({ label, onClick }: Back) => (
  <p className="settings-back">
    <button type="button" className="settings-link" onClick={onClick}>
      ‹ {label}
    </button>
  </p>
);

/** A page of Settings that is no list of settings. One opened from a line on
 * another carries the way back there, and takes the focus. */
export function SettingsPart({
  title,
  blurb,
  notice,
  back,
  actions,
  children,
}: {
  title: string;
  blurb?: ReactNode;
  notice?: ReactNode;
  back?: Back;
  actions?: ReactNode;
  children: ReactNode;
}) {
  const main = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const opened = back !== undefined;
  // The line that was pressed is gone with the list it stood in.
  useEffect(() => {
    if (!opened) {
      return;
    }
    if (isUnderIndex(main.current)) {
      main.current?.scrollIntoView?.({ block: "start" });
    }
  }, [opened]);
  const isSaid = Boolean(notice);
  // Neither is a button that went with what it changed.
  useEffect(() => {
    if (opened && document.activeElement === document.body) {
      heading.current?.focus({ preventScroll: true });
    }
  }, [opened, isSaid]);
  return (
    <div className="settings-main is-part" ref={main}>
      {back ? <BackLink {...back} /> : null}
      {notice}
      <div className="settings-sec-head">
        <div>
          <h2 className="settings-sec-title" ref={heading} tabIndex={-1}>
            {title}
          </h2>
          {blurb ? <p className="settings-sec-blurb">{blurb}</p> : null}
        </div>
        {actions ? <div className="settings-sec-actions">{actions}</div> : null}
      </div>
      {children}
    </div>
  );
}

/** What the last change did, until it is closed. */
export function KeptNotice({
  said,
  onUndo,
  onClose,
  children,
}: {
  said: ReactNode;
  /** What to do next, after the words. */
  children?: ReactNode;
  /** Takes the change back, where something can. */
  onUndo?: () => Promise<void>;
  onClose: () => void;
}) {
  const [undoing, setUndoing] = useState(false);
  return (
    <div className="settings-notice is-kept" role="status">
      <span>
        {said}
        {children ? <> {children}</> : null}
      </span>
      {onUndo ? (
        <button
          type="button"
          className="settings-mini"
          aria-disabled={undoing}
          onClick={() => {
            if (!undoing) {
              setUndoing(true);
              void onUndo().finally(() => setUndoing(false));
            }
          }}
        >
          Undo
        </button>
      ) : null}
      <button type="button" className="settings-link" onClick={onClose}>
        Close
      </button>
    </div>
  );
}
