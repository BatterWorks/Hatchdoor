import { useEffect, useState } from "react";

import { notifyUnauthorized } from "../../api/api";
import { readSession, signOut, type Person } from "./signInApi";

/** The page under "You" in Settings: who is signed in here, and the way out. */
export function YourSignIn() {
  const [person, setPerson] = useState<Person | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let gone = false;
    void readSession().then((session) => {
      if (!gone && session?.state === "signed_in") {
        setPerson(session.person);
      }
    });
    return () => {
      gone = true;
    };
  }, []);

  const leave = async () => {
    setError(null);
    setBusy(true);
    const refused = await signOut();
    setBusy(false);
    if (refused) {
      setError(refused.message);
      return;
    }
    notifyUnauthorized();
  };

  return (
    <div className="settings-main">
      <div className="settings-sec-head">
        <div>
          <h2 className="settings-sec-title">Your sign-in</h2>
          <p className="settings-sec-blurb">
            {person ? (
              <>
                You are signed in as <b>{person.sign_in_name}</b>
                {person.admin ? ", an admin" : ""}.
              </>
            ) : null}
          </p>
        </div>
        <div className="settings-sec-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={() => void leave()}
            disabled={busy}
          >
            Sign out
          </button>
        </div>
      </div>
      {error ? (
        <div className="settings-notice settings-notice-err" role="alert">
          {error}
        </div>
      ) : null}
    </div>
  );
}
