import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

import { isConflictError, isRefusedWrite } from "../api/writeApi";

/** How long typing inside one unit may pause before the document is flushed. */
const IDLE_FLUSH_MS = 2000;

export type AutosaveStatus = "idle" | "saving" | "saved" | "conflict" | "error";

export type SaveResult = {
  content_hash?: string | null;
  /** The file the server wrote, as the note read spells it (#627). */
  relative_path?: string | null;
};

/** How the last send of a save loop ended, for a later visit of the same note
 * to carry on from (#803). `wroteOver` holds every hash the loop wrote
 * against, oldest first: a loop left running by an unmounted page drains
 * its queue, so a return may have read the note at any of them (#807). */
export type SaveOutcome = {
  content: string;
  sentAgainst: string;
  wroteOver: string[];
  /** A newer text was sent after this one and failed without a refusal, so
   * nobody knows which of the two the vault holds (#1006). */
  newerUnanswered?: true;
} & ({ ok: true; result: SaveResult } | { ok: false; error: unknown });

/** A visit of a note, as the hook tells one from another: a token it makes
 * itself, since the page's own key can repeat on a fresh mount (#807). */
type Visit = {
  hash: string;
  queued: string | null;
  restored: boolean;
};

const newVisit = (hash: string): Visit => ({
  hash,
  queued: null,
  restored: false,
});

/** A note's save loop still out, and the visit that started it. */
type OutSave = {
  visit: Visit;
  settled: Promise<SaveOutcome | null>;
};

/** Every note's save still out, and every save that answered after its visit
 * was left, by `noteId` (#803). A page that can be unmounted between two
 * visits of a note, as the note page is by a trip to Settings, keeps one of
 * these outside itself and hands it to every mount, so a return carries on
 * from the save the last mount left out (#807). */
export type NoteSaves = {
  out: Map<string, OutSave>;
  left: Map<string, SaveOutcome>;
};

export const createNoteSaves = (): NoteSaves => ({
  out: new Map(),
  left: new Map(),
});

/** The note page's own. Kept outside the page, which is unmounted by any route
 * that is not a note: a return from Settings or search takes over a save the
 * last mount left out instead of racing it into a false conflict (#807). */
export let noteSaves = createNoteSaves();

/** Forget every save, as a fresh page load does. For tests, whose next note
 * would otherwise take over a save of the last one's (#1065). A save still out
 * answers to the record it started with. */
export function resetNoteSaves(): void {
  noteSaves = createNoteSaves();
}

/** The hash the vault holds after a save loop that wrote over `hash`, or null
 * when nothing landed or the loop never wrote over that version. Whether a
 * visit may move on to it is for the caller to decide. */
const hashOver = (ended: SaveOutcome | null, hash: string): string | null =>
  ended?.ok && ended.wroteOver.includes(hash)
    ? (ended.result?.content_hash ?? null)
    : null;

/** One attempt to put the whole document, against the hash it is an edit of. */
export type Sender = (
  content: string,
  expectedHash: string,
) => Promise<SaveResult>;

/**
 * Writes the whole document against the last hash the server confirmed.
 *
 * Every write is a coherent document rather than a patch, so a long paragraph
 * is never left half-saved. Writes fire on unit commit and after an idle pause
 * while typing inside one unit; a conflict stops autosaving rather than
 * retrying into a losing race.
 *
 * Everything it holds belongs to the one note named by `noteKey`. The page is
 * reused across notes, and a save takes about a second, so a reply for the note
 * just left routinely lands after the next one opened (#658). That reply still
 * reaches its own `onSaved`, but never this note's hash, status or queue.
 *
 * A return to the same note is a new visit with a new key, but the same
 * `noteId`. When the earlier visit's save is still out, the new visit's edits
 * wait for it and are then written against the hash it produced, so the two
 * never race each other into a false conflict (#803). A page given a `saves`
 * record that outlives it does the same across an unmount: the save loop the
 * old mount left running finishes its queue, and the next mount carries on
 * from how it ended (#807).
 */
