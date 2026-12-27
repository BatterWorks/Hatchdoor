import { useEffect, useRef } from "react";
import { Link } from "react-router-dom";

import { SideHead } from "../components/Explorer";
import { ShortcutKeys, UiButton, VaultPrefix } from "../components/ui";
import {
  ALL_SIDEBAR_SECTIONS,
  formatWhen,
  type SidebarSections,
} from "../features/settings";
import { HOME_ROWS, type ChangedRows } from "../hooks/useChangedRows";
import type {
  ModifiedNote,
  RecentNote,
  VaultId,
  VaultScope,
  VaultSummary,
} from "../types";
import { scopeName } from "./vaultSlotLogic";

type HomeRow = {
  key: string;
  to: string;
  title: string;
  path: string;
  vaultId: VaultId;
  when: string | null;
};

/**
 * The landing page with no note open (#530): what changed, what was read,
 * and the two things to do next. Every figure on it is state the shell
 * already holds for the sidebar, so it costs no read of its own until the
 * reader asks for more changed notes (#850). The instruction it replaced ("Select any note from the explorer") told the
 * reader nothing the explorer beside it did not.
 */
export function HomePage({
  vaults,
  scope,
  noteCounts,
  modifiedNotes,
  modifiedNotesTotal,
  modifiedNotesError,
  moreModifiedNotesError,
  changedRows,
  onRetryMoreModifiedNotes,
  recentNotes,
  writeEnabled,
  onNewNote,
  onOpenSearch,
  sections = ALL_SIDEBAR_SECTIONS,
}: {
  vaults: VaultSummary[];
  scope: VaultScope;
  noteCounts: Record<VaultId, number | undefined>;
  modifiedNotes: ModifiedNote[];
  /** Every note in the Vaults that answered, not only the rows read. */
  modifiedNotesTotal: number;
  /** The changed-notes read failed, in words to show: an empty list then
   * says nothing about the disk (#845). */
  modifiedNotesError: string | null;
  /** Reading a longer list failed; the rows already here stand (#850). */
  moreModifiedNotesError: string | null;
  changedRows: ChangedRows;
  onRetryMoreModifiedNotes: () => void;
  recentNotes: RecentNote[];
  writeEnabled: boolean;
  onNewNote: () => void;
  onOpenSearch: () => void;
  /** The sidebar's switches (#684): a list off there is off here too. */
  sections?: SidebarSections;
}) {
  const inScope =
    scope === "all"
      ? vaults
      : vaults.filter((vault) => vault.vault_id === scope);
  const counted = inScope.filter(
    (vault) => noteCounts[vault.vault_id] !== undefined,
  );
  const noteTotal = counted.reduce(
    (sum, vault) => sum + (noteCounts[vault.vault_id] ?? 0),
    0,
  );
  // A count is only stated once every Vault in scope has reported one;
  // "0 notes" over a Vault still indexing would be a claim the shell cannot
  // make (#333).
  const answering = inScope.filter(
    (vault) => vault.activation === "active",
  ).length;
  const summary = [
    `${inScope.length} ${inScope.length === 1 ? "Vault" : "Vaults"}`,
    // Beside a bar that says "5 of 8 answering", a bare "8 Vaults" read as
    // if all eight were there (#844).
    answering < inScope.length ? `${answering} answering` : null,
    counted.length === inScope.length && inScope.length > 0
      ? `${noteTotal} ${noteTotal === 1 ? "note" : "notes"}`
      : null,
  ]
    .filter(Boolean)
    .join(", ");
  // Both lists are read through the browsing scope, like the summary above
  // them: `modifiedNotes` already is, a viewing history is not.
  const changed: HomeRow[] = modifiedNotes.map((note) => ({
    key: `${note.vault_id}-${note.slug}`,
    to: `/v/${encodeURIComponent(note.vault_id)}/n/${note.slug}`,
    title: note.title,
    path: note.relative_path,
    vaultId: note.vault_id,
    when: formatWhen(Math.round(note.mtime_ns / 1_000_000)),
  }));
  const recent: HomeRow[] = recentNotes
    .filter(
      (note) =>
        (scope === "all" || note.vaultId === scope) &&
        vaults.some((vault) => vault.vault_id === note.vaultId),
    )
    .map((note) => ({
      key: `${note.vaultId}-${note.slug}`,
      to: `/v/${encodeURIComponent(note.vaultId)}/n/${note.slug}`,
      title: note.title,
      path: note.relativePath,
      vaultId: note.vaultId,
      when: formatWhen(note.viewedAt),
    }));

  return (
    <div className="home-page">
      <div className="home-head">
        <div>
          <p className="home-eyebrow">{scopeName(scope, vaults)}</p>
          <h1 className="home-title">Notes</h1>
          <p className="home-summary">{summary}</p>
        </div>
        <div className="home-actions">
          {writeEnabled ? (
            <UiButton className="close-note" onClick={onNewNote}>
              New note
            </UiButton>
          ) : null}
          <UiButton className="close-note" onClick={onOpenSearch}>
            Search
            <span className="shortcut-hint" aria-hidden="true">
              <ShortcutKeys keys="K" />
            </span>
          </UiButton>
        </div>
      </div>

      <div className="home-grid">
        {sections.changedOnDisk ? (
          <HomeList
            label="Changed on disk"
            rows={changed}
            vaults={vaults}
            scope={scope}
            empty="Nothing has changed on disk yet."
            error={modifiedNotesError}
            total={modifiedNotesTotal}
            growth={{
              ...changedRows,
              error: moreModifiedNotesError,
              onRetry: onRetryMoreModifiedNotes,
            }}
          />
        ) : null}
        {sections.recentlyViewed ? (
          <HomeList
            label="Recently viewed"
            rows={recent}
            vaults={vaults}
            scope={scope}
            empty="Notes you open show up here. Pick one from the explorer, or search."
          />
        ) : null}
      </div>
    </div>
  );
}

