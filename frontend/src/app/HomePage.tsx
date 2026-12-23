import { Link } from "react-router-dom";

import { SideHead } from "../components/Explorer";
import { ShortcutKeys, UiButton, VaultPrefix } from "../components/ui";
import {
  ALL_SIDEBAR_SECTIONS,
  formatWhen,
  type SidebarSections,
} from "../features/settings";
import type {
  ModifiedNote,
  RecentNote,
  VaultId,
  VaultScope,
  VaultSummary,
} from "../types";
import { scopeName } from "./vaultSlotLogic";

/** Rows per list. Enough to be a landing, few enough that the two lists sit
 * side by side without a scroll of their own. */
const HOME_ROWS = 6;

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
 * already holds for the sidebar, so it costs no read of its own. The
 * instruction it replaced ("Select any note from the explorer") told the
 * reader nothing the explorer beside it did not.
 */
export function HomePage({
  vaults,
  scope,
  noteCounts,
  modifiedNotes,
  modifiedNotesError = null,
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
  /** The changed-notes read failed, in words to show: an empty list then
   * says nothing about the disk (#845). */
  modifiedNotesError?: string | null;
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

/** One of Home's two lists: the sidebar's own section head over the first
 * rows, the count being the whole list's, not the rows shown. */
function HomeList({
  label,
  rows,
  vaults,
  scope,
  empty,
  error = null,
}: {
  label: string;
  rows: HomeRow[];
  vaults: VaultSummary[];
  scope: VaultScope;
  empty: string;
  /** Why the rows could not be read, shown in place of both. */
  error?: string | null;
}) {
  // Narrowed to one Vault, every row is from it: the name on each row said
  // nothing and took the width the title needed, most of it on a phone (#844).
  const showVaultPrefix = vaults.length > 1 && scope === "all";
  const vaultNameOf = (vaultId: VaultId) =>
    vaults.find((vault) => vault.vault_id === vaultId)?.name ?? vaultId;
  return (
    <section className="home-list" aria-label={label}>
      <SideHead label={label} count={error ? undefined : rows.length} />
      {error || rows.length === 0 ? (
        <p className="home-empty">{error ?? empty}</p>
      ) : (
        <ul>
          {rows.slice(0, HOME_ROWS).map((row, index) => (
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
      {!error && rows.length > HOME_ROWS ? (
        <p className="home-more">
          The {HOME_ROWS} most recent of {rows.length}.
        </p>
      ) : null}
    </section>
  );
}
