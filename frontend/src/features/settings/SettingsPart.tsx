import { useEffect, useRef, type ReactNode } from "react";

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
  back?: { label: string; onClick: () => void };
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
    if (window.matchMedia("(max-width: 900px)").matches) {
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
      {back ? (
        <p className="settings-back">
          <button
            type="button"
            className="settings-link"
            onClick={back.onClick}
          >
            ‹ {back.label}
          </button>
        </p>
      ) : null}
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
  onClose,
}: {
  said: string;
  onClose: () => void;
}) {
  return (
    <div className="settings-notice is-kept" role="status">
      <span>{said}</span>
      <button type="button" className="settings-link" onClick={onClose}>
        Close
      </button>
    </div>
  );
}
