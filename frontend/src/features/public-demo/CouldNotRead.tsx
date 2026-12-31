export const CouldNotRead = ({ onAgain }: { onAgain: () => void }) => (
  <div className="settings-notice settings-notice-err" role="alert">
    Could not read what visitors would see.{" "}
    <button type="button" className="settings-link" onClick={onAgain}>
      Try again
    </button>
  </div>
);
