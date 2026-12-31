import { useCallback, useEffect, useState } from "react";

import { getStoredScope, setStoredScope } from "../lib/storage";
import type { VaultId, VaultScope, VaultSummary } from "../types";
import { useVaultCollection, type VaultCollectionState } from "../vaults";

/**
 * Why a stored scope was dropped back to `"all"`: one sentence for the shared
 * notice strip. `id` changes on every fallback so a reader can show a second
 * notice that happens to read the same as the first.
 */
export type ScopeFallbackNotice = { id: number; message: string };

let nextFallbackId = 1;

/** Every mounted instance's setter, so a change made in one reaches them all.
 * Graph and Statistics hold their own copy, and used to go on showing the
 * scope they mounted with after the sidebar changed it, until a reload: the
 * breadcrumb said "Healthy / Graph" over a graph of all Vaults (#844). */
const scopeListeners = new Set<(next: VaultScope) => void>();

/**
 * The selected Vault scope, reconciled against the live collection. Persists
 * per browser across navigation and reloads via `lib/storage`'s
 * `getStoredScope`/`setStoredScope`. `setScope` is called by the sidebar
 * Scope zone (#138) on desktop and the mobile topbar's scope bottom sheet
 * (#145) below 920px — never both at once, since one replaces the other at
 * that breakpoint.
 *
 * A stored scope naming a Vault that has left the browsing list (disconnected,
 * paused, or enabled but unavailable) is never handed on: every collection
 * read under it would be refused, and at one enabled Vault there is no scope
 * chrome left to pick another (#335). Once the collection has answered, such
 * a scope reads as `"all"` in the same render, is written back as `"all"`, and
 * the third element carries the sentence saying why. Every mounted instance
 * does this for itself, so a page holding its own copy (Graph, Statistics)
 * never keeps reading the dead id either. The collection revision stream
 * re-renders every subscriber, so a Vault paused from Settings, another tab or
 * an MCP agent is caught on the revision that reports it.
 *
 * Nothing is judged while discovery is in flight or has failed, while the
 * registry needs recovery, or at zero enabled Vaults: an empty list in any of
 * those says nothing about whether the stored Vault still exists.
 *
 * The Vault collection itself — the list, the counts, the demo-mode posture,
 * and the revision stream that invalidates them — belongs to the collection
 * client in `../vaults` (#198), not here.
 */
export function useVaultScope(): [
  VaultScope,
  (next: VaultScope) => void,
  ScopeFallbackNotice | null,
] {
  const [storedScope, setScopeState] = useState<VaultScope>(() =>
    getStoredScope(),
  );
  const [notice, setNotice] = useState<ScopeFallbackNotice | null>(null);
  const collection = useVaultCollection();
  const fallback = scopeFallbackMessage(storedScope, collection);

  useEffect(() => {
    scopeListeners.add(setScopeState);
    return () => {
      scopeListeners.delete(setScopeState);
    };
  }, []);

  const setScope = useCallback((next: VaultScope) => {
    setStoredScope(next);
    for (const listener of scopeListeners) {
      listener(next);
    }
  }, []);

  useEffect(() => {
    if (fallback === null) {
      return;
    }
    setScope("all");
    setNotice({ id: nextFallbackId++, message: fallback });
  }, [fallback, setScope]);

  return [fallback === null ? storedScope : "all", setScope, notice];
}

/**
 * The sentence explaining why `scope` cannot be browsed any more, or `null`
 * when it can (or when the collection cannot yet say). Exported for tests.
 */
export function scopeFallbackMessage(
  scope: VaultScope,
  collection: Pick<
    VaultCollectionState,
    "readState" | "vaults" | "allVaults" | "unreadableVaults" | "recovery"
  >,
): string | null {
  if (
    scope === "all" ||
    collection.readState === "loading" ||
    collection.readState === "error" ||
    collection.recovery ||
    collection.vaults.length === 0
  ) {
    return null;
  }
  const browsing = collection.vaults.find((vault) => vault.vault_id === scope);
  if (browsing && browsing.activation !== "unavailable") {
    return null;
  }
  const known =
    browsing ?? collection.allVaults.find((vault) => vault.vault_id === scope);
  const fallbackTo = "so the explorer now shows All Vaults.";
  if (!known) {
    const locked = collection.unreadableVaults.find(
      (vault) => vault.vault_id === scope,
    );
    return locked
      ? `You can no longer read ${locked.name}, ${fallbackTo}`
      : `The Vault you were browsing was disconnected or is no longer shared with you, ${fallbackTo}`;
  }
  if (known.activation === "unavailable") {
    return `${known.name} is unavailable, ${fallbackTo}`;
  }
  return `${known.name} is paused, ${fallbackTo}`;
}

/**
 * The Vault a Vault-less action or a single-Vault page targets when there is
 * no chrome to ask: the open note's own Vault where one exists, else the
 * first enabled Vault in Vault-management order that takes notes, which one
 * shared for reading does not, else the first. Used both for a write with
 * no active note (creating one) and for pages that always show exactly one
 * Vault's data and have no note open to anchor on (Statistics). Superseded
 * once #114's Scope zone lets a person choose explicitly. Undefined only at
 * zero enabled Vaults.
 */
export function resolvePrimaryVaultId(
  activeNoteVaultId: VaultId | undefined,
  vaults: VaultSummary[],
): VaultId | undefined {
  return (
    activeNoteVaultId ??
    (vaults.find((vault) => vault.capabilities.mutate) ?? vaults[0])?.vault_id
  );
}
