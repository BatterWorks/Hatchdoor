import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useReducer,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useBlocker, useLocation, type Location } from "react-router-dom";

import { isAppCovered } from "../lib/appCovered";
import { UiButton } from "../components/ui";

/** Whether the app runs under a router that can hold a navigation back.
 * `main.tsx` turns it on. A page rendered under a plain router, as the unit
 * tests do, gets no guard instead of a crash from `useBlocker`. */
const HoldsNavigationContext = createContext(false);

export function LeaveGuardProvider({ children }: { children: ReactNode }) {
  return (
    <HoldsNavigationContext.Provider value={true}>
      {children}
    </HoldsNavigationContext.Provider>
  );
}

/** Whether the save went through. One that did not may answer with what the page
 * does about it, such as showing why. That runs once the question is closed, so
 * it may navigate or ask something of its own (#881). */
export type LeaveSaveAnswer = boolean | (() => void);

type LeaveGuardProps = {
  /** Whether there is unsaved work to ask about. */
  when: boolean;
  /** What is unsaved, as the dialog's one sentence. A page that keeps part of
   * its work on some moves words it by where the reader is going. */
  message: string | ((next: Location, current: Location) => string);
  /** A move that keeps the unsaved work, such as another section of the same
   * page, goes through without a question. */
  keepsWork?: (next: Location, current: Location) => boolean;
  /** The page is asking its own question about this save. The dialog steps
   * aside for it, and the move stays held until `onSave` answers (#854). */
  aside?: boolean;
  /** The answer of a save the page started itself, while it runs
   * (`useRunningSave`). The move waits for it, and nothing else is sent (#973).
   * One that did not go through keeps the page; after one that did, the
   * question is about what is still unsaved, if anything is. */
  runningSave?: Promise<LeaveSaveAnswer> | null;
  /** Saves everything the move would lose. Called for "Save and leave" only. */
  onSave: (next: Location, current: Location) => Promise<LeaveSaveAnswer>;
  /** Drops the unsaved work before the page is left. */
  onDiscard?: () => void;
};

/** Puts the focus back where it was before a question, if that is still on the
 * page. Something else may have taken it meanwhile, such as the page's own
 * confirmation, and keeps it (#881). */
function giveFocusBack(before: Element | null, panel?: HTMLElement) {
  const active = document.activeElement;
  const taken =
    active !== null && active !== document.body && !panel?.contains(active);
  if (!taken && before instanceof HTMLElement && before.isConnected) {
    before.focus({ preventScroll: true });
  }
}

/**
 * Asks before the page is left with unsaved work: a link, the logo, the
 * sidebar, a search result and the browser's Back all pass through it (#844,
 * chosen 2026-12-23). Unsaved Settings were dropped without a word, and an
 * unsaved Source draft came back later and was saved on its own.
 */
export function LeaveGuard(props: LeaveGuardProps) {
  return useContext(HoldsNavigationContext) ? (
    <HoldingLeaveGuard {...props} />
  ) : null;
}

function HoldingLeaveGuard({
  when,
  message,
  keepsWork,
  aside = false,
  runningSave = null,
  onSave,
  onDiscard,
}: LeaveGuardProps) {
  const current = useLocation();
  const hasUnsavedWork = (next: Location, from: Location) =>
    when && !(keepsWork?.(next, from) ?? false);
  // Where the last move goes while it is held, and what the page does once the
  // question about it is closed. The router asks about every move the moment it
  // is made, before the page draws it, so an answer that comes in between finds
  // the truth here and not in the state.
  const latestHeld = useRef<Location | null>(null);
  // The save that was running when that move was made. It can end before the
  // move is drawn, and its answer still decides (#886).
  const runningAtMove = useRef<Promise<LeaveSaveAnswer> | null>(null);
  const onceClosed = useRef<(() => void) | null>(null);
  // The held move that has its answer. The router takes a moment to draw it,
  // and the question is over already.
  const [settled, setSettled] = useState<Location | null>(null);
  const blocker = useBlocker(({ currentLocation, nextLocation }) => {
    const hold = hasUnsavedWork(nextLocation, currentLocation);
    latestHeld.current = hold ? nextLocation : null;
    runningAtMove.current = hold ? runningSave : null;
    onceClosed.current = null;
    // Two moves to one history entry can carry the same location.
    setSettled(null);
    return hold;
  });
  const drawnHeld = blocker.state === "blocked" ? blocker.location : null;
  const held = drawnHeld !== null;

  // The guard waits for one save at a time, and draws itself again after each,
  // so that the effect below looks at what is left. The ref is the truth
  // between two drawings.
  const [waiting, setWaiting] = useState(false);
  const answeringRef = useRef(false);
  const [, redraw] = useReducer((count: number) => count + 1, 0);
  const waitedForSave = useRef<Promise<LeaveSaveAnswer> | null>(null);

  // The dialog gives the focus back by itself, but not while the page's own
  // confirmation has it aside and a save keeps the fields from taking it. Read
  // in a layout effect, before the dialog's own effect moves the focus.
  const focusBefore = useRef<Element | null>(null);
  useLayoutEffect(() => {
    if (held) focusBefore.current = document.activeElement;
  }, [held]);
  // Only for its own move: the next one can be held before this runs (#886).
  useEffect(() => {
    if (!drawnHeld) return;
    return () => {
      if (latestHeld.current === drawnHeld) latestHeld.current = null;
    };
  }, [drawnHeld]);
  useEffect(() => {
    if (!held) return;
    return () => {
      giveFocusBack(focusBefore.current);
      const next = onceClosed.current;
      onceClosed.current = null;
      next?.();
    };
  }, [held]);

  // A held move is settled once: `latestHeld` keeps the effect below from doing
  // it again before the router has redrawn it.
  const go = () => {
    latestHeld.current = null;
    setSettled(drawnHeld);
    blocker.proceed?.();
  };
  const stay = () => {
    // A newer move can be held by the time a save is refused.
    setSettled(latestHeld.current);
    latestHeld.current = null;
    blocker.reset?.();
  };

  /** Settles the held move by how a save went. One that went through takes the
   * move along when it was a save of all the move would lose; otherwise the
   * effect below looks at what is still unsaved. */
  const settleBy = async (
    save: Promise<LeaveSaveAnswer>,
    savesAll: boolean,
  ) => {
    answeringRef.current = true;
    setWaiting(true);
    try {
      const answer = await save;
      // A move inside the page meanwhile, such as the browser's Back, has let
      // this one go already.
      if (!latestHeld.current) return;
      if (answer === true) {
        // A newer move held meanwhile is another question than the one answered.
        if (savesAll && latestHeld.current === drawnHeld) go();
        return;
      }
      // A save that did not go through keeps the page, where its own message
      // says why.
      if (answer !== false) onceClosed.current = answer;
      stay();
    } finally {
      answeringRef.current = false;
      setWaiting(false);
      redraw();
    }
  };

  useEffect(() => {
    // The newest move only: the router refuses to let an older one go.
    if (!drawnHeld || latestHeld.current !== drawnHeld || answeringRef.current)
      return;
    const running = runningSave ?? runningAtMove.current;
    if (running && running !== waitedForSave.current) {
      waitedForSave.current = running;
      void settleBy(running, false);
    } else if (!hasUnsavedWork(drawnHeld, current)) go();
  });

  // What the question last said. A save can clear the work a moment before it
  // answers, and the question then keeps its words until it closes.
  const [lastMessage, setLastMessage] = useState<string | null>(null);
  const shownMessage =
    drawnHeld && hasUnsavedWork(drawnHeld, current)
      ? typeof message === "string"
        ? message
        : message(drawnHeld, current)
      : held && waiting
        ? lastMessage
        : null;
  if (shownMessage !== lastMessage) setLastMessage(shownMessage);

  if (shownMessage === null || settled === drawnHeld || aside) return null;
  return (
    <LeaveDialog
      message={shownMessage}
      saving={waiting || runningSave !== null}
      onStay={stay}
      onLeave={() => {
        onDiscard?.();
        go();
      }}
      onSave={() => {
        if (drawnHeld && !answeringRef.current)
          void settleBy(onSave(drawnHeld, current), true);
      }}
    />
  );
}

