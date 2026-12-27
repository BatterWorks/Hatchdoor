import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useVaultCollection } from "../vaults";
import { ReadFailure, readJson } from "../api/apiError";
import { collectFolderPaths } from "../lib/folderPaths";
import { flattenNoteCandidates } from "../lib/noteCandidates";
import { isExplorerTreeEqual } from "../lib/stateCompare";
import { missingVaultNames } from "../lib/vaultParticipants";
import { attributeVaultTree } from "../lib/vaultTrees";
import type {
  ExplorerFolder,
  ModifiedNote,
  RecentNotesProjection,
  VaultReadProjection,
  VaultId,
  VaultScope,
  VaultTree,
  WireVaultTree,
} from "../types";

/** How many changed notes the first `/recent` read of a scope asks for: the
 * most the sidebar shows, newest first across every Vault in scope with no
 * per-Vault share (#341). Home shows fewer until its list is grown, and the
 * answer carries the total both of them count from (#850). */
export const CHANGED_NOTES_IN_SIDEBAR = 15;

/** Merges every participating Vault's tree into the one `ExplorerFolder`
 * shape narrowed-scope (and single-Vault-instance) explorer rendering uses,
 * unchanged — byte-identical to today. The per-Vault accordion under `all`
 * (#142) renders each Vault's own tree from `vaultTrees` instead, so this
 * merge is never asked to stand in for that grouping. */
function mergeVaultTrees(vaultTrees: VaultTree[]): ExplorerFolder | null {
  if (vaultTrees.length === 0) {
    return null;
  }
  if (vaultTrees.length === 1) {
    return vaultTrees[0].tree;
  }
  return {
    name: "Vaults",
    folders: vaultTrees.flatMap((vaultTree) => vaultTree.tree.folders),
    notes: vaultTrees.flatMap((vaultTree) => vaultTree.tree.notes),
    files: vaultTrees.flatMap((vaultTree) => vaultTree.tree.files ?? []),
  };
}

type ScopeRead = { scope: VaultScope; controller: AbortController };

/** The signal a read for `scope` must carry, or `null` when `scope` has
 * already been superseded and the read should not start at all. */
function scopeReadSignal(
  ref: { current: ScopeRead | null },
  scope: VaultScope,
): AbortSignal | null {
  if (ref.current === null) {
    // Before the scope effect has run there is nothing to supersede yet.
    ref.current = { scope, controller: new AbortController() };
  }
  return ref.current.scope === scope ? ref.current.controller.signal : null;
}

/**
 * Owns the vault explorer tree and its live-refresh machinery for the given
 * scope: initial load, and reload whenever the collection client's revision
 * moves. The `vault-collection-revision` subscription itself belongs to the
 * collection client (#198) — one stream for the whole app, so the tree and
 * every other surface invalidate on the same event rather than each opening
 * their own. Also derives the folder-path and note-candidate lists the shell
 * and dialogs consume.
 *
 * `rowsWanted` is how many changed notes Home wants on screen, on the visit
 * named by `visit`. Wanting more than the last read held reads the list again
 * from the top at the new length, so one answer is always one consistent list
 * (#850).
 */
