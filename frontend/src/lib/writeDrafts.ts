/** Current note drafts, keyed by Vault and path (#627). */
const NOTE_DRAFT_PREFIX = "hatchdoor:draft:note-path:";
/** Earlier note drafts, keyed by slug: `<slug>` before #137, then
 * `<vaultId>:<slug>`. Neither is read as a note's draft any more; both are
 * swept into the held-draft store by `collectLegacyHeldDrafts`. */
const SLUG_DRAFT_PREFIX = "hatchdoor:draft:note:";

export type NoteDraft = {
  vaultId: string;
  /** The Vault-relative path of the note the draft was typed into, as the
   * note read reports it. */
  relativePath: string;
  content: string;
  baseContentHash: string;
  savedAt: number;
  /** Missing on a draft from Settings, or from before #1006. */
  writer?: DraftWriter;
};

/** Who typed a draft: one visit of a note, in one tab. Two tabs share the one
 * place a note's draft has, and this tells their drafts apart (#1006). */
export type DraftWriter = { tab: string; visit: number };

const TAB_KEY = "hatchdoor:draftTab";

/** The id a reload of this tab left, or a new one. It is stored only while the
 * page is away: a duplicated tab starts with a copy of what its original has
 * stored, and must not pass for it. */
function takeTabId(): string {
  try {
    const left = window.sessionStorage.getItem(TAB_KEY);
    window.sessionStorage.removeItem(TAB_KEY);
    if (left) return left;
  } catch {
    // With site data blocked every page load is a tab of its own.
  }
  // Not `crypto.randomUUID`, which a page served over plain HTTP does not have.
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

const thisTab = takeTabId();
window.addEventListener("pagehide", () => {
  try {
    window.sessionStorage.setItem(TAB_KEY, thisTab);
  } catch {
    // As above.
  }
});
// Back from the browser's page cache, with no new load.
window.addEventListener("pageshow", (event) => {
  if (event.persisted) takeTabId();
});

// Never the number of a visit before a reload, which the tab's id outlives.
let visits = Date.now();

export function newDraftWriter(): DraftWriter {
  visits += 1;
  return { tab: thisTab, visit: visits };
}

/** Keyed by Vault and Vault-relative path (#627). A slug is not a note's
 * identity: it moves to another file when a same-named note appears earlier in
 * path order (ADR-24), and a draft keyed by it was restored into, and
 * autosaved into, whichever note held the slug next. A path names one file. */
export function noteDraftKey(vaultId: string, relativePath: string): string {
  return `${NOTE_DRAFT_PREFIX}${vaultId}:${relativePath}`;
}

export function createDraftKey(): string {
  return "hatchdoor:draft:create";
}

/** A create dialog left half-filled. It carries no body: a note is created
 * empty and written in place, so the only thing a reload can lose is where the
 * note was going to go. `vaultId` is optional because a draft written before
 * the dialog picked a Vault has none. */
export type CreateDraft = {
  vaultId?: string;
  folder: string;
  name: string;
  savedAt: number;
};

export function loadCreateDraft(): CreateDraft | null {
  try {
    const raw = window.localStorage.getItem(createDraftKey());
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<CreateDraft>;
    if (
      typeof parsed.folder !== "string" ||
      typeof parsed.name !== "string" ||
      typeof parsed.savedAt !== "number"
    ) {
      return null;
    }
    return {
      vaultId: typeof parsed.vaultId === "string" ? parsed.vaultId : undefined,
      folder: parsed.folder,
      name: parsed.name,
      savedAt: parsed.savedAt,
    };
  } catch {
    return null;
  }
}

export function saveCreateDraft(draft: CreateDraft): void {
  try {
    window.localStorage.setItem(createDraftKey(), JSON.stringify(draft));
  } catch {
    // Storage can fail in private browsing or when quota is exceeded.
  }
}

export function clearCreateDraft(): void {
  try {
    window.localStorage.removeItem(createDraftKey());
  } catch {
    // Ignore storage failures.
  }
}

export function loadNoteDraft(
  vaultId: string,
  relativePath: string,
): NoteDraft | null {
  try {
    const raw = window.localStorage.getItem(
      noteDraftKey(vaultId, relativePath),
    );
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<NoteDraft>;
    if (
      typeof parsed.vaultId !== "string" ||
      typeof parsed.relativePath !== "string" ||
      typeof parsed.content !== "string" ||
      typeof parsed.baseContentHash !== "string" ||
      typeof parsed.savedAt !== "number"
    ) {
      return null;
    }
    if (parsed.vaultId !== vaultId || parsed.relativePath !== relativePath) {
      return null;
    }
    return {
      vaultId: parsed.vaultId,
      relativePath: parsed.relativePath,
      content: parsed.content,
      baseContentHash: parsed.baseContentHash,
      savedAt: parsed.savedAt,
      ...(typeof parsed.writer?.tab === "string" &&
      typeof parsed.writer.visit === "number"
        ? { writer: { tab: parsed.writer.tab, visit: parsed.writer.visit } }
        : {}),
    };
  } catch {
    return null;
  }
}

/** Text as the server stores a whole note it is sent: line endings as LF, and
 * one at the end when there is none. */
const asStored = (text: string) => {
  const lf = text.includes("\r") ? text.replace(/\r\n?/g, "\n") : text;
  return lf === "" || lf.endsWith("\n") ? lf : `${lf}\n`;
};

/** Whether a draft holds what a note holds, so that saving it would change
 * nothing but line endings. A textarea turns them all into LF by itself. */
export const isSameText = (draft: string, note: string) =>
  draft === note || asStored(draft) === asStored(note);

/** Whether a stored draft still is the copy `own`. The time and the text
 * together tell it from one another tab wrote. */
export const isSameCopy = (
  stored: NoteDraft | null,
  own: NoteDraft | null | undefined,
): boolean =>
  !!stored &&
  !!own &&
  stored.vaultId === own.vaultId &&
  stored.relativePath === own.relativePath &&
  stored.savedAt === own.savedAt &&
  stored.content === own.content;

/**
 * Write a note draft, reporting whether it actually landed.
 *
 * The boolean is the point (#330): with site data blocked, storage full, or a
 * browser set to clear on exit, a swallowed failure looks exactly like a
 * working store, and the editor goes on promising a safety net that does not
 * exist.
 *
 * The editor's debounced writer reports failure, and Settings checks the
 * result before discarding a restored held draft. Reload-latest and the
 * conflict-resolution callers still discard the result.
 *
 * A note has one place for its draft. A copy there that this write would erase
 * moves to Settings first: one based on another version of the note (#628), or
 * one another tab typed (#1006). `own` is the copy the caller wrote or brought
 * back itself, whoever typed it. A moved copy of a known writer has one entry
 * in Settings, and goes from there when that writer writes again, so two tabs
 * that keep typing leave one copy of each. `onHeld` tells the editor that a
 * copy was moved, after both storage writes succeed.
 */
export function saveNoteDraft(
  vaultId: string,
  relativePath: string,
  draft: NoteDraft,
  { own, onHeld }: { own?: NoteDraft | null; onHeld?: () => void } = {},
): boolean {
  try {
    let movedPrevious = false;
    const previous = loadNoteDraft(vaultId, relativePath);
    const callersOwn =
      isSameCopy(previous, own) ||
      (draft.writer !== undefined &&
        previous?.writer?.tab === draft.writer.tab);
    if (
      previous &&
      !isSameText(previous.content, draft.content) &&
      (!callersOwn || previous.baseContentHash !== draft.baseContentHash)
    ) {
      // Copied before the active slot is replaced; if storage refuses the
      // copy, the original stays intact and this write reports failure.
      const held =
        !callersOwn && previous.writer
          ? movedCopy(previous, previous.writer)
          : heldFromDraft(previous);
      if (!saveHeldDraft(held)) {
        return false;
      }
      movedPrevious = true;
    }
    window.localStorage.setItem(
      noteDraftKey(vaultId, relativePath),
      JSON.stringify({ ...draft, vaultId, relativePath }),
    );
    if (draft.writer) dropMovedCopy(vaultId, relativePath, draft.writer);
    if (movedPrevious) onHeld?.();
    return true;
  } catch {
    // Storage can fail in private browsing or when quota is exceeded.
    return false;
  }
}

/** What a key holds for a moment before its draft is removed, so that the other
 * tabs hear who removed it, and whether the vault has the text (#1006). */
type Removal = { goneBy: string; saved: boolean };

const removeSaying = (key: string, saved: boolean) => {
  if (window.localStorage.getItem(key) === null) return;
  const removal: Removal = { goneBy: thisTab, saved };
  try {
    window.localStorage.setItem(key, JSON.stringify(removal));
  } finally {
    window.localStorage.removeItem(key);
  }
};

/** Omit savedContent for an explicit discard or transfer, or for a copy the
 * caller knows it wrote itself and has saved newer text than (#990). An
 * ordinary save may otherwise remove only the copy of the text it wrote. With
 * `writer`, that writer's copy in Settings goes by the same rule (#1006). */
export function clearNoteDraft(
  vaultId: string,
  relativePath: string,
  savedContent?: string,
  writer?: DraftWriter,
): void {
  if (writer) dropMovedCopy(vaultId, relativePath, writer, savedContent);
  const saved = savedContent !== undefined;
  try {
    if (saved) {
      const stored = loadNoteDraft(vaultId, relativePath);
      if (!stored || !isSameText(stored.content, savedContent)) return;
    }
    removeSaying(noteDraftKey(vaultId, relativePath), saved);
  } catch {
    // Ignore storage failures.
  }
}

/**
 * Remove note drafts older than `maxAgeMs`. Drafts are only meant to bridge an
 * interrupted edit; without pruning they accumulate in localStorage forever.
 * Returns the number of drafts removed.
 */
export function pruneNoteDrafts(
  maxAgeMs: number,
  now: number = Date.now(),
): number {
  let removed = 0;
  try {
    const staleKeys: string[] = [];
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (
        !key ||
        !(
          key.startsWith(NOTE_DRAFT_PREFIX) || key.startsWith(SLUG_DRAFT_PREFIX)
        )
      ) {
        continue;
      }
      const raw = window.localStorage.getItem(key);
      let savedAt: unknown;
      try {
        savedAt = raw ? (JSON.parse(raw) as Partial<NoteDraft>).savedAt : null;
      } catch {
        savedAt = null;
      }
      if (typeof savedAt !== "number" || now - savedAt > maxAgeMs) {
        staleKeys.push(key);
      }
    }
    for (const key of staleKeys) {
      window.localStorage.removeItem(key);
      removed += 1;
    }
  } catch {
    // Ignore storage failures.
  }
  return removed;
}

