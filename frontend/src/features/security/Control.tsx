import type { ReactNode } from "react";

/** The switch of a setting on these pages. */
export function Toggle({
  label,
  on,
  disabled = false,
  onClick,
}: {
  label: string;
  on: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="settings-toggle"
      aria-label={label}
      aria-pressed={on}
      disabled={disabled}
      onClick={onClick}
    >
      <span className="settings-toggle-track">
        <span className="settings-toggle-knob" />
      </span>
      <span>{on ? "On" : "Off"}</span>
    </button>
  );
}

/** What changes a setting, or where it is set when that is not here. */
export const Control = ({
  isLocked,
  children,
}: {
  isLocked: boolean;
  children: ReactNode;
}) =>
  isLocked ? (
    <span
      className="settings-tag"
      title="This value comes from your .env file, which always wins. To change it, edit that file and restart Hatchdoor."
    >
      set in .env
    </span>
  ) : (
    children
  );
