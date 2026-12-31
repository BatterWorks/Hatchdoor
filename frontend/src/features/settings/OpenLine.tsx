import type { ReactNode } from "react";

/** A line that opens a page: its name, and a summary that often makes opening
 * it unnecessary. */
export function OpenLine({
  title,
  summary,
  mark,
  onOpen,
}: {
  title: string;
  summary: string;
  /** A word that something here needs a look. */
  mark?: ReactNode;
  onOpen: () => void;
}) {
  return (
    <button type="button" className="settings-open-line" onClick={onOpen}>
      <span>
        <b>{title}</b>
        <small>{summary}</small>
      </span>
      {mark}
      <i aria-hidden="true">›</i>
    </button>
  );
}

/** One thing on the page behind it, with what can be done about it. */
export function SettingsLine({
  title,
  children,
  control,
}: {
  title: ReactNode;
  children?: ReactNode;
  control: ReactNode;
}) {
  return (
    <div className="settings-line">
      <div>
        <span className="settings-row-label">{title}</span>
        {children ? (
          <span className="settings-row-help">{children}</span>
        ) : null}
      </div>
      <div className="settings-line-end">{control}</div>
    </div>
  );
}
