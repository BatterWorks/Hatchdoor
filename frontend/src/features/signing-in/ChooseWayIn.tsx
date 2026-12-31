import { useState, type ReactNode } from "react";

import { AccessError, AccessPage } from "./AccessBox";
import type { TripFailure } from "./serviceTrip";
import type { Refusal } from "./signInApi";

const ASK = "How do you want to sign in?";

/** The step of a setup or invite link on which someone chooses between a
 * password and the outside sign-in service. Pressing one goes on. */
export function ChooseWayIn({
  step,
  welcome,
  service,
  codeOptional = false,
  failure,
  onPassword,
  leave,
  onRefused,
  onBack,
}: {
  /** "Step 1 of 3". */
  step: string;
  /** What the page says first, when nothing came before it. */
  welcome?: { title: string; text: ReactNode };
  /** The name of the service. */
  service: string;
  /** Whether an admin excused them from a code. */
  codeOptional?: boolean;
  /** Why the trip that just ended let nobody in. */
  failure: TripFailure | null;
  onPassword: () => void;
  /** Go to the service. `another`: to pick another account there. */
  leave: (another: boolean) => Promise<Refusal | null>;
  /** Whether the page has somewhere better to say this refusal. */
  onRefused: (refused: Refusal) => boolean;
  onBack?: () => void;
}) {
  const [error, setError] = useState(failure?.message ?? null);
  const [busy, setBusy] = useState(false);
  const goThere = async () => {
    setError(null);
    setBusy(true);
    // Still signed in there with somebody else's account, they would come back
    // with the same one.
    const refused = await leave(failure?.taken ?? false);
    setBusy(false);
    if (refused && !onRefused(refused)) {
      setError(refused.message);
    }
  };
  return (
    <AccessPage
      key="choice"
      step={step}
      title={welcome?.title ?? ASK}
      takesFocus
      footLink={
        onBack && {
          label: "Back",
          onClick: () => {
            if (!busy) {
              onBack();
            }
          },
        }
      }
    >
      {welcome?.text}
      {welcome ? <h3 className="access-ask">{ASK}</h3> : null}
      <AccessError message={error} />
      <div className="access-choices">
        <button
          type="button"
          className="access-choice"
          disabled={busy}
          onClick={onPassword}
        >
          <b>With a password</b>
          <span>
            {codeOptional
              ? "You type it here."
              : "You type it here, followed by a code from your phone."}
          </span>
        </button>
        <button
          type="button"
          className="access-choice"
          disabled={busy}
          onClick={() => void goThere()}
        >
          <b>With {service}</b>
          <span>
            The sign-in you use for your other apps. No password to keep here.
          </span>
        </button>
      </div>
    </AccessPage>
  );
}