/** The questions on screen, the one in front last: Source's own can have one
 * about a move over it. */
const openQuestions: HTMLElement[] = [];

/** The question itself, also asked by a page's own way out (Source's
 * Cancel). It opens on Stay, so a stray Enter or Escape changes nothing. */
export function LeaveDialog({
  message,
  saving = false,
  onSave,
  onLeave,
  onStay,
}: {
  message: string;
  saving?: boolean;
  onSave: () => void;
  onLeave: () => void;
  onStay: () => void;
}) {
  const panelRef = useRef<HTMLElement>(null);
  const onStayRef = useRef(onStay);
  useEffect(() => {
    // Stay is disabled while the save runs: the save decides then, and Escape
    // must not answer in its place.
    onStayRef.current = saving ? () => {} : onStay;
  });

  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
    const focusBefore = document.activeElement;
    openQuestions.push(panel);

    const onKeyDown = (event: KeyboardEvent) => {
      if (openQuestions[openQuestions.length - 1] !== panel) return;
      // Hidden under the sign-in page, it waits.
      if (isAppCovered()) return;
      // The question has the keyboard to itself: a box behind it holds Tab from
      // the document too, and the app's shortcuts would act behind it (#973).
      event.stopPropagation();
      if (event.key === "Escape") {
        event.preventDefault();
        onStayRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = Array.from(
        panel.querySelectorAll<HTMLElement>("button:not([disabled])"),
      );
      if (items.length === 0) {
        // Every button waits for the save, and the page behind is no place
        // for the focus to go.
        event.preventDefault();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (active === panel || !panel.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
      } else if (event.shiftKey && active === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && active === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      openQuestions.splice(openQuestions.indexOf(panel), 1);
      document.removeEventListener("keydown", onKeyDown, true);
      giveFocusBack(focusBefore, panel);
    };
  }, []);

  // A disabled button takes no focus, so while a save runs the panel has it.
  // Stay has it again if the question is still open after that save.
  useEffect(() => {
    const panel = panelRef.current;
    // One behind another question leaves the focus to that one.
    if (openQuestions[openQuestions.length - 1] !== panel) return;
    if (saving) panel?.focus();
    else panel?.querySelector<HTMLElement>("[data-initial-focus]")?.focus();
  }, [saving]);

  return createPortal(
    <div className="modal-backdrop leave-dialog" role="presentation">
      <section
        ref={panelRef}
        className="modal-panel"
        role="dialog"
        aria-modal="true"
        aria-label="Unsaved changes"
        tabIndex={-1}
      >
        <h2>Unsaved changes</h2>
        <p className="leave-dialog-message">{message}</p>
        <div className="modal-actions">
          <UiButton
            className="close-note is-primary"
            onClick={onSave}
            disabled={saving}
          >
            {saving ? "Saving..." : "Save and leave"}
          </UiButton>
          <UiButton className="close-note" onClick={onLeave} disabled={saving}>
            Leave without saving
          </UiButton>
          <UiButton
            className="close-note"
            onClick={onStay}
            disabled={saving}
            data-initial-focus
          >
            Stay
          </UiButton>
        </div>
      </section>
    </div>,
    document.body,
  );
}