/**
 * A note draft that cannot be trusted to mean the note it would be restored
 * into. A pre-#137 draft was keyed by slug alone, so it names no Vault; a
 * draft from #137 to #627 was keyed by Vault and slug, and a slug moves to
 * another file when a same-named note appears earlier in path order (ADR-24).
 * The standalone create draft has never carried a Vault at all. All of them
 * move here for explicit recovery rather than being silently reused. Held
 * drafts never age out: `discardHeldDraft` deletes one, and `dropMovedCopy`
 * the copy another tab moved here, once its own writer is done with it.
 */
export type HeldNoteDraft = {
  id: string;
  kind: "note";
  slug: string;
  /** Set when the draft was held by path (#627): the Vault-relative path of
   * the file it was typed into. Restore looks that path up, never `slug`. */
  relativePath?: string;
  content: string;
  baseContentHash: string;
  savedAt: number;
};

export type HeldCreateDraft = {
  id: string;
  kind: "create";
  folder: string;
  name: string;
  content: string;
  savedAt: number;
};

export type HeldDraft = HeldNoteDraft | HeldCreateDraft;

const HELD_DRAFT_PREFIX = "hatchdoor:heldDraft:";

function heldDraftKey(id: string): string {
  return `${HELD_DRAFT_PREFIX}${id}`;
}

