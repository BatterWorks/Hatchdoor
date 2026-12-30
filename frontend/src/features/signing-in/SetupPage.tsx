import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { Navigate, useLocation } from "react-router-dom";

import { UiButton } from "../../components/ui";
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
import { AddAuthenticator } from "./AddAuthenticator";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { missingChars, passwordHint, tooShort } from "./passwordRules";
import { DamagedPage } from "./SignInPage";
import {
  checkSetupCode,
  finishSetup,
  type NewAuthenticator,
  type SetupLink,
} from "./signInApi";

/**
 * `/setup#<code>`, which a setup link opens. The code sits behind the `#`,
 * which a browser never sends, so it is in no log; it goes to the server in a
 * request's body. `demo` is what a demo shows here: it has no setup.
 */
export function SetupRoute({
  onSignedIn,
  demo,
}: {
  onSignedIn: () => void;
  demo: ReactNode;
}) {
  const code = useLocation().hash.slice(1);
  const [link, setLink] = useState<SetupLink | null>(null);
  const check = useCallback(() => {
    let gone = false;
    void checkSetupCode(code).then((answer) => {
      if (!gone) {
        setLink(answer);
      }
    });
    return () => {
      gone = true;
    };
  }, [code]);
  useEffect(check, [check]);

  switch (link) {
    case null:
      return <div className="access-page" aria-busy="true" />;
    case "demo":
      return demo;
    case "live":
      return (
        <SetupPage
          code={code}
          onSignedIn={onSignedIn}
          onDeadLink={() => setLink("dead")}
        />
      );
    case "damaged":
      return <DamagedPage />;
    case "unreachable":
      return (
        <AccessPage title="Set up this Hatchdoor">
          <AccessError message="Could not reach the Hatchdoor server. It may be restarting." />
          <UiButton
            type="button"
            className="is-primary access-submit"
            onClick={check}
          >
            Try again
          </UiButton>
        </AccessPage>
      );
    case "dead":
      // The bare address is no link that died: the app says what to do.
      return code === "" ? <Navigate to="/" replace /> : <DeadSetupLinkPage />;
  }
}

function SetupPage({
  code,
  onSignedIn,
  onDeadLink,
}: {
  code: string;
  onSignedIn: () => void;
  onDeadLink: () => void;
}) {
  const [step, setStep] = useState<"name" | "password" | "phone">("name");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [authenticator, setAuthenticator] = useState<NewAuthenticator | null>(
    null,
  );
  const [digits, setDigits] = useState("");
  const [keep, setKeep] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // A setup whose answer got lost may well have been finished.
  const unanswered = useRef(false);
  const nameField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);
  const digitsField = useRef<HTMLInputElement>(null);

  const goTo = (next: typeof step, message: string | null = null) => {
    setError(message);
    setStep(next);
    setDigits("");
  };

  // Not while an answer is on its way, which says itself where to go.
  const back = (to: typeof step) => {
    if (!busy) {
      goTo(to);
    }
  };

  const takeName = (event: FormEvent) => {
    event.preventDefault();
    const typed = name.trim();
    const wrong =
      typed === ""
        ? "Pick a sign-in name first."
        : /\s/.test(typed)
          ? "A sign-in name has no spaces."
          : null;
    goTo(wrong ? "name" : "password", wrong);
    if (wrong) {
      nameField.current?.focus();
    }
  };

  /** Ask the server, with the digits once there are any. */
  const send = async (typed?: { digits: string; key: string }) => {
    setError(null);
    setBusy(true);
    const { refused } = await finishSetup(code, {
      name: name.trim(),
      password,
      keep,
      ...typed,
    });
    if (!refused) {
      onSignedIn();
      return;
    }
    setBusy(false);
    if (refused.code === null && typed) {
      unanswered.current = true;
    }
    if (refused.code === "authenticator_setup_needed") {
      // Going back and forth keeps the key their app may hold already, unless
      // it carries another name.
      const fresh = refused.authenticator ?? null;
      const nameIn = (address?: string) => address?.split("?")[0];
      setAuthenticator((had) =>
        had && nameIn(had.address) === nameIn(fresh?.address) ? had : fresh,
      );
      goTo("phone");
    } else if (refused.code === "setup_link_dead") {
      // After a lost answer the app knows better what comes next: the sign-in
      // page, once there is somebody to sign in as.
      (unanswered.current ? onSignedIn : onDeadLink)();
    } else if (refused.field === "sign_in_name") {
      goTo("name", refused.message);
    } else if (refused.field === "password") {
      goTo("password", refused.message);
      passwordField.current?.focus();
    } else {
      setError(refused.message);
      if (refused.code === "wrong_authenticator_code") {
        setDigits("");
        digitsField.current?.focus();
      }
    }
  };

  const takePassword = (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    if (missingChars(password) > 0) {
      setError(tooShort());
      passwordField.current?.focus();
      return;
    }
    void send();
  };

  const finish = (event: FormEvent) => {
    event.preventDefault();
    if (busy || !authenticator) {
      return;
    }
    if (!isWholeCode(digits)) {
      setError(NOT_A_CODE);
      digitsField.current?.focus();
      return;
    }
    void send({ digits, key: authenticator.key });
  };

  if (step === "phone" && authenticator) {
    return (
      <AccessPage
        key="phone"
        step="Step 3 of 3"
        title="Add a code from your phone"
        takesFocus
        footLink={{ label: "Back", onClick: () => back("password") }}
      >
        <form onSubmit={finish} noValidate>
          <AccessError message={error} />
          <AddAuthenticator
            authenticator={authenticator}
            digits={digits}
            onDigits={setDigits}
            digitsRef={digitsField}
          />
          <KeepSignedIn checked={keep} onChange={setKeep} />
          <SubmitButton busy={busy}>Finish setup</SubmitButton>
        </form>
      </AccessPage>
    );
  }
  if (step === "name") {
    return (
      <AccessPage key="name" step="Step 1 of 3" title="Set up this Hatchdoor">
        <p className="access-text">
          You opened the setup link, so you become the first admin. An admin
          adds the other people and changes the settings.
        </p>
        <form onSubmit={takeName} noValidate>
          <AccessError message={error} />
          <NameField
            value={name}
            onChange={setName}
            inputRef={nameField}
            hint="Short, without spaces. Others here will see it."
          />
          <SubmitButton>Next</SubmitButton>
        </form>
      </AccessPage>
    );
  }
  return (
    <AccessPage
      key="password"
      step="Step 2 of 3"
      title="Choose a password"
      footLink={{ label: "Back", onClick: () => back("name") }}
    >
      <form onSubmit={takePassword} noValidate>
        <AccessError message={error} />
        {/* For a password manager, which saves the two together. */}
        <input
          type="text"
          name="username"
          autoComplete="username"
          value={name.trim()}
          readOnly
          hidden
        />
        <PasswordField
          value={password}
          onChange={setPassword}
          inputRef={passwordField}
          fresh
          autoFocus
          hint={passwordHint(password)}
        />
        <SubmitButton busy={busy}>Next</SubmitButton>
      </form>
    </AccessPage>
  );
}

function DeadSetupLinkPage() {
  return (
    <AccessPage title="This setup link no longer works">
      <p className="access-text">
        It was used already, or it is more than 24 hours old.
      </p>
      <p className="access-text">
        If someone finished the setup, ask them to add you. If nobody did, run
        the command on the server that makes a fresh link.
      </p>
      <p>
        <ManualLink to={CONTEXTUAL_HELP.freshSetupLink}>
          How to make a fresh link
        </ManualLink>
      </p>
    </AccessPage>
  );
}
