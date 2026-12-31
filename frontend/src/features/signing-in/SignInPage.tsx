import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { useNavigate } from "react-router-dom";

import { UiButton } from "../../components/ui";
import type { HeldEdit } from "../../lib/reloadGuard";
import { CONTEXTUAL_HELP } from "../help";
import {
  AccessError,
  AccessPage,
  DigitsField,
  KeepSignedIn,
  ManualLink,
  NameField,
  PasswordField,
  SubmitButton,
} from "./AccessBox";
import { AddAuthenticator } from "./AddAuthenticator";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { UpdatedPage } from "./UpdatedPage";
import {
  leaveToSignIn,
  noteTripFailure,
  SIGN_IN_PATH,
  tripFailure,
} from "./serviceTrip";
import {
  isDemo,
  readSession,
  signedOutHere,
  signIn,
  type NewAuthenticator,
  type Person,
  type Session,
  wasJustUpdated,
} from "./signInApi";
import { useSlowed } from "./useSlowed";

/** An edit that waits under the page while its writer signs in again. */
export type KeptEdit = HeldEdit & { person: string };

/** `/sign-in`, where the sign-in page is whatever the server does with it
 * elsewhere. `demo` is what a demo shows here: it has nobody to sign in. */
export function SignInRoute({
  onSignedIn,
  demo,
}: {
  onSignedIn: () => void;
  demo: ReactNode;
}) {
  const [onDemo, setOnDemo] = useState(false);
  useEffect(() => {
    let gone = false;
    void isDemo().then((is) => {
      if (!gone) {
        setOnDemo(is);
      }
    });
    return () => {
      gone = true;
    };
  }, []);
  return onDemo ? (
    demo
  ) : (
    <SignedOutPage
      kept={null}
      asksHere
      onSignedIn={onSignedIn}
      onSomeoneElse={() => {}}
    />
  );
}

/** Shown when Hatchdoor itself refused a request for want of a sign-in: the
 * sign-in page, or why there is nobody to sign in as. A server can skip that
 * page and go straight to the outside sign-in service. */
export function SignedOutPage({
  kept,
  asksHere = false,
  onSignedIn,
  onSomeoneElse,
}: {
  kept: KeptEdit | null;
  /** Never go straight to the service. */
  asksHere?: boolean;
  onSignedIn: (person: Person) => void;
  /** Whoever signs in next is not the writer of `kept`. */
  onSomeoneElse: () => void;
}) {
  const [state, setState] = useState<Session["state"] | null>(null);
  const [service, setService] = useState<string | null>(null);
  const [updated, setUpdated] = useState(false);
  const [isDirect, setIsDirect] = useState(false);
  // Not away from an edit that waits, and not again when the service just let
  // nobody in.
  const [maySkip, setMaySkip] = useState(
    () => !asksHere && kept === null && tripFailure() === null,
  );
  const signedIn = useRef(onSignedIn);
  useEffect(() => {
    signedIn.current = onSignedIn;
  });
  useEffect(() => {
    let gone = false;
    const look = () => {
      if (document.visibilityState === "hidden") {
        return;
      }
      void readSession().then((session) => {
        if (gone) {
          return;
        }
        // Without an answer the form is the best guess, and says itself
        // when the server is away.
        setState(session?.state ?? "signed_out");
        setService(session?.sign_in_service ?? null);
        setIsDirect(session?.sign_in_direct ?? false);
        setUpdated(wasJustUpdated(session));
        if (session?.state === "signed_in") {
          signedIn.current(session.person);
        }
      });
    };
    look();
    // Another tab may have signed in, or finished the setup, meanwhile.
    document.addEventListener("visibilitychange", look);
    return () => {
      gone = true;
      document.removeEventListener("visibilitychange", look);
    };
  }, []);
  switch (state) {
    case null:
    case "signed_in":
      return <div className="access-page" aria-busy="true" />;
    case "not_set_up":
      return updated ? (
        <UpdatedPage onDeadToken={() => setState("signed_out")} />
      ) : (
        <NotSetUpPage />
      );
    case "damaged":
      return <DamagedPage />;
    default:
      if (service && isDirect && maySkip) {
        return signedOutHere() ? (
          <SignedOutHerePage service={service} />
        ) : (
          <OnTheWay onStay={() => setMaySkip(false)} />
        );
      }
      return (
        <SignInPage
          service={service}
          kept={kept}
          onSignedIn={onSignedIn}
          onSomeoneElse={onSomeoneElse}
        />
      );
  }
}

/** Nothing to see while the browser goes to the service by itself. */
function OnTheWay({ onStay }: { onStay: () => void }) {
  const left = useRef(false);
  useEffect(() => {
    // React runs an effect twice while developing, and one trip is enough.
    if (left.current) {
      return;
    }
    left.current = true;
    void leaveToSignIn({ keep: false, isByItself: true }).then((refused) => {
      if (refused) {
        noteTripFailure({ message: refused.message, purpose: "sign-in" });
      }
      onStay();
    });
  });
  return <div className="access-page" aria-busy="true" />;
}

