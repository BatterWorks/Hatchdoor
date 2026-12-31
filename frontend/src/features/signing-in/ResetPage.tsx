import { useRef, useState, type FormEvent, type ReactNode } from "react";

import {
  AccessError,
  AccessPage,
  DigitsField,
  SubmitButton,
} from "./AccessBox";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { FirstWayIn } from "./FirstWayIn";
import { DeadLinkPage, SentLink, type LiveLink } from "./SentLink";
import {
  checkReset,
  finishReset,
  proveForReset,
  type GettingBackIn,
  type Refusal,
} from "./signInApi";
import { useFirstWayIn } from "./useFirstWayIn";
import { useSlowed } from "./useSlowed";

const THING = "reset link";
const DEAD = "reset_link_dead";

/** `/reset#<code>`, on which someone who cannot get in chooses a new
 * password. */
export function ResetRoute({
  onSignedIn,
  onLeave,
  demo,
}: {
  onSignedIn: () => void;
  onLeave: () => void;
  demo: ReactNode;
}) {
  return (
    <SentLink
      check={checkReset}
      thing={THING}
      demo={demo}
      onLeave={onLeave}
      dead={
        <DeadLinkPage thing={THING} onLeave={onLeave}>
          <p className="access-text">
            It was used already, it is more than 24 hours old, or an admin
            cancelled it or made a newer one.
          </p>
          <p className="access-text">
            Ask for a new one. If you never used the link and remember your old
            password after all, that one still works.
          </p>
        </DeadLinkPage>
      }
    >
      {(link) => (
        // Another link opened in the same tab is another person's.
        <GetBackIn key={link.code} link={link} onSignedIn={onSignedIn} />
      )}
    </SentLink>
  );
}

/** With the phone at hand its code comes first and the password after it.
 * Without one they choose a password and add the phone again. */
function GetBackIn({
  link: { code, about, onDeadLink, onChanged },
  onSignedIn,
}: {
  link: LiveLink<GettingBackIn>;
  onSignedIn: () => void;
}) {
  const {
    sign_in_name: name,
    authenticator_code_needed: codeNeeded,
    code_optional: codeOptional,
  } = about;
  /** What the server gave for the code from the phone. */
  const [proof, setProof] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  /** Ask again what the page has to ask. */
  const look = async () => {
    const now = await checkReset(code);
    if (typeof now === "object") {
      onChanged(now);
    }
  };
  const joining = useFirstWayIn({
    finish: async (chosen) => {
      const answer = await finishReset(
        code,
        { name, ...chosen },
        proof ?? undefined,
      );
      if (answer.refused?.code === "sign_in_name_changed") {
        await look();
      } else if (answer.refused?.code === "reset_proof_needed") {
        // The proof ran out, or their codes come from another app by now, or
        // from their first one.
        await look();
        setProof(null);
        setError(
          proof === null
            ? "You added a phone since you opened this link. Type the code it shows now."
            : "Your code no longer counts. Type the one your phone shows now.",
        );
      }
      return answer;
    },
    deadLinkCode: DEAD,
    endsWithPassword: codeNeeded,
    codeOptional,
    onSignedIn,
    onDeadLink,
  });

  const title = `Get back in, ${name}`;
  if (!codeNeeded) {
    return (
      <FirstWayIn
        joining={joining}
        name={name}
        steps={[
          joining.endsWithPassword ? undefined : "Step 1 of 2",
          "Step 2 of 2",
        ]}
        welcome={{
          title,
          text: (
            <p className="access-text">
              {codeOptional
                ? "This link lets you choose a new password. An admin decided you don't need a code from your phone, so it has to be longer."
                : "This link lets you choose a new password and add your phone again."}
            </p>
          ),
        }}
        isReset
        end="Save and sign in"
      />
    );
  }
  if (proof === null) {
    return (
      <CodeFirst
        title={title}
        error={error}
        onError={setError}
        prove={(digits) => proveForReset(code, digits)}
        onProved={(given) => {
          joining.backToPassword();
          setProof(given);
        }}
        onRefused={(refused) => {
          if (refused.code === DEAD) {
            joining.onLinkDied();
          } else if (refused.code === "authenticator_setup_needed") {
            // An admin removed the code since the page opened.
            void look();
          }
        }}
      />
    );
  }
  return (
    <FirstWayIn
      joining={joining}
      name={name}
      // The second is for a code that an admin removed just now.
      steps={["Step 2 of 2", "One more step"]}
      isReset
      end="Save and sign in"
      onBack={() => {
        setError(null);
        setProof(null);
      }}
    />
  );
}

function CodeFirst({
  title,
  error,
  onError,
  prove,
  onProved,
  onRefused,
}: {
  title: string;
  error: string | null;
  onError: (message: string | null) => void;
  prove: (digits: string) => Promise<{ proof: string } | Refusal>;
  onProved: (proof: string) => void;
  /** Besides saying why. */
  onRefused: (refused: Refusal) => void;
}) {
  const [digits, setDigits] = useState("");
  const [busy, setBusy] = useState(false);
  const slowed = useSlowed();
  const field = useRef<HTMLInputElement>(null);
  const take = async (typed: string) => {
    if (busy || slowed.wait > 0) {
      return;
    }
    if (!isWholeCode(typed)) {
      onError(NOT_A_CODE);
      field.current?.focus();
      return;
    }
    onError(null);
    setBusy(true);
    const answer = await prove(typed);
    setBusy(false);
    if ("proof" in answer) {
      onProved(answer.proof);
      return;
    }
    if (slowed.by(answer)) {
      setDigits("");
      return;
    }
    onError(answer.message);
    if (answer.code === "wrong_authenticator_code") {
      setDigits("");
      field.current?.focus();
    }
    onRefused(answer);
  };
  return (
    <AccessPage key="code" step="Step 1 of 2" title={title}>
      <p className="access-text">
        This link lets you choose a new password. Your phone proves that it's
        you.
      </p>
      <form
        onSubmit={(event: FormEvent) => {
          event.preventDefault();
          void take(digits);
        }}
        noValidate
      >
        <h3 className="access-ask">First, the code from your phone</h3>
        <p className="access-text">
          Open your authenticator app and type the six digits it shows for
          Hatchdoor.
        </p>
        <AccessError message={error} slowed={slowed} />
        <DigitsField
          value={digits}
          onChange={setDigits}
          onWhole={(typed) => void take(typed)}
          inputRef={field}
          autoFocus
          hint="Lost that phone too? Ask the admin to clear it, then open this link again."
        />
        <SubmitButton busy={busy} wait={slowed.wait}>
          Next
        </SubmitButton>
      </form>
    </AccessPage>
  );
}
