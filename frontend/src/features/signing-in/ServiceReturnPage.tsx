import { useEffect, useRef, useState, type FormEvent } from "react";

import { UiButton } from "../../components/ui";
import {
  AccessError,
  AccessPage,
  DigitsField,
  KeepSignedIn,
  SubmitButton,
} from "./AccessBox";
import { AddAuthenticator } from "./AddAuthenticator";
import { isWholeCode, NOT_A_CODE } from "./digits";
import {
  comeBack,
  leaveToSignIn,
  noted,
  noteTripFailure,
  type Arrival,
  type CodeNeeded,
} from "./serviceTrip";
import { signInAfterService } from "./signInApi";
import { useSlowed } from "./useSlowed";

// What the service sent along counts once, and React runs an effect twice
// while developing.
let last: { search: string; arrival: Promise<Arrival> } | null = null;
const comeBackOnce = (search: string) => {
  if (last?.search !== search) {
    last = { search, arrival: comeBack(search) };
  }
  return last.arrival;
};

/** `/auth/callback`, where the outside sign-in service sends a browser back
 * to. It shows something only when the reader is not simply in. */
export function ServiceReturnRoute({
  onSignedIn,
  onLeave,
}: {
  /** Start the app over as whoever signed in, on the page at `to`. */
  onSignedIn: (to: string) => void;
  /** `said`: what that page says it did. */
  onLeave: (to: string, said?: string) => void;
}) {
  const [arrival, setArrival] = useState<Arrival | null>(null);
  const go = useRef({ onSignedIn, onLeave });
  useEffect(() => {
    go.current = { onSignedIn, onLeave };
  });
  const [search] = useState(() => window.location.search);
  useEffect(() => {
    if (search === "") {
      // Opened by hand, or loaded again.
      go.current.onLeave("/");
      return;
    }
    let gone = false;
    void comeBackOnce(search).then((came) => {
      if (gone) {
        return;
      }
      const { to, ties } = noted();
      switch (came.state) {
        case "signed_in":
          go.current.onSignedIn(to);
          break;
        case "tied":
          go.current.onLeave(
            to,
            `${came.service} is connected. You can sign in with it from now on.`,
          );
          break;
        case "refused":
          noteTripFailure({
            message: came.refused.message,
            ties,
            taken: came.refused.code === "account_taken",
          });
          go.current.onLeave(to);
          break;
        default:
          // A reload would hand over the same code again.
          window.history.replaceState(
            window.history.state,
            "",
            window.location.pathname,
          );
          setArrival(came);
      }
    });
    return () => {
      gone = true;
    };
  }, [search]);
  switch (arrival?.state) {
    case "code_needed":
      return (
        <CodeAfterService
          needed={arrival}
          onSignedIn={() => onSignedIn(noted().to)}
          onDead={(message) => {
            noteTripFailure({ message, ties: false });
            onLeave(noted().to);
          }}
        />
      );
    case "stranger":
      return (
        <StrangerPage
          service={arrival.service}
          account={arrival.account}
          onLeave={() => onLeave("/")}
        />
      );
    default:
      return <div className="access-page" aria-busy="true" />;
  }
}

/** The account there belongs to nobody here, and nobody is made for it. */
function StrangerPage({
  service,
  account,
  onLeave,
}: {
  service: string;
  account?: string;
  onLeave: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const tryAnother = async () => {
    setError(null);
    setBusy(true);
    const refused = await leaveToSignIn({ keep: noted().keep, another: true });
    setBusy(false);
    setError(refused?.message ?? null);
  };
  return (
    <AccessPage title="Nobody has added you here yet" takesFocus>
      <p className="access-text">
        {account ? (
          <>
            {service} says you are <b>{account}</b>, and that account belongs to
            nobody on this Hatchdoor.
          </>
        ) : (
          <>Your account at {service} belongs to nobody on this Hatchdoor.</>
        )}{" "}
        Only an admin can add people.
      </p>
      <p className="access-text">
        Ask the person who runs this Hatchdoor to add you. If you already have a
        password here, sign in with it and connect {service} on your own page.
      </p>
      <AccessError message={error} />
      <UiButton className="is-primary access-submit" onClick={onLeave}>
        Go to sign-in
      </UiButton>
      <UiButton
        className="access-submit"
        disabled={busy}
        onClick={() => void tryAnother()}
      >
        Try another {service} account
      </UiButton>
    </AccessPage>
  );
}

/** Why the sign-in there is not enough, as far as the service said how it
 * went. */
function whyACode({ service, words }: CodeNeeded): string {
  const easierToSteal = `That is easier to steal than a passkey, so Hatchdoor also asks for a code from your phone.`;
  const has = (word: string) => words.includes(word);
  return has("otp") && !has("pwd")
    ? `${service} signed you in with a one-time code. ${easierToSteal}`
    : has("pwd") && words.length === 1
      ? `${service} signed you in with a password alone. ${easierToSteal}`
      : `${service} signed you in, but didn't say that you used a passkey, or a password and a code. So Hatchdoor also asks for a code from your phone.`;
}

function CodeAfterService({
  needed,
  onSignedIn,
  onDead,
}: {
  needed: CodeNeeded;
  onSignedIn: () => void;
  /** It waited too long, and only another trip helps. */
  onDead: (message: string) => void;
}) {
  const { service, sign_in_name: name, authenticator } = needed;
  const [digits, setDigits] = useState("");
  const [keep, setKeep] = useState(noted().keep);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const slowed = useSlowed();
  const field = useRef<HTMLInputElement>(null);

  const take = async (typed: string) => {
    if (busy || slowed.wait > 0) {
      return;
    }
    if (!isWholeCode(typed)) {
      setError(NOT_A_CODE);
      field.current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const answer = await signInAfterService({
      digits: typed,
      key: authenticator?.key,
      keep,
    });
    if (!answer.refused) {
      onSignedIn();
      return;
    }
    setBusy(false);
    const { code, message } = answer.refused;
    if (code === "sign_in_trip_ended") {
      onDead(message);
      return;
    }
    if (!slowed.by(answer.refused)) {
      setError(message);
    }
    if (code !== null) {
      setDigits("");
      field.current?.focus();
    }
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void take(digits);
  };
  return (
    <AccessPage title={`One more thing, ${name}`} takesFocus>
      <p className="access-text">{whyACode(needed)}</p>
      <p className="access-text">
        Use a passkey at {service} and Hatchdoor won't ask for this.
      </p>
      <form onSubmit={submit} noValidate>
        <AccessError message={error} slowed={slowed} />
        {authenticator ? (
          <AddAuthenticator
            authenticator={authenticator}
            digits={digits}
            onDigits={setDigits}
            digitsRef={field}
            besides={service}
          />
        ) : (
          <DigitsField
            value={digits}
            onChange={setDigits}
            inputRef={field}
            hint="The ones your authenticator app shows for Hatchdoor."
            autoFocus
          />
        )}
        <KeepSignedIn checked={keep} onChange={setKeep} />
        <SubmitButton busy={busy} wait={slowed.wait}>
          Sign in
        </SubmitButton>
      </form>
    </AccessPage>
  );
}