/** After signing out, on a server that would otherwise sign the reader back in
 * at once. */
function SignedOutHerePage({ service }: { service: string }) {
  const navigate = useNavigate();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const goBackIn = async () => {
    setError(null);
    setBusy(true);
    const refused = await leaveToSignIn({ keep: false });
    setBusy(false);
    setError(refused?.message ?? null);
  };
  return (
    <AccessPage title="You are signed out" takesFocus>
      <p className="access-text">
        You are signed out of Hatchdoor on this device.
      </p>
      <p className="access-text">
        {service} may still be signed in on this device. On a computer you
        share, sign out there too.
      </p>
      <AccessError message={error} />
      <UiButton
        className="is-primary access-submit"
        disabled={busy}
        onClick={() => void goBackIn()}
      >
        Sign in with {service}
      </UiButton>
      <UiButton
        className="access-submit"
        disabled={busy}
        onClick={() => void navigate(SIGN_IN_PATH)}
      >
        Use a password
      </UiButton>
    </AccessPage>
  );
}

type Step =
  | { at: "password" }
  | { at: "digits" }
  | { at: "phone"; authenticator: NewAuthenticator };

function SignInPage({
  service,
  kept,
  onSignedIn,
  onSomeoneElse,
}: {
  /** The outside sign-in service of this server, by name. */
  service: string | null;
  kept: KeptEdit | null;
  onSignedIn: (person: Person) => void;
  onSomeoneElse: () => void;
}) {
  const [step, setStep] = useState<Step>({ at: "password" });
  const [typedName, setTypedName] = useState("");
  const [password, setPassword] = useState("");
  const [digits, setDigits] = useState("");
  const [keep, setKeep] = useState(false);
  // The outside service can have sent the reader back without signing them in.
  const [error, setError] = useState(() => tripFailure()?.message ?? null);
  useEffect(() => () => noteTripFailure(null), []);
  const [busy, setBusy] = useState(false);
  const slowed = useSlowed();
  const [helpOpen, setHelpOpen] = useState(false);
  const nameField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);
  const digitsField = useRef<HTMLInputElement>(null);
  const name = kept ? kept.person : typedName.trim();

  const goTo = (next: Step, message: string | null = null) => {
    setError(message);
    setStep(next);
    setDigits("");
    setHelpOpen(false);
  };

  const someoneElse = () => {
    // The answer on its way may sign this browser in as the first person.
    if (busy) {
      return;
    }
    goTo({ at: "password" });
    setTypedName("");
    setPassword("");
    if (kept) {
      onSomeoneElse();
    }
  };

  /** Ask the server, with the digits once there are any. */
  const send = async (typed?: { digits: string; key?: string }) => {
    setError(null);
    setBusy(true);
    const answer = await signIn({ name, password, keep, ...typed });
    if (!answer.refused) {
      onSignedIn(answer.person);
      return;
    }
    setBusy(false);
    const { code, message, authenticator } = answer.refused;
    if (slowed.by(answer.refused)) {
      setDigits("");
      return;
    }
    switch (code) {
      case "authenticator_code_needed":
        goTo({ at: "digits" });
        break;
      case "authenticator_setup_needed":
        if (authenticator) {
          goTo({ at: "phone", authenticator });
        }
        break;
      case "wrong_authenticator_code":
        setError(message);
        setDigits("");
        digitsField.current?.focus();
        break;
      case "wrong_name_or_password":
        goTo({ at: "password" }, message);
        setPassword("");
        passwordField.current?.focus();
        break;
      default:
        setError(message);
    }
  };

  const takePassword = (event: FormEvent) => {
    event.preventDefault();
    if (busy || slowed.wait > 0) {
      return;
    }
    if (name === "" || password === "") {
      setError(
        kept
          ? "Type your password."
          : "Type your sign-in name and your password.",
      );
      (name === "" ? nameField : passwordField).current?.focus();
      return;
    }
    void send();
  };

  const goToService = async () => {
    setError(null);
    setBusy(true);
    const refused = await leaveToSignIn({ keep });
    setBusy(false);
    setError(refused?.message ?? null);
  };

  const takeDigits = (typed: string) => {
    if (busy || slowed.wait > 0) {
      return;
    }
    if (!isWholeCode(typed)) {
      setError(NOT_A_CODE);
      digitsField.current?.focus();
      return;
    }
    const key = step.at === "phone" ? step.authenticator.key : undefined;
    void send({ digits: typed, key });
  };
  const submitDigits = (event: FormEvent) => {
    event.preventDefault();
    takeDigits(digits);
  };

  const help = helpOpen ? <WaysBackIn /> : null;
  const helpLink = (label: string) => ({
    label: helpOpen ? "Close this" : label,
    onClick: () => setHelpOpen((open) => !open),
  });

  if (step.at === "digits") {
    return (
      <AccessPage
        key="digits"
        title="The code from your phone"
        footLink={helpLink("Lost your phone?")}
        otherLink={{ label: "Sign in as someone else", onClick: someoneElse }}
      >
        <p className="access-text">
          Open your authenticator app and type the six digits it shows for
          Hatchdoor.
        </p>
        <form onSubmit={submitDigits} noValidate>
          <AccessError message={error} slowed={slowed} />
          <DigitsField
            value={digits}
            onChange={setDigits}
            onWhole={takeDigits}
            inputRef={digitsField}
            autoFocus
          />
          <SubmitButton busy={busy} wait={slowed.wait}>
            Sign in
          </SubmitButton>
        </form>
        {help}
      </AccessPage>
    );
  }
  if (step.at === "phone") {
    return (
      <AccessPage key="phone" title={`One more thing, ${name}`} takesFocus>
        <p className="access-text">
          Your password is right, but you haven't added your phone yet.
        </p>
        <form onSubmit={submitDigits} noValidate>
          <AccessError message={error} slowed={slowed} />
          <AddAuthenticator
            authenticator={step.authenticator}
            digits={digits}
            onDigits={setDigits}
            digitsRef={digitsField}
          />
          <KeepSignedIn checked={keep} onChange={setKeep} />
          <SubmitButton busy={busy} wait={slowed.wait}>
            Sign in
          </SubmitButton>
        </form>
      </AccessPage>
    );
  }
  return (
    <AccessPage
      key={kept ? "again" : "password"}
      title={kept ? "Sign in again" : "Sign in"}
      footLink={
        kept
          ? { label: `Not ${kept.person}?`, onClick: someoneElse }
          : helpLink("Can't sign in?")
      }
    >
      {kept ? (
        <p className="access-text">
          Your sign-in ended, {kept.person}. What you were writing in{" "}
          <b>{kept.note}</b> is kept on this device and{" "}
          {kept.savesItself
            ? "saves once you're back in."
            : "is there once you're back in."}
        </p>
      ) : null}
      <form onSubmit={takePassword} noValidate>
        <AccessError message={error} slowed={slowed} />
        {kept ? (
          // For a password manager, which fills in the password of this name.
          <input
            type="text"
            name="username"
            autoComplete="username"
            value={kept.person}
            readOnly
            hidden
          />
        ) : (
          <NameField
            value={typedName}
            onChange={setTypedName}
            inputRef={nameField}
          />
        )}
        <PasswordField
          value={password}
          onChange={setPassword}
          inputRef={passwordField}
          autoFocus={kept !== null}
        />
        <KeepSignedIn checked={keep} onChange={setKeep} />
        <SubmitButton busy={busy} wait={slowed.wait}>
          Sign in
        </SubmitButton>
      </form>
      {service ? (
        <>
          <p className="access-or">or</p>
          <UiButton
            className="access-submit"
            disabled={busy}
            onClick={() => void goToService()}
          >
            Sign in with {service}
          </UiButton>
        </>
      ) : null}
      {help}
    </AccessPage>
  );
}

