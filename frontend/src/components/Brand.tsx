import { useTheme } from "../hooks/useTheme";

const THEME_ICON = { auto: "◑", light: "○", dark: "●" } as const;

/** The mark and name on a screen that has no app around it. */
export function Brand() {
  return (
    <div className="startup-brand" aria-label="Hatchdoor">
      <span className="startup-brand-mark" aria-hidden="true">
        [<i />]
      </span>
      <span>HATCHDOOR</span>
    </div>
  );
}

/** The theme button on such a screen: each press takes the next theme. */
export function ThemeCycler() {
  const { theme, cycleTheme } = useTheme();
  return (
    <button
      type="button"
      className="icon-button startup-theme"
      onClick={cycleTheme}
      aria-label={`Theme: ${theme}`}
    >
      {THEME_ICON[theme]}
    </button>
  );
}
