import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { isDemoRefusal } from "../../lib/nothingChanges";
import {
  SettingsModal,
  UnsavedAreLost,
  useHasUnsavedSettings,
} from "../settings";
import { DigitsField, PasswordField } from "./AccessBox";
import { RefusedOnADemo } from "./DemoRefusal";
import { ErrorLine, SlowedLine } from "./ErrorLine";
import { prove, say, type OwnPage } from "./ownPage";
import { leaveToProve } from "./serviceTrip";
import type { Refusal } from "./signInApi";
import { useProof, type Proof } from "./useProof";
import { sendLabel } from "./useSlowed";
import { useStillHere } from "./useStillHere";

const LABELS = {
  code: "The code from your phone",
  password: "Your password",
};

/** The question before a trip to the outside sign-in service, whose fresh
 * sign-in is the proof of someone who has no app. */
function GoAndProve({
  service,
  to,
  hasTyped = false,
  onCancel,
}: {
  /** `null` once it is not connected any more. */
  service: string | null;
  /** Whether the form it is asked on holds something by now. */
  hasTyped?: boolean;
  /** Where to go on after it, when that is not this page. */
  to?: string;
  onCancel: () => void;
}) {
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [busy, setBusy] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const stillHere = useStillHere();
  const hasUnsaved = useHasUnsavedSettings();
  const title = service
    ? `Sign in at ${service} once more`
    : "Hatchdoor can't check that it's you";
  const go = async () => {
    setRefusal(null);
    setBusy(true);
    const refused = await leaveToProve(to);
    if (stillHere.current) {
      setBusy(false);
      setRefusal(refused);
    }
  };
  return (
    <SettingsModal
      label={title}
      className="own-dialog"
      onClose={onCancel}
      closeDisabled={busy}
      initialFocus={heading}
    >
      <h3 ref={heading} tabIndex={-1}>
        {title}
      </h3>
      {service ? (
        <>
          <p>
            Someone else could misuse this, so Hatchdoor checks that it's really
            you. You come straight back here.
          </p>
          {hasTyped ? (
            <p>What you filled in on this form is not kept.</p>
          ) : null}
          {hasUnsaved ? <UnsavedAreLost /> : null}
          <p className="settings-row-help">
            You won't be asked again for 15 minutes.
          </p>
        </>
      ) : (
        <p>
          The service you sign in with is no longer connected to this server.
          Ask an admin for a reset link, or run the command on the server that
          prints one.
        </p>
      )}
      {isDemoRefusal(refusal) ? (
        <RefusedOnADemo onClose={onCancel} />
      ) : (
        <>
          <ErrorLine message={refusal?.message ?? null} />
          <div className="settings-modal-actions">
            <button
              type="button"
              className="settings-btn"
              onClick={onCancel}
              disabled={busy}
            >
              Cancel
            </button>
            {service ? (
              <button
                type="button"
                className="settings-btn settings-btn-hot"
                onClick={() => void go()}
                disabled={busy}
              >
                Go to {service}
              </button>
            ) : null}
          </div>
        </>
      )}
    </SettingsModal>
  );
}

/** For someone who forgot the password that would prove it. */
const ForgotIt = ({ proof }: { proof: Proof }) =>
  proof.by === "password" && proof.service ? (
    <p className="settings-row-help">
      Forgot it?{" "}
      <button
        type="button"
        className="settings-link"
        onClick={() => proof.setIsLeaving(true)}
      >
        Sign in at {proof.service} once more
      </button>{" "}
      instead.
    </p>
  ) : null;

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
    label: LABELS[proof.by === "password" ? "password" : "code"],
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

/** The field while the proof is needed, and that the form has to wait. A proof
 * at the outside service leaves the page, so a form that opens needing one asks
 * at once, before anything is typed. One nobody opened (`isUnasked`), or that
 * comes to need it later, says so and asks when it is sent. */
export function ProofField({
  proof,
  isUnasked = false,
}: {
  proof: Proof;
  isUnasked?: boolean;
}) {
  const isElsewhere = proof.needed && proof.by === "service";
  const { setIsLeaving } = proof;
  const [isAtOnce, setIsAtOnce] = useState(isElsewhere && !isUnasked);
  useEffect(() => {
    if (isAtOnce) {
      setIsLeaving(true);
    }
    // As the form opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <>
      {isElsewhere ? (
        <p className="settings-notice settings-notice-warn">
          {proof.service ? (
            <>
              Hatchdoor first checks that it's you.{" "}
              <button
                type="button"
                className="settings-link"
                onClick={() => setIsLeaving(true)}
              >
                Sign in at {proof.service} once more
              </button>
            </>
          ) : (
            "Hatchdoor can't check that it's you: the service you sign in with is no longer connected to this server."
          )}
        </p>
      ) : proof.needed ? (
        <div className="proof-field">
          <TypedProof proof={proof} hint="Then not again for 15 minutes." />
          <ForgotIt proof={proof} />
        </div>
      ) : null}
      {proof.needed && proof.isLeaving ? (
        <GoAndProve
          service={proof.service}
          hasTyped={!isAtOnce}
          onCancel={() => {
            setIsAtOnce(false);
            setIsLeaving(false);
          }}
        />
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
  /** What the page says once it is made, if anything. A function when that
   * depends on what the change did. */
  done: Exclude<ReactNode, (...args: never) => unknown> | (() => ReactNode);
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
      say(typeof done === "function" ? done() : done);
    } else if (!proof.refused(refusal)) {
      setError(refusal.message);
    }
  };
  if (proof.needed && proof.isLeaving) {
    return (
      <GoAndProve
        service={proof.service}
        onCancel={() => proof.setIsLeaving(false)}
      />
    );
  }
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
        {proof.needed && proof.by === "service" && proof.service ? (
          <p className="settings-row-help">
            Next, you sign in at {proof.service} once more.
          </p>
        ) : (
          <ProofField proof={proof} isUnasked />
        )}
        {proof.isRefusedOnADemo ? (
          <RefusedOnADemo onClose={onCancel} />
        ) : (
          <>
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
          </>
        )}
      </form>
    </SettingsModal>
  );
}

/** The proof alone, before a change that cannot ask for it at its end. */
export function ProofDialog({
  page,
  to,
  onProved,
  onCancel,
}: {
  page: OwnPage;
  /** Where to go on after a proof at the outside service, when that is not this
   * page. */
  to?: string;
  onProved: () => void;
  onCancel: () => void;
}) {
  const proof = useProof(page);
  const label = LABELS[proof.by === "password" ? "password" : "code"];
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
  if (proof.by === "service" || proof.isLeaving) {
    return (
      <GoAndProve
        service={proof.service}
        to={to}
        onCancel={() =>
          proof.by === "service" ? onCancel() : proof.setIsLeaving(false)
        }
      />
    );
  }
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
        <ForgotIt proof={proof} />
        <SlowedLine slowed={proof.slowed} />
        {proof.isRefusedOnADemo ? (
          <RefusedOnADemo onClose={onCancel} />
        ) : (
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
        )}
      </form>
    </SettingsModal>
  );
}
