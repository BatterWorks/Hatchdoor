import { useState } from "react";
import { useLocation, useNavigationType } from "react-router-dom";

import type { VaultScope } from "../types";

/** Rows Home's lists start at. Enough to be a landing, few enough that the
 * two lists sit side by side without a scroll of their own. */
export const HOME_ROWS = 6;

/** Rows one press of Show more adds. */
export const CHANGED_ROWS_STEP = 25;

/** `asked` is the length the reader wants, `shown` the one on screen until
 * enough rows for `asked` have arrived. */
type Rows = { shown: number; asked: number };

const START: Rows = { shown: HOME_ROWS, asked: HOME_ROWS };

/** Router state for a link that opens Home with the list grown. `era` names the
 * stretch between two scope changes, within one load of the app, that the link
 * was drawn in: the visit it opens loses its length after that, as a visit
 * grown with Show more does. */
export type HomeLinkState = { changedRows: number; era: string };

export type ChangedRows = Rows & {
  showMore: () => void;
  /** Opens the list one step longer than it starts, and never shorter than it
   * already is. */
  linkState: HomeLinkState;
  /** Whether this visit to Home came from such a link. */
  linked: boolean;
  /** Set on arrival by that link, to bring the list into view. Back and a
   * reload leave it null: they return to a place, not to the list. */
  revealKey: string | null;
  /** Names this visit, so that a length asked for again on a later one is
   * read again if it failed. */
  visit: string;
};

/** What a link asked for, or null. The state comes from the browser's history,
 * so it may be anything. */
function linkStateOf(state: unknown): HomeLinkState | null {
  const given = state as Partial<HomeLinkState> | null;
  const rows = given?.changedRows;
  return typeof rows === "number" && Number.isSafeInteger(rows)
    ? {
        changedRows: Math.max(rows, HOME_ROWS),
        era: String(given?.era),
      }
    : null;
}

/**
 * How far each visit to Home has grown its Changed on disk list (#850). Kept
 * per history entry, so Back finds the length it left while a fresh visit
 * starts at six, and dropped for every visit when the browsing scope changes or
 * the app is loaded again.
 */
export function useChangedRows(scope: VaultScope): ChangedRows {
  const location = useLocation();
  const navigationType = useNavigationType();
  const [held, setHeld] = useState<{
    scope: VaultScope;
    /** Browser history outlives a reload and this state does not, so a count
     * of scope changes alone would repeat itself. */
    openedAt: number;
    scopeChanges: number;
    byVisit: Record<string, Rows>;
  }>(() => ({ scope, openedAt: Date.now(), scopeChanges: 0, byVisit: {} }));
  if (held.scope !== scope) {
    setHeld({
      ...held,
      scope,
      scopeChanges: held.scopeChanges + 1,
      byVisit: {},
    });
  }
  const era = `${held.openedAt}.${held.scopeChanges}`;

  const link = linkStateOf(location.state);
  const rows =
    held.byVisit[location.key] ??
    (link?.era === era
      ? { shown: link.changedRows, asked: link.changedRows }
      : START);

  return {
    ...rows,
    showMore: () =>
      setHeld((prev) => ({
        ...prev,
        byVisit: {
          ...prev.byVisit,
          [location.key]: {
            shown: rows.asked,
            asked: rows.asked + CHANGED_ROWS_STEP,
          },
        },
      })),
    linkState: {
      changedRows: Math.max(rows.asked, HOME_ROWS + CHANGED_ROWS_STEP),
      era,
    },
    linked: link !== null,
    revealKey: link !== null && navigationType !== "POP" ? location.key : null,
    visit: location.key,
  };
}
