import {
  EXPANDED_FOLDERS_KEY,
  EXPLORER_SCROLL_TOP_KEY,
  LAST_NOTE_BY_VAULT_KEY,
  LAST_NOTE_KEY,
  LEGACY_BROWSER_STATE_CLEARED_KEY,
  RECENT_NOTES_KEY,
  VAULT_SCOPE_KEY,
} from "../app/constants";
import type { RecentNote, VaultId, VaultScope } from "../types";

/**
 * Read one localStorage key, or `null` when storage is unavailable. WebKit
 * throws `SecurityError` from the `localStorage` accessor itself when the
 * user blocks site data, and a throw from a render-path read with nothing
 * above it is a blank page (#339). Every read on the boot path goes through
 * here, so the app degrades to its defaults instead.
 */
export function safeGetItem(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** Write one localStorage key, ignoring storage being unavailable: a
 * preference that cannot be remembered is still honoured for this visit. */
export function safeSetItem(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage failures (blocked site data, private mode, quota).
  }
}

/** Remove one localStorage key, ignoring storage being unavailable. */
export function safeRemoveItem(key: string): void {
  try {
    window.localStorage.removeItem(key);
  } catch {
    // Ignore storage failures (blocked site data, private mode).
  }
}

export function getStoredNumber(
  key: string,
  fallback: number,
  min: number,
  max: number,
): number {
  const raw = safeGetItem(key);
  const value = raw ? Number(raw) : fallback;
  if (Number.isNaN(value)) {
    return fallback;
  }
  return clamp(value, min, max);
}

export function getStoredRecentNotes(): RecentNote[] {
  try {
    const raw = window.localStorage.getItem(RECENT_NOTES_KEY);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw) as Partial<RecentNote>[];
    return parsed
      .filter(
        (item) =>
          typeof item.vaultId === "string" &&
          typeof item.slug === "string" &&
          typeof item.title === "string" &&
          typeof item.relativePath === "string" &&
          typeof item.viewedAt === "number",
      )
      .slice(0, 12)
      .map((item) => ({
        vaultId: item.vaultId as string,
        slug: item.slug as string,
        title: item.title as string,
        relativePath: item.relativePath as string,
        viewedAt: item.viewedAt as number,
      }));
  } catch {
    return [];
  }
}

/** The selected Vault scope (state/URL/storage only per #137 — no chrome
 * reads or writes this yet). Defaults to `"all"`, matching the design spec's
 * stated default; with no chrome to narrow it, every collection read runs
 * under `"all"` until a later slice adds the Scope zone. */
export function getStoredScope(): VaultScope {
  const raw = getStoredString(VAULT_SCOPE_KEY);
  return raw ?? "all";
}

export function setStoredScope(scope: VaultScope): void {
  try {
    window.localStorage.setItem(VAULT_SCOPE_KEY, scope);
  } catch {
    // Ignore storage failures (private mode, disabled storage).
  }
}

export function getStoredExpandedFolders(): Record<string, boolean> {
  try {
    const raw = window.localStorage.getItem(EXPANDED_FOLDERS_KEY);
    if (!raw) {
      return {};
    }
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const result: Record<string, boolean> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (key.length > 0 && typeof value === "boolean") {
        result[key] = value;
      }
    }
    return result;
  } catch {
    return {};
  }
}

/** The last note viewed, if any is stored and its shape still checks out.
 * Shared by App.tsx's landing redirect and the explorer accordion's landing
 * default (#142), which both need the same Vault without waiting on each
 * other's effects. */
export function getStoredLastNote(): { vaultId: string; slug: string } | null {
  const raw = getStoredString(LAST_NOTE_KEY);
  if (!raw) {
    return null;
  }
  try {
    const last = JSON.parse(raw) as { vaultId?: unknown; slug?: unknown };
    if (typeof last.vaultId !== "string" || typeof last.slug !== "string") {
      return null;
    }
    return { vaultId: last.vaultId, slug: last.slug };
  } catch {
    return null;
  }
}

/** Every Vault's last-viewed note, as `vaultId -> slug`, ignoring any entry
 * whose shape no longer checks out. Kept apart from `getStoredLastNote`'s
 * single landing note: that one answers "where was I", this one answers
 * "where was I in *this* Vault", which is what a scope switch needs. */
