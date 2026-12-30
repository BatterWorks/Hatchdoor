import { appPerson } from "./appPerson";

/** Current note drafts, keyed by Vault and path (#627). */
const NOTE_DRAFT = "draft:note-path:";
/** The one half-filled new note. */
const CREATE_DRAFT = "draft:create";
const HELD_DRAFT = "heldDraft:";
/** Earlier note drafts, keyed by slug: `<slug>` before #137, then
 * `<vaultId>:<slug>`. Neither is read as a note's draft any more; both are
 * swept into the held-draft store by `collectLegacyHeldDrafts`. */
const SLUG_DRAFT = "draft:note:";

/** The key of one person's drafts (#1062). The person is part of it, so nobody
 * reads, lists, replaces or removes another's. A key without one is from
 * before that, or from a page that did not know its person yet, and
 * `claimDrafts` gives it one. */
const keyOf = (rest: string, person = appPerson()): string =>
  person === null ? `hatchdoor:${rest}` : `hatchdoor:person:${person}:${rest}`;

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

// Made anew by every page load, so a duplicated tab gets its own. Not
// `crypto.randomUUID`, which a page served over plain HTTP does not have.
const TAB = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
let visits = 0;

export function newDraftWriter(): DraftWriter {
  visits += 1;
  return { tab: TAB, visit: visits };
}

/** Keyed by Vault and Vault-relative path (#627). A slug is not a note's
 * identity: it moves to another file when a same-named note appears earlier in
 * path order (ADR-24), and a draft keyed by it was restored into, and
 * autosaved into, whichever note held the slug next. A path names one file. */
export function noteDraftKey(vaultId: string, relativePath: string): string {
  return keyOf(`${NOTE_DRAFT}${vaultId}:${relativePath}`);
}

