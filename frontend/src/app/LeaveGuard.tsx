import {
  createContext,
  useContext,
  useEffect,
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
  /** Saves, and answers whether the save went through. */
  onSave: (next: Location, current: Location) => Promise<boolean>;
  /** Drops the unsaved work before the page is left. */
  onDiscard?: () => void;
};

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
  const blocker = useBlocker(
    ({ currentLocation, nextLocation }) =>
      when && !(keepsWork?.(nextLocation, currentLocation) ?? false),
  );
  const [saving, setSaving] = useState(false);
  const answering = useRef(false);

  const leaveOnceSaved = async () => {
    if (blocker.state !== "blocked" || answering.current) return;
    answering.current = true;
    try {
      // A save that did not go through keeps the page, where its own message
      // says why.
      if (await onSave(blocker.location, current)) blocker.proceed();
      else blocker.reset();
    } finally {
      answering.current = false;
    }
  };

  useEffect(() => {
    if (saveRunning) void leaveOnceSaved();
  });

  if (blocker.state !== "blocked" || aside) return null;
  const next = blocker.location;
  const waiting = saving || saveRunning;
  return (
    <LeaveDialog
      message={typeof message === "string" ? message : message(next, current)}
      saving={waiting}
      onStay={() => {
        // Escape reaches this while Stay is disabled: the save decides then,
        // and the router refuses a second answer for the same move.
        if (!waiting) blocker.reset();
      }}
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
    onStayRef.current = onStay;
  });

  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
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
      if (items.length === 0) return;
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
    return () => document.removeEventListener("keydown", onKeyDown, true);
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
