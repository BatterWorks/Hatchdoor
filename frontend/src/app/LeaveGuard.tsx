import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useBlocker, useLocation, type Location } from "react-router-dom";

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
  /** A save the page started itself is still running. There is nothing to ask
   * then: the move waits for that save and goes with it (#854). */
  saveRunning?: boolean;
  /** With `saveRunning`, this can be called once that save has already ended. It
   * then answers how that save went, and does not save again (#886). */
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
  saveRunning = false,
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
  // How to ask about the save that was running when that move was made.
  const saveAtMove = useRef<LeaveGuardProps["onSave"] | null>(null);
  const onceClosed = useRef<(() => void) | null>(null);
  const blocker = useBlocker(({ currentLocation, nextLocation }) => {
    const hold = hasUnsavedWork(nextLocation, currentLocation);
    latestHeld.current = hold ? nextLocation : null;
    saveAtMove.current = hold && saveRunning ? onSave : null;
    onceClosed.current = null;
    return hold;
  });
  const [saving, setSaving] = useState(false);
  const answering = useRef(false);
  const drawnHeld = blocker.state === "blocked" ? blocker.location : null;
  const held = drawnHeld !== null;

  // Whether there was something to ask when the held move was first drawn. A
  // save can end between the two, and there is no question left then: the move
  // goes with that save, as it does with one still running (#886). A question
  // that is open stays open, even when its work goes away.
  const [asking, setAsking] = useState(false);
  if (!held && asking) setAsking(false);
  if (held && !asking && (saveRunning || hasUnsavedWork(drawnHeld, current)))
    setAsking(true);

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

  const leaveOnceSaved = async (save = onSave) => {
    if (blocker.state !== "blocked" || answering.current) return;
    answering.current = true;
    try {
      const answer = await save(blocker.location, current);
      // A move inside the page meanwhile, such as the browser's Back, has let
      // this one go already.
      if (!latestHeld.current) return;
      // Settled, so that nothing below settles it again before it is redrawn.
      latestHeld.current = null;
      if (answer === true) {
        blocker.proceed();
        return;
      }
      // A save that did not go through keeps the page, where its own message
      // says why.
      if (answer !== false) onceClosed.current = answer;
      blocker.reset();
    } finally {
      answering.current = false;
    }
  };

  useEffect(() => {
    if (saveRunning) void leaveOnceSaved();
    // The newest move only: the router refuses to let an older one go.
    else if (held && !asking && latestHeld.current === drawnHeld)
      void leaveOnceSaved(saveAtMove.current ?? (async () => true));
  });

  if (blocker.state !== "blocked" || !asking || aside) return null;
  const next = blocker.location;
  const waiting = saving || saveRunning;
  return (
    <LeaveDialog
      message={typeof message === "string" ? message : message(next, current)}
      saving={waiting}
      onStay={() => blocker.reset()}
      onLeave={() => {
        onDiscard?.();
        blocker.proceed();
      }}
      onSave={() => {
        setSaving(true);
        void leaveOnceSaved().finally(() => setSaving(false));
      }}
    />
  );
}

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
    const buttons = () =>
      Array.from(panel.querySelectorAll<HTMLElement>("button:not([disabled])"));
    panel.querySelector<HTMLElement>("[data-initial-focus]")?.focus();

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onStayRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = buttons();
      if (items.length === 0) {
        // Every button waits for the save, and the page behind is no place
        // for the focus to go.
        event.preventDefault();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (!(active instanceof Node) || !panel.contains(active)) {
        event.preventDefault();
        first.focus();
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
      document.removeEventListener("keydown", onKeyDown, true);
      giveFocusBack(focusBefore, panel);
    };
  }, []);

  return createPortal(
    <div className="modal-backdrop leave-dialog" role="presentation">
      <section
        ref={panelRef}
        className="modal-panel"
        role="dialog"
        aria-modal="true"
        aria-label="Unsaved changes"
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
