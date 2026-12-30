import { Link, NavLink } from "react-router-dom";

import type { HomeLinkState } from "../hooks/useChangedRows";
import { CHANGED_NOTES_IN_SIDEBAR } from "../hooks/useVaultTree";
import { describeMissingVaults } from "../lib/vaultParticipants";
import { SideHead } from "./Explorer";
import { StateBlock, VaultPrefix } from "./ui";
import type { ModifiedNote, VaultScope, VaultSummary } from "../types";

/**
 * Notes that changed on disk: a folding section at the top of the explorer's
 * list, in the same shape as Recently viewed (#530). It used to be a panel a
 * rail toggle opened, which paired a button with a list far from it once the
 * rail moved to the footer.
 *
 * Deliberately **not** a notification badge yet. The design calls for a count
 * of changes that arrived from outside this browser — MCP agents, git sync,
 * another device — so that it means "something happened behind my back". The
 * data to do that does not exist: the SSE stream only bumps a revision counter
 * and carries no per-note detail, and `/api/v1/vaults/{scope}/recent` cannot
 * tell your own edit from an agent's.
 *
 * Shipping a count off the wrong data would be worse than shipping none, since
 * it would tick up every time you saved a note yourself. So this lists the
 * changes without claiming any of them are news.
 */
export function ChangesPanel({
  notes,
  total,
  moreLinkState,
  onNavigate,
  vaults,
  scope,
  partial,
  missingVaultNames,
  error = null,
  onRetry,
  collapsed,
  onToggleCollapsed,
}: {
  notes: ModifiedNote[];
  /** Every note in the Vaults that answered; `notes` is the first of them. */
  total: number;
  /** What the link to the rest hands Home, so its list opens grown. */
  moreLinkState: HomeLinkState;
  onNavigate: () => void;
  vaults: VaultSummary[];
  scope: VaultScope;
  /** Whether at least one Vault this read asked did not answer fresh
   * (#141). Never a banner: results still render in the API's own ranking,
   * and only the empty case changes shape. */
  partial: boolean;
  missingVaultNames: string[];
  /** The read itself failed (#334). Rendered as a failure, never as the
   * empty "nothing has changed" state it used to collapse into. */
  error?: string | null;
  onRetry?: () => void;
  /** Folded shows the head alone: its count still says how many changed. */
  collapsed: boolean;
  onToggleCollapsed: () => void;
}) {
  // Newest first, the rest behind a link to Home's list, which grows (#850).
  const visible = notes.slice(0, CHANGED_NOTES_IN_SIDEBAR);
  const overflow = total - visible.length;
  // Provenance only where the list can actually span Vaults (#140).
  const showVaultPrefix = scope === "all" && vaults.length > 1;
  // Only a Vault that did not answer is worth a sentence. A read whose only
  // non-fresh Vaults are stale reads like a complete one: they answered, and
  // their own status line already says "stale" (#585).
  const missingSentence =
    partial && missingVaultNames.length > 0
      ? describeMissingVaults(missingVaultNames)
      : null;

  return (
    <section
      className="explorer-changes"
      id="explorer-changes-panel"
      aria-label="Recently changed notes"
    >
      {/* Labelled like every other section in the pane; an unlabelled list of
          notes appearing above Recently viewed reads as part of it. */}
      <SideHead
        label="Changed on disk"
        count={error ? undefined : total}
        collapsible
        open={!collapsed}
        controls="explorer-changes-list"
        onToggle={onToggleCollapsed}
      />
      {collapsed ? null : error ? (
        <StateBlock
          tone="error"
          title="Could Not Load"
          description={error}
          actionLabel={onRetry ? "Retry" : undefined}
          onAction={onRetry}
        />
      ) : notes.length === 0 ? (
        missingSentence ? (
          // Nothing usable: the documented error block replaces the empty
          // shell entirely rather than sitting under it. "Nothing has
          // changed" would be a lie when some Vaults never answered.
          <StateBlock
            tone="error"
            title="Nothing Found"
            description={missingSentence}
          />
        ) : (
          <p className="explorer-changes-empty">
            Nothing has changed on disk yet.
          </p>
        )
      ) : (
        <>
          <ul id="explorer-changes-list" className="tree root-tree">
            {visible.map((note, index) => (
              <li key={`${note.vault_id}-${note.slug}`} className="note-item">
                {/* No active-note class: that highlight is canonical in the
                    tree only, which is what removed the multi-highlight bug. */}
                <NavLink
                  className="note-link"
                  to={`/v/${encodeURIComponent(note.vault_id)}/n/${note.slug}`}
                  onClick={onNavigate}
                  title={`${note.relative_path}.md`}
                >
                  <span className="idx" aria-hidden="true">
                    {String(index + 1).padStart(3, "0")}
                  </span>
                  {showVaultPrefix ? (
                    <VaultPrefix
                      name={
                        vaults.find((vault) => vault.vault_id === note.vault_id)
                          ?.name ?? note.vault_id
                      }
                    />
                  ) : null}
                  <span className="note-label">{note.title}</span>
                </NavLink>
              </li>
            ))}
          </ul>
          {overflow > 0 ? (
            <Link
              className="explorer-changes-more"
              to="/"
              state={moreLinkState}
              title="See more of them on Home"
              onClick={onNavigate}
            >
              and {overflow} more
            </Link>
          ) : null}
          {/* Ranking is unchanged by partiality; this trailing line is the
              only thing that changes (#141). */}
          {missingSentence ? (
            <p className="explorer-changes-partial">{missingSentence}</p>
          ) : null}
        </>
      )}
    </section>
  );
}