export function getStoredLastNotesByVault(): Record<VaultId, string> {
  const raw = getStoredString(LAST_NOTE_BY_VAULT_KEY);
  if (!raw) {
    return {};
  }
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const result: Record<VaultId, string> = {};
    for (const [vaultId, slug] of Object.entries(parsed)) {
      if (vaultId.length > 0 && typeof slug === "string" && slug.length > 0) {
        result[vaultId] = slug;
      }
    }
    return result;
  } catch {
    return {};
  }
}

/** The note `vaultId` was last left on, or null when that Vault has not been
 * read in this browser yet. */
export function getStoredLastNoteForVault(vaultId: VaultId): string | null {
  return getStoredLastNotesByVault()[vaultId] ?? null;
}

/** Record `slug` as the note `vaultId` was last left on. */
export function rememberLastNoteForVault(vaultId: VaultId, slug: string): void {
  const current = getStoredLastNotesByVault();
  if (current[vaultId] === slug) {
    return;
  }
  writeLastNotesByVault({ ...current, [vaultId]: slug });
}

/** Drop `slug` as the note `vaultId` was last left on, once the app deleted it
 * or gave it another address. Another note remembered there stays. */
export function forgetLastNoteForVault(vaultId: VaultId, slug: string): void {
  const { [vaultId]: remembered, ...others } = getStoredLastNotesByVault();
  if (remembered === slug) {
    writeLastNotesByVault(others);
  }
}

/** Drop the remembered note of every Vault that is no longer in the
 * collection. Same reasoning as `clearStoredLastNote`: a disconnected Vault
 * can only be restored into "Vault definition was not found", and without
 * this the map keeps one entry per Vault ever connected, forever. */
export function pruneStoredLastNotesByVault(knownVaultIds: VaultId[]): void {
  const current = getStoredLastNotesByVault();
  const known = new Set(knownVaultIds);
  const kept = Object.fromEntries(
    Object.entries(current).filter(([vaultId]) => known.has(vaultId)),
  );
  if (Object.keys(kept).length === Object.keys(current).length) {
    return;
  }
  writeLastNotesByVault(kept);
}

function writeLastNotesByVault(notes: Record<VaultId, string>): void {
  try {
    window.localStorage.setItem(LAST_NOTE_BY_VAULT_KEY, JSON.stringify(notes));
  } catch {
    // Ignore storage failures (private mode, disabled storage).
  }
}

/** Forget the stored landing note. Used when its Vault has left the
 * collection: restoring it would land the reader on "Vault definition was not
 * found" on every visit, with no way back to a working page but editing the
 * URL by hand. */
export function clearStoredLastNote(): void {
  try {
    window.localStorage.removeItem(LAST_NOTE_KEY);
  } catch {
    // Ignore storage failures (private mode, disabled storage).
  }
}

export function getStoredString(key: string): string | null {
  const raw = safeGetItem(key);
  if (!raw) {
    return null;
  }
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }

  const tagName = target.tagName.toLowerCase();
  return (
    tagName === "input" ||
    tagName === "textarea" ||
    tagName === "select" ||
    Boolean(target.isContentEditable)
  );
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function clampSidebarWidth(value: number): number {
  return clamp(value, 220, 420);
}

/**
 * One-time removal of browser state that named a note or folder from before
 * Vault qualification (#137): a bare slug or folder path cannot be trusted to
 * mean the same note or folder once notes are addressed by Vault + slug
 * rather than slug alone. Six Vault-agnostic preferences — theme, sidebar
 * width, the drawer's open state, Recent notes' collapsed state, the
 * touch-edit hint, and the stored bearer token — name neither and are left
 * untouched. Guarded by a persisted marker so a returning user's freshly
 * rebuilt state is never wiped again. Returns whether this call cleared
 * anything.
 */
export function clearLegacyNoteScopedBrowserState(): boolean {
  try {
    if (window.localStorage.getItem(LEGACY_BROWSER_STATE_CLEARED_KEY) === "1") {
      return false;
    }
    window.localStorage.removeItem(RECENT_NOTES_KEY);
    window.localStorage.removeItem(LAST_NOTE_KEY);
    window.localStorage.removeItem(EXPANDED_FOLDERS_KEY);
    window.localStorage.removeItem(EXPLORER_SCROLL_TOP_KEY);
    window.localStorage.setItem(LEGACY_BROWSER_STATE_CLEARED_KEY, "1");
    return true;
  } catch {
    return false;
  }
}
