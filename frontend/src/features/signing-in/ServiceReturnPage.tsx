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
  noteProofNews,
  noteTripFailure,
  SIGN_IN_PATH,
  type Arrival,
  type CodeNeeded,
} from "./serviceTrip";
import { signInAfterService, type Refusal } from "./signInApi";
import { END_OF_INVITE, END_OF_SETUP } from "./useFirstWayIn";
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
      // Opened by hand, or loaded again: a link still works then.
      go.current.onLeave(noted().to);
      return;
    }
    let gone = false;
    void comeBackOnce(search).then((came) => {
      if (gone) {
        return;
      }
      const { to, purpose } = noted();
      switch (came.state) {
        case "signed_in":
          go.current.onSignedIn(afterSignIn());
          break;
        case "proved":
          noteProofNews(
            `${came.service} confirmed that it's you. You can make your change now, and you won't be asked again for 15 minutes.`,
          );
          go.current.onLeave(to);
          break;
        case "tied":
          go.current.onLeave(
            to,
            `${came.service} is connected. You can sign in with it from now on.`,
          );
          break;
        case "refused":
          if (purpose === "proof") {
            noteProofNews(came.refused.message);
            go.current.onLeave(to);
            break;
          }
          noteTripFailure({
            message: came.refused.message,
            purpose,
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
          onSignedIn={() => onSignedIn(afterSignIn())}
          onBack={() => onLeave(noted().to)}
          onDead={({ message, code }) => {
            noteTripFailure({
              message,
              purpose: noted().purpose,
              taken: code === "account_taken",
            });
            onLeave(noted().to);
          }}
        />
      );
    case "stranger":
      return (
        <StrangerPage
          service={arrival.service}
          account={arrival.account}
          onLeave={() => onLeave(SIGN_IN_PATH)}
        />
      );
    default:
      return <div className="access-page" aria-busy="true" />;
  }
}

/** Where to go on once somebody is in. A link is used up by then. */
const afterSignIn = () => {
  const { to, purpose } = noted();
  return purpose === "link" ? "/" : to;
};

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

const ONLY_ANOTHER_TRIP = [
  "sign_in_trip_ended",
  "account_taken",
  "setup_link_dead",
  "invite_link_dead",
];

function CodeAfterService({
  needed,
  onSignedIn,
  onBack,
  onDead,
}: {
  needed: CodeNeeded;
  onSignedIn: () => void;
  /** To the page the trip began on. */
  onBack: () => void;
  /** It waited too long, or the link or the account went to somebody else
   * meanwhile. Only another trip helps. */
  onDead: (refused: Refusal) => void;
}) {
  const { purpose, to } = noted();
  // The steps of a link that led here.
  const link =
    purpose !== "link"
      ? null
      : to.startsWith("/setup")
        ? { step: "Step 3 of 3", end: END_OF_SETUP }
        : { step: "Step 2 of 2", end: END_OF_INVITE };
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
    if (code !== null && ONLY_ANOTHER_TRIP.includes(code)) {
      onDead(answer.refused);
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
    <AccessPage
      step={link?.step}
      title={link ? "Add a code from your phone" : `One more thing, ${name}`}
      takesFocus
      footLink={
        link
          ? {
              label: "Back",
              onClick: () => {
                if (!busy) {
                  onBack();
                }
              },
            }
          : undefined
      }
    >
      {link ? null : (
        <>
          <p className="access-text">{whyACode(needed)}</p>
          <p className="access-text">
            Use a passkey at {service} and Hatchdoor won't ask for this.
          </p>
        </>
      )}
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
        {link ? null : <KeepSignedIn checked={keep} onChange={setKeep} />}
        <SubmitButton busy={busy} wait={slowed.wait}>
          {link?.end ?? "Sign in"}
        </SubmitButton>
      </form>
    </AccessPage>
  );
}