export function useNoteAutosave({
  noteKey,
  noteId = noteKey,
  baseHash,
  enabled,
  save,
  flushSave,
  onSaved,
  saves: givenSaves,
}: {
  /** Which note the edits are for. A new key starts afresh: saving on, the
   * current `baseHash`, nothing pending, nothing in flight. */
  noteKey: string;
  /** Which note this visit is of. A later visit with the same `noteId` takes
   * over a save the earlier one left out: it waits for it, moves on to the hash
   * it produced, and does not send the same text again (#803). Change it when
   * the same address may name another file. Defaults to `noteKey`, so no two
   * visits share a save. */
  noteId?: string;
  baseHash: string;
  enabled: boolean;
  save: (content: string, expectedHash: string) => Promise<SaveResult>;
  /**
   * The leaving-the-page send. `save` is awaited, and a document being torn
   * down never delivers the response, so the page supplies a send with
   * keepalive semantics for the `pagehide`/`visibilitychange` flush (#330).
   * Without one the flush falls back to `save`, which is lossy on a close.
   *
   * It returns its outcome like `save` does, and the hook books that outcome
   * in exactly the same way. A page that really is going away never resolves
   * it and nothing is lost by that; a page that was merely hidden comes back
   * with the hash moved on, instead of saving against a hash the vault has
   * already superseded and conflicting on the user's next keystroke.
   */
  flushSave?: Sender;
  /** `sentAgainst` is the hash the save was written against, which a reply
   * for the note just left needs to tell its own held edit from another
   * (#695). For a save taken over from an earlier visit it is the version this
   * visit held, which that save's loop may have replaced some writes ago
   * (#990). */
  onSaved?: (result: SaveResult, content: string, sentAgainst: string) => void;
  /** Where saves still out are kept between visits (#807). Defaults to a
   * record of this hook's own, which ends with it. */
  saves?: NoteSaves;
}) {
  const [status, setStatus] = useState<AutosaveStatus>("idle");
  const [savedAt, setSavedAt] = useState<Date | null>(null);

  // Each write bumps the vault revision twice, and a bump from write N can land
  // after write N+1 is confirmed, so recognising only the newest hash reports
  // divergence that never happened.
  const ownHashesRef = useRef<Set<string>>(new Set([baseHash]));
  const timerRef = useRef<number | null>(null);
  const pendingRef = useRef<string | null>(null);
  const noteKeyRef = useRef(noteKey);
  // Moved with the visit, not during render: the editor going away commits its
  // last text before then, and that save belongs to the note left (#901).
  const noteIdRef = useRef(noteId);
  // The visit open now, replaced when the note changes, so a send still out
  // can tell its visit has been left. An unmount keeps it: the loop running
  // then drains its queue as before, and `unmountedRef` says it was left (#807).
  const visitRef = useRef(newVisit(baseHash));
  // Each note's save loop still out (`out`), so a save still out for the
  // note just left neither holds this one's edits back nor drains them into
  // its own send, and a return to that note can wait for it; and how a
  // note's save ended when its visit had already been left (`left`), kept
  // until the next visit of that note first writes (#803).
  const [ownSaves] = useState(createNoteSaves);
  const savesRef = useRef(givenSaves ?? ownSaves);
  savesRef.current = givenSaves ?? ownSaves;
  const stoppedRef = useRef(false);
  const unsavedRef = useRef(false);
  const callbacksRef = useRef({ save, flushSave, onSaved });
  // New render closures must not tear down the idle timer. Capture them when
  // a write starts, so an awaited write also keeps its original recipient.
  useLayoutEffect(() => {
    callbacksRef.current = { save, flushSave, onSaved };
  }, [save, flushSave, onSaved]);

  // A layout effect, so the reset lands before any effect of the page's can
  // send for the new note.
  useLayoutEffect(() => {
    noteIdRef.current = noteId;
    if (noteKeyRef.current === noteKey) {
      return;
    }
    noteKeyRef.current = noteKey;
    visitRef.current = newVisit(baseHash);
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    pendingRef.current = null;
    unsavedRef.current = false;
    stoppedRef.current = false;
    ownHashesRef.current = new Set([baseHash]);
    setStatus("idle");
    setSavedAt(null);
  }, [noteKey, noteId, baseHash]);

  // Set while the page is unmounted (#807). A save loop already running goes
  // on draining its queue, as it always has, since nothing else would write
  // that edit, and books how it ended for the next mount; nothing new starts.
  const unmountedRef = useRef(false);
  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
    };
  }, []);

  /** A save of this visit is out, or one of an earlier visit it waits on. */
  const savingThisVisit = () =>
    savesRef.current.out.get(noteIdRef.current)?.visit === visitRef.current;

  useEffect(() => {
    if (!unsavedRef.current && !savingThisVisit()) {
      visitRef.current.hash = baseHash;
      ownHashesRef.current.add(baseHash);
    }
  }, [baseHash]);

  const clearTimer = () => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  };

  const write = useCallback(
    // `sendFirst` is the unload send (#330), used for this write only: anything
    // that drains out of the queue afterwards belongs to a page that is still
    // here, so it goes by the ordinary awaited route.
    async (next: string | null, sendFirst?: Sender) => {
      if (next === null || stoppedRef.current) {
        return;
      }
      if (!enabled) {
        // Kept, or the end of a save still out takes it for saved (#1071).
        // The page sends it once saving is on again.
        pendingRef.current = next;
        return;
      }
      // A write takes about a second against a real vault and every content
      // change commits, so edits arriving mid-flight are routine. Queue the
      // newest one rather than dropping it: dropping loses the edit outright
      // and still reports "Saved".
      if (savingThisVisit()) {
        visitRef.current.queued = next;
        return;
      }
      // An earlier visit of this note left a save out, or one that answered
      // after it was left: this visit carries on from it (#803).
      const id = noteIdRef.current;
      const saves = savesRef.current;
      const earlier = saves.out.get(id);
      const visit = visitRef.current;
      const { save, onSaved } = callbacksRef.current;
      const active = () => visitRef.current === visit && !unmountedRef.current;
      const finish = () => {
        if (!active()) return;
        unsavedRef.current = pendingRef.current !== null;
        setStatus(unsavedRef.current ? "idle" : "saved");
        if (!unsavedRef.current) setSavedAt(new Date());
      };
      const wroteOver: string[] = [];
      let landed: SaveOutcome | null = null;
      let settle: (landed: SaveOutcome | null) => void = () => {};
      const mine: OutSave = {
        visit,
        settled: new Promise((resolve) => {
          settle = resolve;
        }),
      };
      // Register before waiting. A second quick return must wait for this
      // visit's edits too, even if it leaves before the first reply (#940).
      saves.out.set(id, mine);
      try {
        if (earlier || saves.left.has(id)) {
          visit.queued = next;
          if (earlier) setStatus("saving");
          const ended = earlier ? await earlier.settled : saves.left.get(id)!;
          saves.left.delete(id);
          next = visit.queued;
          visit.queued = null;
          if (earlier) sendFirst = undefined;
          // Only a restored draft includes the earlier visit's edits.
          const hash = visit.restored && hashOver(ended, visit.hash);
          if (hash && ended?.ok) {
            landed = ended;
            const previous = visit.hash;
            visit.hash = hash;
            wroteOver.push(...ended.wroteOver);
            if (active()) ownHashesRef.current.add(hash);
            onSaved?.(ended.result, ended.content, previous);
            if (next === ended.content) next = null;
          } else if (
            visit.restored &&
            ended &&
            !ended.ok &&
            isConflictError(ended.error) &&
            visit.hash === ended.sentAgainst &&
            next === ended.content
          ) {
            if (active()) setStatus("idle");
            return;
          }
          if (next === null) {
            finish();
            return;
          }
        }
        let current: string | null = next;
        let send = sendFirst ?? save;
        while (current !== null) {
          if (active()) setStatus("saving");
          const sentAgainst = visit.hash;
          wroteOver.push(sentAgainst);
          try {
            const result = await send(current, sentAgainst);
            landed = {
              ok: true,
              result,
              content: current,
              sentAgainst,
              wroteOver: [...wroteOver],
            };
            if (result?.content_hash) {
              visit.hash = result.content_hash;
              if (active()) ownHashesRef.current.add(result.content_hash);
            }
            onSaved?.(result, current, sentAgainst);
          } catch (error) {
            // A send that failed without a refusal leaves the last one this
            // loop wrote as the newest it knows of, so a later visit carries
            // on from that one rather than from a hash the vault has moved
            // past. Had the failed one landed after all, the hash check
            // refuses the next send rather than overwrite it (#807).
            if (!landed?.ok || isConflictError(error)) {
              landed = {
                ok: false,
                error,
                content: current,
                sentAgainst,
                wroteOver: [...wroteOver],
              };
            } else if (!isRefusedWrite(error)) {
              landed = { ...landed, newerUnanswered: true };
            }
            if (!active()) {
              // Refused for the note just left: its draft stays held for its
              // next visit, and the open note keeps saving.
              return;
            }
            stoppedRef.current = true;
            visitRef.current.queued = null;
            setStatus(isConflictError(error) ? "conflict" : "error");
            return;
          }

          send = save;
          current = visit.queued;
          visit.queued = null;
          if (current === null) finish();
        }
      } finally {
        if (saves.out.get(id) === mine) {
          saves.out.delete(id);
        }
        if (landed && !active() && !saves.out.has(id)) {
          saves.left.set(id, landed);
        }
        settle(landed);
      }
    },
    [enabled],
  );

  /** A unit was committed: write now. */
  const commit = useCallback(
    (next: string) => {
      clearTimer();
      unsavedRef.current = true;
      pendingRef.current = null;
      void write(next);
    },
    [write],
  );

  /** Commit text restored from the note's held draft (#330), which carries
   * every edit an earlier visit of this note sent, so this visit may carry on
   * from a save that visit left out (#803). */
  const commitRestored = useCallback(
    (next: string) => {
      visitRef.current.restored = true;
      commit(next);
    },
    [commit],
  );

  /** Write what is waiting out its idle pause now, as Ctrl+S asks (#844).
   * The same text the pause would have written, only sooner. */
  const flushNow = useCallback(() => {
    const value = pendingRef.current;
    if (value === null) {
      return;
    }
    clearTimer();
    pendingRef.current = null;
    void write(value);
  }, [write]);

  // A table cell can leave without an editor blur. Flush before the next
  // visit installs its callbacks, including when the page unmounts (#940).
  const leaveRef = useRef(flushNow);
  useLayoutEffect(() => {
    leaveRef.current = flushNow;
  }, [flushNow]);
  useLayoutEffect(() => () => leaveRef.current(), [noteKey]);

  /** Still typing inside one unit: flush after the idle pause. */
  const touch = useCallback(
    (next: string) => {
      unsavedRef.current = true;
      if (!stoppedRef.current) setStatus(savingThisVisit() ? "saving" : "idle");
      pendingRef.current = next;
      clearTimer();
      timerRef.current = window.setTimeout(() => {
        timerRef.current = null;
        const value = pendingRef.current;
        pendingRef.current = null;
        if (value !== null) {
          void write(value);
        }
      }, IDLE_FLUSH_MS);
    },
    [write],
  );

  const isOwnWrite = useCallback(
    (hash: string) => ownHashesRef.current.has(hash),
    [],
  );

  /** Drop every edit not yet sent: the page is about to open another file
   * at this address, and a pause or queue left over would write this one's
   * text there (#627). The page keeps that text in its draft. */
  const discard = useCallback(() => {
    clearTimer();
    pendingRef.current = null;
    visitRef.current.queued = null;
    unsavedRef.current = false;
  }, []);

  /** Wait for this note's save still out, queue included, and return the hash
   * a write based on `hash` goes against then (#990). It follows a save only
   * by the takeover rule: this visit sent it, or restored the text it wrote.
   * Over any other save the hash stays, so the write is refused rather than
   * erasing an edit this visit does not show. */
  const hashAfterSaves = useCallback(async (hash: string): Promise<string> => {
    const id = noteIdRef.current;
    const visit = visitRef.current;
    for (;;) {
      const out = savesRef.current.out.get(id);
      if (!out) {
        return hash;
      }
      const ended = await out.settled;
      if (out.visit === visit || visit.restored) {
        hash = hashOver(ended, hash) ?? hash;
      }
    }
  }, []);

  const hasUnsaved = useCallback(() => unsavedRef.current, []);

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (unsavedRef.current) {
        event.preventDefault();
        event.returnValue = "";
      }
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, []);

  /** Send again after a save that failed without a refusal, as when the
   * connection comes back (#844): the page used to stay on "Not saving" until
   * the next keystroke or a reload. The hash stays the one the failed send
   * went against, so had that send landed after all, the hash check refuses
   * this one rather than write over it (#807). */
  const retry = useCallback(
    (next: string) => {
      if (!stoppedRef.current) {
        return;
      }
      stoppedRef.current = false;
      unsavedRef.current = true;
      void write(next);
    },
    [write],
  );

  const resume = useCallback((hash: string, saved = false) => {
    stoppedRef.current = false;
    visitRef.current.hash = hash;
    ownHashesRef.current.add(hash);
    // `saved`: the caller has just written the note itself, as the Source
    // editor's Save does, so the page says so the way an autosave would. A
    // Source save used to close the editor with no word that it landed (#844).
    setStatus(saved ? "saved" : "idle");
    if (saved) {
      setSavedAt(new Date());
    }
  }, []);

  // Leaving the page must not drop an unflushed pause.
  useEffect(() => {
    // `terminating` separates the two events this listens to. `pagehide` is the
    // document stopping: nothing queued here will ever be drained by this page.
    // Hiding a tab is not — the page keeps running, so the ordinary queue is
    // both available and more correct than a second send racing the first.
    const flush = (terminating: boolean) => {
      const { flushSave } = callbacksRef.current;
      // `pendingRef` first, then the queue: `commit` clears the pending
      // pause, so whenever both hold something the pending one is the later
      // snapshot of the whole document and already contains the queued edit.
      // Taking only `pendingRef`, as this used to, dropped an edit that
      // `write` had parked behind an in-flight save (#330).
      const value = pendingRef.current ?? visitRef.current.queued;
      if (value === null) {
        return;
      }
      pendingRef.current = null;
      clearTimer();

      // A save already in flight owns the hash the next one must be written
      // against, so an edit arriving now belongs behind it — as long as there
      // is a page left to drain the queue. On the way out there is not, so the
      // edit leaves as its own keepalive send and stays queued for the case
      // where the page survives after all. Whichever of the two reaches the
      // vault second is refused by the hash guard rather than overwriting, and
      // the draft written alongside covers the refused one.
      if (
        terminating &&
        savingThisVisit() &&
        flushSave &&
        enabled &&
        !stoppedRef.current
      ) {
        visitRef.current.queued = value;
        void flushSave(value, visitRef.current.hash).catch(() => {
          // Nothing can be reported to a page that is already gone.
        });
        return;
      }

      visitRef.current.queued = null;
      // Routed through `write` rather than sent beside it, so the result is
      // booked the way every other save is: a page that was only hidden keeps
      // a current hash, a live save state, and its `onSaved` (#330). One that
      // is genuinely going away never resolves this, which costs nothing.
      void write(value, flushSave);
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        flush(false);
      }
    };
    const onPageHide = () => flush(true);
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("pagehide", onPageHide);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("pagehide", onPageHide);
      clearTimer();
    };
  }, [write, enabled]);

  return {
    status,
    savedAt,
    commit,
    commitRestored,
    touch,
    flushNow,
    retry,
    isOwnWrite,
    resume,
    discard,
    hasUnsaved,
    hashAfterSaves,
  };
}