export function createDraftKey(): string {
  return keyOf(CREATE_DRAFT);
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

export const loadCreateDraft = (): CreateDraft | null =>
  readCreateDraft(createDraftKey());

function readCreateDraft(key: string): CreateDraft | null {
  try {
    const raw = window.localStorage.getItem(key);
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
    const draft = readNoteDraft(
      window.localStorage.getItem(noteDraftKey(vaultId, relativePath)),
    );
    return draft?.vaultId === vaultId && draft.relativePath === relativePath
      ? draft
      : null;
  } catch {
    return null;
  }
}

function readNoteDraft(raw: string | null): NoteDraft | null {
  if (!raw) return null;
  try {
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
 * tabs hear with the removal whether the vault has the text (#1006). */
type Removal = { content: string; saved: boolean };

const removeSaying = (key: string, content: string, saved: boolean) => {
  const removal: Removal = { content, saved };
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
  try {
    const key = noteDraftKey(vaultId, relativePath);
    const stored = loadNoteDraft(vaultId, relativePath);
    if (savedContent !== undefined) {
      if (!stored || !isSameText(stored.content, savedContent)) return;
    }
    if (stored) removeSaying(key, stored.content, savedContent !== undefined);
    else window.localStorage.removeItem(key);
  } catch {
    // Ignore storage failures.
  }
}

/** A note's draft, current or earlier, whoever typed it. */
const isAnyNoteDraft = (key: string): boolean => {
  const rest = key.replace(/^hatchdoor:(person:[^:]+:)?/, "");
  return (
    rest !== key && (rest.startsWith(NOTE_DRAFT) || rest.startsWith(SLUG_DRAFT))
  );
};

/**
 * Remove note drafts older than `maxAgeMs`. Drafts are only meant to bridge an
 * interrupted edit; without pruning they accumulate in localStorage forever.
 * Everybody's go, since a person may never sign in here again.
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
      if (!key || !isAnyNoteDraft(key)) {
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
 * The create draft of old versions carried no Vault at all. All of them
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

function heldDraftKey(id: string): string {
  return keyOf(HELD_DRAFT + id);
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
    if (event.key === null || event.key.startsWith(heldDraftKey(""))) {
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
 * `text`, only a copy of that one, which `saved` says the vault has. */
export function dropMovedCopy(
  vaultId: string,
  relativePath: string,
  writer: DraftWriter,
  text?: string,
  saved = text !== undefined,
): void {
  const prefix = movedCopyPrefix(vaultId, relativePath, writer);
  const done = listHeldDrafts().filter(
    (held) =>
      held.id.startsWith(prefix) &&
      (text === undefined || isSameText(held.content, text)),
  );
  try {
    for (const { id, content } of done) {
      removeSaying(heldDraftKey(id), content, saved);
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

/** Every held draft of this page's person, most recently typed first.
 * Malformed entries are skipped. */
export function listHeldDrafts(): HeldDraft[] {
  const drafts: HeldDraft[] = [];
  const prefix = heldDraftKey("");
  try {
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (!key || !key.startsWith(prefix)) {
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
 * (#1006), unless it was saved: that tab typed on in it or threw it away. A
 * draft typed in this tab goes back in the note's place when that is free; any
 * other goes to Settings, under the page's `writer`, where no page brings it
 * back unasked. `own` gives the draft the page shows, whoever typed it; `tell`
 * hears that the vault has it now, that the reader discarded it in Settings or
 * cleared the browser's storage, that it went to Settings, or that the browser
 * would not store it. Returns the unsubscribe.
 */
export function guardDraft(
  writer: DraftWriter,
  own: () => NoteDraft | null,
  tell: (
    became: "saved" | "discarded" | "held" | "refused",
    content: string,
  ) => void,
): () => void {
  const onStorage = (event: StorageEvent) => {
    const draft = own();
    if (!draft) return;
    const { vaultId, relativePath, content } = draft;
    // No key means that everything was cleared.
    if (event.key === null) return tell("discarded", content);
    if (!event.oldValue) return;
    const slot = noteDraftKey(vaultId, relativePath);
    const heldHere = `note-path:${vaultId}:${relativePath}:`;
    const inSettings = event.key.startsWith(heldDraftKey(heldHere));
    if (event.key !== slot && !inSettings) return;
    const isText = (other: { content?: string } | null) =>
      typeof other?.content === "string" && isSameText(other.content, content);
    try {
      const was = JSON.parse(event.oldValue) as Partial<NoteDraft & Removal>;
      const now = JSON.parse(
        event.newValue ?? "null",
      ) as Partial<Removal> | null;
      // Heard of again once it is gone.
      if (!isText(was) || now?.saved !== undefined) return;
      if (was.saved) return tell("saved", content);
      const stored = loadNoteDraft(vaultId, relativePath);
      if (
        isText(stored) ||
        listHeldDrafts().some(
          (held) => held.id.startsWith(heldHere) && isText(held),
        )
      ) {
        return;
      }
      // By the reader, in Settings.
      if (inSettings && was.saved === undefined) {
        return tell("discarded", content);
      }
      if (!stored && draft.writer?.tab === writer.tab) {
        window.localStorage.setItem(slot, JSON.stringify(draft));
      } else {
        const held = saveHeldDraft(movedCopy(draft, writer));
        tell(held ? "held" : "refused", content);
      }
    } catch {
      tell("refused", content);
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
 * and are never touched. A create draft that names nobody goes too: it may
 * hold the text old versions asked for, which the dialog no longer shows. What
 * is swept goes to the person this page is for, as `claimDrafts` has it.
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
    const legacy: { key: string; raw: string }[] = [];
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (!key || !key.startsWith(keyOf(SLUG_DRAFT, null))) {
        continue;
      }
      legacy.push({ key, raw: window.localStorage.getItem(key) ?? "" });
    }
    for (const { key, raw } of legacy) {
      let held: HeldNoteDraft | null = null;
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
          held = {
            id: `note:${vaultPart}${parsed.slug}`,
            kind: "note",
            slug: parsed.slug,
            content: parsed.content,
            baseContentHash: parsed.baseContentHash,
            savedAt: parsed.savedAt,
          };
        }
      } catch {
        // Drop malformed legacy entries without holding them.
      }
      moveFrom(key, () => held === null || saveHeldDraft(held));
    }

    const legacyCreateKey = keyOf(CREATE_DRAFT, null);
    const legacyCreateDraft = readCreateDraft(legacyCreateKey);
    if (legacyCreateDraft) {
      // A create draft written before the dialog dropped its content box may
      // still hold a typed body. `readCreateDraft` no longer returns one, so
      // it is read straight off the stored entry rather than lost on the way
      // into the held store.
      let content = "";
      try {
        const raw = window.localStorage.getItem(legacyCreateKey);
        const parsed = raw ? (JSON.parse(raw) as { content?: unknown }) : null;
        if (typeof parsed?.content === "string") {
          content = parsed.content;
        }
      } catch {
        // Keep the folder and name; an unreadable body holds as empty.
      }
      moveFrom(legacyCreateKey, () =>
        saveHeldDraft({
          id: `create:${legacyCreateDraft.savedAt}`,
          kind: "create",
          folder: legacyCreateDraft.folder,
          name: legacyCreateDraft.name,
          content,
          savedAt: legacyCreateDraft.savedAt,
        }),
      );
    }
  } catch {
    // Ignore storage failures.
  }
  return listHeldDrafts();
}

/** Move what `key` holds. It is removed first, since a full store has no room
 * for both, and put back when `move` says that its text did not land. */
function moveFrom(key: string, move: () => boolean): void {
  const value = window.localStorage.getItem(key);
  if (value === null) return;
  window.localStorage.removeItem(key);
  if (!move()) {
    window.localStorage.setItem(key, value);
  }
}

/**
 * Give the drafts that name nobody to the person this page is for: the first
 * one known in this browser since drafts name their writer (#1062). Does
 * nothing while the page does not know its person. Where that person has a
 * draft of the same note already, the older one goes to Settings. A half-filled new
 * note takes the place of theirs, as typing one does.
 */
export function claimDrafts(): void {
  if (appPerson() === null) return;
  const nobodys = keyOf("", null);
  try {
    const unclaimed: string[] = [];
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const rest = window.localStorage.key(i)?.slice(nobodys.length);
      if (
        rest !== undefined &&
        (rest.startsWith(NOTE_DRAFT) ||
          rest.startsWith(HELD_DRAFT) ||
          rest === CREATE_DRAFT)
      ) {
        unclaimed.push(rest);
      }
    }
    for (const rest of unclaimed) {
      const value = window.localStorage.getItem(nobodys + rest);
      if (value !== null) {
        moveFrom(nobodys + rest, () => claim(rest, value));
      }
    }
  } catch {
    // Ignore storage failures.
  }
  // Those the person had already show from now on too.
  tellHeldListeners();
}

/** Whether the draft landed. When it did not, nothing else was written. */
function claim(rest: string, value: string): boolean {
  const draft = rest.startsWith(NOTE_DRAFT) ? readNoteDraft(value) : null;
  const theirs = draft && loadNoteDraft(draft.vaultId, draft.relativePath);
  if (theirs && isSameText(theirs.content, draft.content)) {
    return true;
  }
  if (theirs && theirs.savedAt >= draft.savedAt) {
    return saveHeldDraft(heldFromDraft(draft));
  }
  const held = theirs ? heldFromDraft(theirs) : null;
  if (held && !saveHeldDraft(held)) {
    return false;
  }
  try {
    window.localStorage.setItem(keyOf(rest), value);
    return true;
  } catch {
    if (held) discardHeldDraft(held.id);
    return false;
  }
}