export function useVaultTree(scope: VaultScope, rowsWanted = 0, visit = "") {
  const [tree, setTree] = useState<ExplorerFolder | null>(null);
  const [vaultTrees, setVaultTrees] = useState<VaultTree[]>([]);
  const [loadingTree, setLoadingTree] = useState(true);
  const [treeError, setTreeError] = useState<string | null>(null);
  const [treePartial, setTreePartial] = useState(false);
  const [treeMissingVaults, setTreeMissingVaults] = useState<string[]>([]);
  const [modifiedNotes, setModifiedNotes] = useState<ModifiedNote[]>([]);
  const [modifiedNotesTotal, setModifiedNotesTotal] = useState(0);
  const [modifiedNotesPartial, setModifiedNotesPartial] = useState(false);
  const [modifiedNotesMissingVaults, setModifiedNotesMissingVaults] = useState<
    string[]
  >([]);
  const [modifiedNotesError, setModifiedNotesError] = useState<string | null>(
    null,
  );
  const [moreModifiedNotesError, setMoreModifiedNotesError] = useState<
    string | null
  >(null);
  const { revision: vaultRevision } = useVaultCollection();
  // The collection revision the loaded tree reflects, taken from the
  // projection envelope rather than assumed. `loadInFlightRef` holds the load
  // that has not answered yet, because the revision the collection client
  // publishes on load arrives while the very first tree read is still open:
  // without waiting for it there is nothing to compare against, and the tree
  // and the recent list are each fetched a second time on every page load.
  const loadedRevisionRef = useRef<number | null>(null);
  const loadInFlightRef = useRef<Promise<void> | null>(null);
  // Every read made for the current scope carries this controller's signal,
  // whoever started it (the scope effect, a revision bump, a Retry), and a
  // scope change aborts it. A wide `all` read is the slow one, so without
  // this it routinely answered after the narrowed read that replaced it and
  // put every Vault's folders under the narrowed Vault's header (#334). The
  // scope is kept beside it so a read started from a closure over the old
  // scope (the recent read queued behind a superseded tree read) never
  // borrows the new scope's signal.
  const scopeReadRef = useRef<ScopeRead | null>(null);
  // Within one scope, two reads can still overlap (a revision bump while a
  // Retry is open). Only the newest one started may write.
  const treeRequestRef = useRef(0);
  const recentRequestRef = useRef(0);
  // How many changed notes the last answer was asked for, and how many Home
  // wants now. A read asks for the greater, so within a scope a refresh keeps
  // the length the reader grew Home's list to (#850).
  const recentHeldRef = useRef(CHANGED_NOTES_IN_SIDEBAR);
  const recentWantedRef = useRef(rowsWanted);
  // Whether this scope's list has been asked for, and whether the rows held
  // are this scope's.
  const recentAskedRef = useRef(false);
  const recentLoadedRef = useRef(false);
  // Where the newest refresh stands. A read for more rows replaces an open
  // one; when it then fails, the refresh was "missed", and the next visit to
  // ask reads again rather than trusting the rows held.
  const recentRefreshRef = useRef<"read" | "reading" | "missed">("read");

  const loadTree = useCallback(async () => {
    const signal = scopeReadSignal(scopeReadRef, scope);
    if (signal === null) {
      return;
    }
    const request = ++treeRequestRef.current;
    const isCurrent = () =>
      !signal.aborted && request === treeRequestRef.current;
    setTreeError(null);
    try {
      const projection = await readJson<VaultReadProjection<WireVaultTree[]>>(
        `/api/v1/vaults/${encodeURIComponent(scope)}/tree`,
        "Failed loading tree",
        { signal },
      );
      if (!isCurrent()) {
        return;
      }
      // Notes arrive without a vault ID; the tree they hang from carries it
      // (#192). Stamping them here is the last point at which the grouping is
      // still intact — everything below merges or flattens the trees.
      loadedRevisionRef.current = projection.collection_revision;
      const trees = projection.data.map(attributeVaultTree);
      const nextTree = mergeVaultTrees(trees);
      setTree((prev) =>
        isExplorerTreeEqual(prev, nextTree) ? prev : nextTree,
      );
      setVaultTrees(trees);
      setTreePartial(projection.partial);
      setTreeMissingVaults(missingVaultNames(projection.participants));
    } catch (err) {
      if (!isCurrent()) {
        return;
      }
      // Nothing has loaded for this scope yet, so a tree still held is the
      // previous scope's: left up, it hid the failure and passed for this
      // scope's own (#845).
      if (loadedRevisionRef.current === null) {
        setTree(null);
        setVaultTrees([]);
        setTreePartial(false);
        setTreeMissingVaults([]);
      }
      setTreeError(
        err instanceof Error ? err.message : "Unknown tree loading error",
      );
    }
  }, [scope]);

  const readModifiedNotes = useCallback(
    async (growing: boolean) => {
      const signal = scopeReadSignal(scopeReadRef, scope);
      if (signal === null) {
        return;
      }
      const request = ++recentRequestRef.current;
      const isCurrent = () =>
        !signal.aborted && request === recentRequestRef.current;
      const limit = Math.max(recentHeldRef.current, recentWantedRef.current);
      recentAskedRef.current = true;
      if (!growing) {
        recentRefreshRef.current = "reading";
      }
      setMoreModifiedNotesError(null);
      try {
        const params = new URLSearchParams({
          limit: String(limit),
        });
        const projection = await readJson<RecentNotesProjection>(
          `/api/v1/vaults/${encodeURIComponent(scope)}/recent?${params.toString()}`,
          "Failed loading modified notes",
          { signal },
        );
        if (!isCurrent()) {
          return;
        }
        recentHeldRef.current = limit;
        recentRefreshRef.current = "read";
        recentLoadedRef.current = true;
        setModifiedNotes(projection.data);
        setModifiedNotesTotal(projection.total);
        setModifiedNotesPartial(projection.partial);
        setModifiedNotesMissingVaults(
          missingVaultNames(projection.participants),
        );
        setModifiedNotesError(null);
      } catch (err) {
        if (!isCurrent()) {
          return;
        }
        // The list sits beside the explorer, which already says the server is
        // away, so it only says what that means for the list (#845).
        const said =
          err instanceof ReadFailure && !err.serverAway ? err.message : null;
        // Home wants more rows than are held, whichever read was to bring
        // them. The ones on screen stay, there are only no more of them.
        if (
          recentLoadedRef.current &&
          recentWantedRef.current > recentHeldRef.current
        ) {
          if (recentRefreshRef.current === "reading") {
            recentRefreshRef.current = "missed";
          }
          setMoreModifiedNotesError(said ?? "Could not load more notes.");
          return;
        }
        // A read that never happened is not a quiet collection: keep it apart
        // from the empty answer so the panel can say it failed.
        recentLoadedRef.current = false;
        recentRefreshRef.current = "read";
        setModifiedNotes([]);
        setModifiedNotesTotal(0);
        setModifiedNotesPartial(false);
        setModifiedNotesMissingVaults([]);
        setModifiedNotesError(said ?? "Could not check for changed notes.");
      }
    },
    [scope],
  );
  const loadModifiedNotes = useCallback(
    () => readModifiedNotes(false),
    [readModifiedNotes],
  );
  const loadMoreModifiedNotes = useCallback(
    () => readModifiedNotes(true),
    [readModifiedNotes],
  );

  const loadTreeAndRecent = useCallback(async () => {
    const running = (async () => {
      await loadTree();
      await loadModifiedNotes();
    })();
    loadInFlightRef.current = running;
    try {
      await running;
    } finally {
      if (loadInFlightRef.current === running) {
        loadInFlightRef.current = null;
      }
    }
  }, [loadModifiedNotes, loadTree]);

  useEffect(() => {
    const controller = new AbortController();
    scopeReadRef.current = { scope, controller };
    loadedRevisionRef.current = null;
    recentHeldRef.current = CHANGED_NOTES_IN_SIDEBAR;
    recentAskedRef.current = false;
    recentLoadedRef.current = false;
    void (async () => {
      setLoadingTree(true);
      await loadTreeAndRecent();
      if (!controller.signal.aborted) {
        setLoadingTree(false);
      }
    })();
    return () => controller.abort();
  }, [loadTreeAndRecent, scope]);

  // After the scope effect, which puts the held length back to the first
  // read's. `visit` is here so that a visit wanting a length that failed on an
  // earlier one asks for it again.
  useEffect(() => {
    recentWantedRef.current = rowsWanted;
    // Before the scope's first read there is nothing to add to: that read is
    // still to come, and will ask for this many.
    if (
      recentAskedRef.current &&
      (rowsWanted > recentHeldRef.current ||
        recentRefreshRef.current === "missed")
    ) {
      void loadMoreModifiedNotes();
    }
  }, [rowsWanted, visit, loadMoreModifiedNotes]);

  useEffect(() => {
    if (vaultRevision === null) {
      return;
    }

    void (async () => {
      // A read already open may be about to answer at exactly this revision.
      await loadInFlightRef.current;
      if (loadedRevisionRef.current === vaultRevision) {
        return;
      }
      await loadTreeAndRecent();
    })();
  }, [loadTreeAndRecent, vaultRevision]);

  // Folder lists stay separated by Vault. Flattening the merged tree instead
  // produced one list in which "Projects" could mean a different Vault's
  // folder than the one the writer was looking at, while the target Vault was
  // being decided somewhere else entirely.
  const folderPathsByVault = useMemo(() => {
    const byVault: Record<VaultId, string[]> = {};
    for (const vaultTree of vaultTrees) {
      byVault[vaultTree.vault_id] = collectFolderPaths(vaultTree.tree);
    }
    return byVault;
  }, [vaultTrees]);
  const noteCandidates = useMemo(() => flattenNoteCandidates(tree), [tree]);

  return {
    tree,
    vaultTrees,
    loadingTree,
    treeError,
    treePartial,
    treeMissingVaults,
    modifiedNotes,
    modifiedNotesTotal,
    modifiedNotesPartial,
    modifiedNotesMissingVaults,
    modifiedNotesError,
    moreModifiedNotesError,
    vaultRevision,
    folderPathsByVault,
    noteCandidates,
    loadTree,
    loadModifiedNotes,
    loadMoreModifiedNotes,
  };
}