function WaysBackIn() {
  return (
    <div className="access-more">
      <p>
        <b>Forgot your password, or lost the phone with your codes?</b> Ask an
        admin of this Hatchdoor. They can send you a link to choose a new
        password, or clear the lost phone so you can add a new one.
      </p>
      <p>
        <b>You are the admin and there is nobody to ask?</b> Run a command on
        the server. It prints a link that lets you back in.{" "}
        <ManualLink to={CONTEXTUAL_HELP.gettingBackIn}>
          How to get back in
        </ManualLink>
      </p>
    </div>
  );
}

function NotSetUpPage() {
  return (
    <AccessPage title="This Hatchdoor isn't set up yet">
      <p className="access-text">
        The person who runs the server goes first, with a setup link.
      </p>
      <p className="access-text">
        Is that you? The link is in a file on the server, and Hatchdoor's log
        names the file. It works once, for 24 hours. A command on the server
        makes a fresh one.
      </p>
      <p>
        <ManualLink to={CONTEXTUAL_HELP.setupLink}>
          Where do I find the link?
        </ManualLink>
      </p>
    </AccessPage>
  );
}

/** The people files cannot be read (ADR-61). */
export function DamagedPage() {
  return (
    <AccessPage title="Nobody can sign in right now">
      <p className="access-text">
        A file this Hatchdoor needs to check sign-ins is damaged. That stops
        everyone, admins included. The notes are not touched.
      </p>
      <p className="access-text">
        Tell the person who runs the server. If that is you, the server's log
        names the file and the copies you can put back.
      </p>
      <p>
        <ManualLink to={CONTEXTUAL_HELP.damagedPeopleFiles}>
          How to put a copy back
        </ManualLink>
      </p>
    </AccessPage>
  );
}
