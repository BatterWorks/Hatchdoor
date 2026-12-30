import { useEffect, useRef, useState, type FormEvent } from "react";

import { CONTEXTUAL_HELP } from "../help";
import {
  AccessError,
  AccessPage,
  KeepSignedIn,
  ManualLink,
  NameField,
  PasswordField,
  SubmitButton,
} from "./AccessBox";
import { readSession, signIn, type Session } from "./signInApi";

/** Shown when Hatchdoor itself refused a request for want of a sign-in: the
 * sign-in page, or why there is nobody to sign in as. */
export function SignedOutPage({ onSignedIn }: { onSignedIn: () => void }) {
  const [state, setState] = useState<Session["state"] | null>(null);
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
        if (session?.state === "signed_in") {
          signedIn.current();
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
      return <NotSetUpPage />;
    case "damaged":
      return <DamagedPage />;
    default:
      return <SignInPage onSignedIn={onSignedIn} />;
  }
}

function SignInPage({ onSignedIn }: { onSignedIn: () => void }) {
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [keep, setKeep] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const nameField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (name.trim() === "" || password === "") {
      setError("Type your sign-in name and your password.");
      (name.trim() === "" ? nameField : passwordField).current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const refused = await signIn({ name, password, keep });
    if (refused === null) {
      onSignedIn();
      return;
    }
    setBusy(false);
    setError(refused.message);
    if (refused.code === "wrong_name_or_password") {
      setPassword("");
      passwordField.current?.focus();
    }
  };

  return (
    <AccessPage
      title="Sign in"
      footLink={{
        label: helpOpen ? "Close this" : "Can't sign in?",
        onClick: () => setHelpOpen((open) => !open),
      }}
    >
      <form onSubmit={(event) => void submit(event)} noValidate>
        <AccessError message={error} />
        <NameField value={name} onChange={setName} inputRef={nameField} />
        <PasswordField
          value={password}
          onChange={setPassword}
          inputRef={passwordField}
        />
        <KeepSignedIn checked={keep} onChange={setKeep} />
        <SubmitButton busy={busy}>Sign in</SubmitButton>
      </form>
      {helpOpen ? (
        <div className="access-more">
          <p>
            <b>Forgot your password, or lost the phone with your codes?</b> Ask
            an admin of this Hatchdoor. They can send you a link to choose a new
            password, or clear the lost phone so you can add a new one.
          </p>
          <p>
            <b>You are the admin and there is nobody to ask?</b> Run a command
            on the server. It prints a link that lets you back in.{" "}
            <ManualLink to={CONTEXTUAL_HELP.gettingBackIn}>
              How to get back in
            </ManualLink>
          </p>
        </div>
      ) : null}
    </AccessPage>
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
        names the file.
      </p>
      <p>
        <ManualLink to={CONTEXTUAL_HELP.damagedPeopleFiles}>
          How to put a copy back
        </ManualLink>
      </p>
    </AccessPage>
  );
}
