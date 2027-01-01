import { NOTHING_CHANGES } from "../../lib/nothingChanges";

/** What a public demo says to a change, where the visitor made it (design
 * system, "Public demo"). */
export const DemoRefusal = () => (
  <div className="settings-notice settings-notice-refused" role="alert">
    {NOTHING_CHANGES}
  </div>
);

/** The end of a form that a demo refused. It takes the place of the buttons,
 * and of any error line: only the way out is left. */
export const RefusedOnADemo = ({ onClose }: { onClose: () => void }) => (
  <>
    <DemoRefusal />
    <div className="settings-modal-actions">
      {/* The button that had the keyboard is gone. */}
      <button
        type="button"
        className="settings-btn"
        autoFocus
        onClick={onClose}
      >
        Close
      </button>
    </div>
  </>
);