const heldListeners = new Set<() => void>();
const tellHeldListeners = () => {
  for (const listener of [...heldListeners]) listener();
};

/** Hear of the held drafts changing while the caller is on screen: the page of
 * a deleted note holds its text as it goes away, after the next page has
 * already read the list (#974), and another tab moves a draft here or takes
 * its own back (#1006). Returns the unsubscribe. */
export function onDraftHeld(listener: () => void): () => void {
  // The browser tells a tab only of what the others stored. No key means that
  // everything was cleared.
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key.startsWith(HELD_DRAFT_PREFIX)) {
      listener();
    }
  };
  heldListeners.add(listener);
  window.addEventListener("storage", onStorage);
  return () => {
    heldListeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Where the ids start of a writer's draft that another tab moved to Settings
 * (#1006). There is one at a time; the time that ends the id keeps Settings from
 * discarding a newer text than the one it showed. */
const movedCopyPrefix = (
  vaultId: string,
  relativePath: string,
  writer: DraftWriter,
) => `note-path:${vaultId}:${relativePath}:tab:${writer.tab}:${writer.visit}:`;

const movedCopy = (draft: NoteDraft, writer: DraftWriter): HeldNoteDraft =>
  heldFromDraft(
    draft,
    movedCopyPrefix(draft.vaultId, draft.relativePath, writer) + draft.savedAt,
  );

/** A note draft as Settings lists it. The id carries the time unless one is
 * given, so holding the same path twice keeps both. */
const heldFromDraft = (
  draft: NoteDraft,
  id = `note-path:${draft.vaultId}:${draft.relativePath}:${draft.savedAt}`,
): HeldNoteDraft => ({
  id,
  kind: "note",
  slug: draft.relativePath,
  relativePath: draft.relativePath,
  content: draft.content,
  baseContentHash: draft.baseContentHash,
  savedAt: draft.savedAt,
});

/** Forget the copy of `writer`'s draft that another tab moved to Settings
 * (#1006): the writer has typed on, saved it, or thrown it away. With
 * `savedContent`, only a copy of that text. */
export function dropMovedCopy(
  vaultId: string,
  relativePath: string,
  writer: DraftWriter,
  savedContent?: string,
): void {
  const prefix = movedCopyPrefix(vaultId, relativePath, writer);
  const done = listHeldDrafts().filter(
    (held) =>
      held.id.startsWith(prefix) &&
      (savedContent === undefined || isSameText(held.content, savedContent)),
  );
  try {
    for (const { id } of done) {
      removeSaying(heldDraftKey(id), savedContent !== undefined);
    }
  } catch {
    // Ignore storage failures.
  }
  if (done.length > 0) tellHeldListeners();
}

/** Whether the draft landed. */
function saveHeldDraft(draft: HeldDraft): boolean {
  try {
    window.localStorage.setItem(heldDraftKey(draft.id), JSON.stringify(draft));
  } catch {
    // Storage can fail in private browsing or when quota is exceeded.
    return false;
  }
  tellHeldListeners();
  return true;
}

/** Every held draft, most recently typed first. Malformed entries are skipped. */
export function listHeldDrafts(): HeldDraft[] {
  const drafts: HeldDraft[] = [];
  try {
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (!key || !key.startsWith(HELD_DRAFT_PREFIX)) {
        continue;
      }
      const raw = window.localStorage.getItem(key);
      if (!raw) {
        continue;
      }
      try {
        const parsed = JSON.parse(raw) as Partial<HeldDraft>;
        if (
          parsed.kind === "note" &&
          typeof parsed.id === "string" &&
          typeof parsed.slug === "string" &&
          typeof parsed.content === "string" &&
          typeof parsed.baseContentHash === "string" &&
          typeof parsed.savedAt === "number"
        ) {
          drafts.push({
            id: parsed.id,
            kind: "note",
            slug: parsed.slug,
            ...(typeof parsed.relativePath === "string"
              ? { relativePath: parsed.relativePath }
              : {}),
            content: parsed.content,
            baseContentHash: parsed.baseContentHash,
            savedAt: parsed.savedAt,
          });
        } else if (
          parsed.kind === "create" &&
          typeof parsed.id === "string" &&
          typeof parsed.folder === "string" &&
          typeof parsed.name === "string" &&
          typeof parsed.content === "string" &&
          typeof parsed.savedAt === "number"
        ) {
          drafts.push({
            id: parsed.id,
            kind: "create",
            folder: parsed.folder,
            name: parsed.name,
            content: parsed.content,
            savedAt: parsed.savedAt,
          });
        }
      } catch {
        // Skip malformed entries.
      }
    }
  } catch {
    return [];
  }
  return drafts.sort((a, b) => b.savedAt - a.savedAt);
}

/**
 * Move one note's path-keyed draft into the held-draft store (#627), for a
 * note page about to open another file at the same address. The file the
 * draft was typed into may be gone or moved, and no page will look for it
 * under its old path, so it goes where Settings lists it for explicit
 * recovery. The held entry carries the old path as `relativePath`: restore
 * looks that exact path up and, finding no note there, offers to create one
 * at it. Its `slug` holds the same path, only for display. Returns whether a
 * draft was held; one that storage would not take stays where it was (#974).
 */
export function holdNoteDraft(vaultId: string, relativePath: string): boolean {
  const draft = loadNoteDraft(vaultId, relativePath);
  if (!draft) {
    return false;
  }
  if (!saveHeldDraft(heldFromDraft(draft))) {
    return false;
  }
  clearNoteDraft(vaultId, relativePath);
  return true;
}

/**
 * Keep a draft that another tab erased while this page still shows the text
 * (#1006): that tab had brought it back as its own, and then typed on in it or
 * threw it away. A draft typed in this tab goes back in the note's place when
 * that is free; any other goes to Settings, under the page's `writer`, where no
 * page brings it back unasked. Nothing is kept of a draft that was saved, or
 * that the tab it was typed in replaced or threw away itself. `own` gives the
 * draft the page shows, whoever typed it; `onKept` hears when it went to
 * Settings. Returns the unsubscribe.
 */
export function guardDraft(
  writer: DraftWriter,
  own: () => NoteDraft | null,
  onKept: () => void,
): () => void {
  const onStorage = (event: StorageEvent) => {
    const draft = own();
    if (!draft || !event.key || !event.oldValue || !event.newValue) return;
    const { vaultId, relativePath, content } = draft;
    const slot = noteDraftKey(vaultId, relativePath);
    const heldHere = `note-path:${vaultId}:${relativePath}:`;
    if (event.key !== slot && !event.key.startsWith(heldDraftKey(heldHere))) {
      return;
    }
    const isText = (other: { content?: string } | null) =>
      typeof other?.content === "string" && isSameText(other.content, content);
    try {
      if (!isText(JSON.parse(event.oldValue) as Partial<NoteDraft>)) return;
      const now = JSON.parse(event.newValue) as Partial<NoteDraft & Removal>;
      const by = now.goneBy ?? now.writer?.tab;
      if (now.saved || (by !== undefined && by === draft.writer?.tab)) return;
      const stored = loadNoteDraft(vaultId, relativePath);
      if (
        isText(stored) ||
        listHeldDrafts().some(
          (held) => held.id.startsWith(heldHere) && isText(held),
        )
      ) {
        return;
      }
      if (!stored && draft.writer?.tab === writer.tab) {
        window.localStorage.setItem(slot, JSON.stringify(draft));
      } else if (saveHeldDraft(movedCopy(draft, writer))) {
        onKept();
      }
    } catch {
      // Ignore storage failures.
    }
  };
  window.addEventListener("storage", onStorage);
  return () => window.removeEventListener("storage", onStorage);
}

export function discardHeldDraft(id: string): void {
  try {
    window.localStorage.removeItem(heldDraftKey(id));
  } catch {
    // Ignore storage failures.
  }
}

/**
 * Sweep slug-keyed note drafts into the held-draft store: every key under
 * `hatchdoor:draft:note:`, whether pre-#137 (`<slug>`) or Vault-qualified
 * (`<vaultId>:<slug>`). Current drafts live under `hatchdoor:draft:note-path:`
 * and are never touched. The standalone create draft has no Vault-qualified
 * form to compare against, so any existing one is legacy by definition.
 *
 * Idempotent and safe to call unconditionally: every source key this moves is
 * deleted as part of the move, so a second call finds nothing left to do.
 * Called once, synchronously, before the app ever renders (`main.tsx`), so
 * every component's first read of `listHeldDrafts` already reflects it.
 *
 * Two-phase, like `pruneNoteDrafts` above, and for the same reason (#330): a
 * storage area is enumerated by index over an implementation-defined order,
 * and writing a new key into it mid-loop can reorder or shift the entries
 * behind the cursor. Nothing is written until every key has been read, so the
 * count of legacy drafts cannot change what is found.
 */
export function collectLegacyHeldDrafts(): HeldDraft[] {
  try {
    const staleKeys: string[] = [];
    const legacyRaw: string[] = [];
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (!key || !key.startsWith(SLUG_DRAFT_PREFIX)) {
        continue;
      }
      staleKeys.push(key);
      const raw = window.localStorage.getItem(key);
      if (raw) {
        legacyRaw.push(raw);
      }
    }
    for (const raw of legacyRaw) {
      try {
        const parsed = JSON.parse(raw) as {
          vaultId?: unknown;
          slug?: unknown;
          content?: unknown;
          baseContentHash?: unknown;
          savedAt?: unknown;
        };
        if (
          typeof parsed.slug === "string" &&
          typeof parsed.content === "string" &&
          typeof parsed.baseContentHash === "string" &&
          typeof parsed.savedAt === "number"
        ) {
          // Two Vaults can each have held a draft under the same slug.
          const vaultPart =
            typeof parsed.vaultId === "string" ? `${parsed.vaultId}:` : "";
          saveHeldDraft({
            id: `note:${vaultPart}${parsed.slug}`,
            kind: "note",
            slug: parsed.slug,
            content: parsed.content,
            baseContentHash: parsed.baseContentHash,
            savedAt: parsed.savedAt,
          });
        }
      } catch {
        // Drop malformed legacy entries without holding them.
      }
    }
    for (const key of staleKeys) {
      window.localStorage.removeItem(key);
    }

    const legacyCreateDraft = loadCreateDraft();
    if (legacyCreateDraft) {
      // A create draft written before the dialog dropped its content box may
      // still hold a typed body. `loadCreateDraft` no longer returns one, so
      // it is read straight off the stored entry rather than lost on the way
      // into the held store.
      let content = "";
      try {
        const raw = window.localStorage.getItem(createDraftKey());
        const parsed = raw ? (JSON.parse(raw) as { content?: unknown }) : null;
        if (typeof parsed?.content === "string") {
          content = parsed.content;
        }
      } catch {
        // Keep the folder and name; an unreadable body holds as empty.
      }
      saveHeldDraft({
        id: "create",
        kind: "create",
        folder: legacyCreateDraft.folder,
        name: legacyCreateDraft.name,
        content,
        savedAt: legacyCreateDraft.savedAt,
      });
      window.localStorage.removeItem(createDraftKey());
    }
  } catch {
    // Ignore storage failures.
  }
  return listHeldDrafts();
}
