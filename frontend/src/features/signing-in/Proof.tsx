import { useRef, useState, type FormEvent, type ReactNode } from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { SettingsModal } from "../settings";
import { DigitsField, PasswordField } from "./AccessBox";
import { ErrorLine, SlowedLine } from "./ErrorLine";
import { prove, say, type OwnPage } from "./ownPage";
import type { Refusal } from "./signInApi";
import { useProof, type Proof } from "./useProof";
import { sendLabel } from "./useSlowed";
import { useStillHere } from "./useStillHere";

const LABELS = {
  code: "The code from your phone",
  password: "Your password",
};

/** The field itself: six digits, or the password of someone without a code. */
function TypedProof({
  proof,
  error = null,
  hint,
  onWhole,
}: {
  proof: Proof;
  error?: string | null;
  hint: string;
  /** The sixth digit was typed, where that sends the code. */
  onWhole?: (typed: string) => void;
}) {
  const field = {
    label: LABELS[proof.by],
    value: proof.typed,
    onChange: proof.setTyped,
    inputRef: proof.field,
    error: proof.error ?? error,
    hint,
    look: "settings" as const,
  };
  return proof.by === "password" ? (
    <PasswordField {...field} />
  ) : (
    <DigitsField {...field} onWhole={onWhole} />
  );
}

/** The field while the proof is needed, and that the form has to wait. */
export function ProofField({ proof }: { proof: Proof }) {
  return (
    <>
      {proof.needed ? (
        <div className="proof-field">
          <TypedProof proof={proof} hint="Then not again for 15 minutes." />
        </div>
      ) : null}
      <SlowedLine slowed={proof.slowed} />
    </>
  );
}

/** A question with a sensitive change behind its button, in a dialog. */
export function ProvedDialog({
  title,
  action,
  leave = "Cancel",
  isDanger = true,
  page,
  isProofAsked = true,
  run,
  done,
  onDone,
  onCancel,
  className,
  children,
}: {
  title: string;
  /** What the button says. */
  action: string;
  /** What the button that changes nothing says. */
  leave?: string;
  /** Whether it takes something away. */
  isDanger?: boolean;
  page: OwnPage | null;
  /** Whether this change asks for the proof. */
  isProofAsked?: boolean;
  /** Make the change, with the proof while one is needed. */
  run: (proof?: string) => Promise<Refusal | null>;
  /** What the page says once it is made, if anything. */
  done: string | null;
  onDone: () => void;
  onCancel: () => void;
  className?: string;
  children: ReactNode;
}) {
  const proof = useProof(page, isProofAsked);
  const stillHere = useStillHere();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // On a phone the keyboard would cover the question.
  const onPhone = useIsMobile(640);
  const heading = useRef<HTMLHeadingElement>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !proof.ready()) {
      return;
    }
    setError(null);
    setBusy(true);
    const refusal = await run(proof.given());
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say(done);
    } else if (!proof.refused(refusal)) {
      setError(refusal.message);
    }
  };
  return (
    <SettingsModal
      label={title}
      className={className}
      onClose={onCancel}
      closeDisabled={busy}
      initialFocus={proof.needed && !onPhone ? proof.field : heading}
    >
      <form
        className="settings-form"
        onSubmit={(event) => void submit(event)}
        noValidate
      >
        <h3 ref={heading} tabIndex={-1}>
          {title}
        </h3>
        {children}
        <ProofField proof={proof} />
        <ErrorLine message={error} />
        <div className="settings-modal-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={onCancel}
            disabled={busy}
          >
            {leave}
          </button>
          <button
            type="submit"
            className={`settings-btn settings-btn-${isDanger ? "danger" : "hot"}`}
            disabled={busy || proof.slowed.wait > 0}
          >
            {sendLabel(proof.slowed.wait, action)}
          </button>
        </div>
      </form>
    </SettingsModal>
  );
}

/** The proof alone, before a change that cannot ask for it at its end. */
export function ProofDialog({
  page,
  onProved,
  onCancel,
}: {
  page: OwnPage;
  onProved: () => void;
  onCancel: () => void;
}) {
  const proof = useProof(page);
  const label = LABELS[proof.by];
  const stillHere = useStillHere();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const give = async (typed: string) => {
    if (busy || proof.slowed.wait > 0) {
      return;
    }
    setError(null);
    setBusy(true);
    const refusal = await prove(typed);
    if (!stillHere.current) {
      return;
    }
    setBusy(false);
    if (!refusal) {
      onProved();
    } else if (!proof.refused(refusal)) {
      setError(refusal.message);
    }
  };
  return (
    <SettingsModal
      label={label}
      onClose={onCancel}
      closeDisabled={busy}
      initialFocus={proof.field}
    >
      <form
        className="settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (proof.ready()) {
            void give(proof.typed);
          }
        }}
        noValidate
      >
        <h3>{label}</h3>
        <p>
          Someone else could misuse this, so Hatchdoor checks that it's really
          you.{" "}
          {proof.by === "password"
            ? "Type your password again."
            : "Type the six digits your authenticator app shows."}
        </p>
        <TypedProof
          proof={proof}
          error={error}
          hint="You won't be asked again for 15 minutes."
          onWhole={(typed) => void give(typed)}
        />
        <SlowedLine slowed={proof.slowed} />
        <div className="settings-modal-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={onCancel}
            disabled={busy}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="settings-btn settings-btn-hot"
            disabled={busy || proof.slowed.wait > 0}
          >
            {sendLabel(proof.slowed.wait, "Go on")}
          </button>
        </div>
      </form>
    </SettingsModal>
  );
}