type Growth = Pick<
  ChangedRows,
  "shown" | "asked" | "showMore" | "revealKey"
> & { error: string | null; onRetry: () => void };

/** One of Home's two lists: the sidebar's own section head over the first
 * rows, the count being the whole list's, not the rows shown. A list given
 * `growth` offers the rest of them, a step at a time. */
function HomeList({
  label,
  rows,
  vaults,
  scope,
  empty,
  error = null,
  total = rows.length,
  growth,
}: {
  label: string;
  rows: HomeRow[];
  vaults: VaultSummary[];
  scope: VaultScope;
  empty: string;
  /** Why the rows could not be read, shown in place of both. */
  error?: string | null;
  /** How many there are when `rows` holds only the first of them. */
  total?: number;
  growth?: Growth;
}) {
  const sectionRef = useRef<HTMLElement>(null);
  // Until the rows asked for have arrived, the ones shown stay as they were.
  const asked = growth?.asked ?? HOME_ROWS;
  const arrived = rows.length >= Math.min(asked, total);
  const visible = rows.slice(0, arrived ? asked : growth?.shown);
  const visibleCount = visible.length;
  const more = !error && total > visibleCount;

  // Show more hands focus to the first row it brought, unless the reader has
  // moved on meanwhile. The button is gone from the page after the last step,
  // which leaves focus on the body, and Safari never focuses a clicked button:
  // focus goes to what holds it, this section or the body.
  const pressedRef = useRef<{ button: Element; rows: number } | null>(null);
  useEffect(() => {
    const pressed = pressedRef.current;
    if (pressed === null || visibleCount <= pressed.rows) {
      return;
    }
    pressedRef.current = null;
    const active = document.activeElement;
    const section = sectionRef.current;
    if (
      active === pressed.button ||
      active === section ||
      active === document.body
    ) {
      const links = section?.querySelectorAll<HTMLElement>("li a");
      links?.[pressed.rows]?.focus();
    }
  }, [visibleCount]);
  // A failure belongs to the visit that wanted more rows than there are here.
  const growthError = arrived ? null : (growth?.error ?? null);
  useEffect(() => {
    if (growthError !== null || error !== null) {
      pressedRef.current = null;
    }
  }, [growthError, error]);

  const waiting = !arrived && !growthError;

  // The sidebar's link leads to this list, wherever the page was scrolled.
  // The pane's own position is set, because `scrollIntoView` would also move
  // whatever else around it can scroll.
  const revealKey = growth?.revealKey ?? null;
  useEffect(() => {
    const section = sectionRef.current;
    if (revealKey === null || !section) {
      return;
    }
    const pane = section.closest(".note-pane");
    if (pane) {
      pane.scrollTop +=
        section.getBoundingClientRect().top - pane.getBoundingClientRect().top;
    }
    section.focus({ preventScroll: true });
  }, [revealKey]);

  // Narrowed to one Vault, every row is from it: the name on each row said
  // nothing and took the width the title needed, most of it on a phone (#844).
  const showVaultPrefix = vaults.length > 1 && scope === "all";
  const vaultNameOf = (vaultId: VaultId) =>
    vaults.find((vault) => vault.vault_id === vaultId)?.name ?? vaultId;
  return (
    <section
      ref={sectionRef}
      className="home-list"
      aria-label={label}
      tabIndex={growth ? -1 : undefined}
    >
      <SideHead label={label} count={error ? undefined : total} />
      {error || rows.length === 0 ? (
        <p className="home-empty">{error ?? empty}</p>
      ) : (
        <ul>
          {visible.map((row, index) => (
            <li key={row.key}>
              <Link to={row.to} title={`${row.path}.md`}>
                <span className="idx" aria-hidden="true">
                  {String(index + 1).padStart(3, "0")}
                </span>
                {showVaultPrefix ? (
                  <VaultPrefix name={vaultNameOf(row.vaultId)} />
                ) : null}
                <span className="home-note-title">{row.title}</span>
                <span className="home-note-meta">{row.when}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {/* The head counts the whole list; say so when fewer rows show, or
          "25" over six rows reads as a fault (#844). */}
      {more ? (
        <p className="home-more">
          The {visibleCount} most recent of {total}.
        </p>
      ) : null}
      {more && growth ? (
        <>
          {growthError ? (
            <p className="home-more home-more-error" role="alert">
              {growthError}
            </p>
          ) : null}
          <UiButton
            className="close-note home-show-more"
            aria-busy={waiting}
            onClick={(event) => {
              if (waiting) {
                return;
              }
              pressedRef.current = {
                button: event.currentTarget,
                rows: visibleCount,
              };
              (growthError ? growth.onRetry : growth.showMore)();
            }}
          >
            {growthError ? "Try again" : "Show more"}
          </UiButton>
        </>
      ) : null}
    </section>
  );
}
