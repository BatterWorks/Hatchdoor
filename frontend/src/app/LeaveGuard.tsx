import {
  createContext,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useBlocker, type Location } from "react-router-dom";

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
  /** What is unsaved, as the dialog's one sentence. */
  message: string;
  /** A move that keeps the unsaved work, such as another section of the same
   * page, goes through without a question. */
  keepsWork?: (next: Location, current: Location) => boolean;
  /** Saves, and answers whether the save went through. */
  onSave: () => Promise<boolean>;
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
  onSave,
  onDiscard,
}: LeaveGuardProps) {
  const blocker = useBlocker(
    ({ currentLocation, nextLocation }) =>
      when && !(keepsWork?.(nextLocation, currentLocation) ?? false),
  );
  const [saving, setSaving] = useState(false);

  if (blocker.state !== "blocked") return null;
  return (
    <LeaveDialog
      message={message}
      saving={saving}
      onStay={() => blocker.reset()}
      onLeave={() => {
        onDiscard?.();
        blocker.proceed();
      }}
      onSave={() => {
        setSaving(true);
        void onSave()
          .then((saved) => {
            // A save that did not go through keeps the page, where its own
            // message says why.
            if (saved) blocker.proceed();
            else blocker.reset();
          })
          .finally(() => setSaving(false));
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
