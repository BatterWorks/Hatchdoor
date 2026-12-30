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
import { DamagedPage } from "./SignInPage";
import { checkSetupCode, finishSetup, type SetupLink } from "./signInApi";

const MIN_PASSWORD_CHARS = 8;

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
  const [onPassword, setOnPassword] = useState(false);
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [keep, setKeep] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // A setup whose answer got lost may well have been finished.
  const unanswered = useRef(false);
  const nameField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);

  const askForName = (message: string | null) => {
    setError(message);
    setOnPassword(false);
    nameField.current?.focus();
  };

  const takeName = (event: FormEvent) => {
    event.preventDefault();
    const typed = name.trim();
    if (typed === "") {
      askForName("Pick a sign-in name first.");
    } else if (/\s/.test(typed)) {
      askForName("A sign-in name has no spaces.");
    } else {
      setError(null);
      setOnPassword(true);
    }
  };

  const finish = async (event: FormEvent) => {
    event.preventDefault();
    if (missingChars(password) > 0) {
      setError(`Use at least ${MIN_PASSWORD_CHARS} characters.`);
      passwordField.current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const refused = await finishSetup(code, { name, password, keep });
    if (refused === null) {
      onSignedIn();
      return;
    }
    setBusy(false);
    if (refused.code === null) {
      unanswered.current = true;
    }
    if (refused.code === "setup_link_dead") {
      // After a lost answer the app knows better what comes next: the sign-in
      // page, once there is somebody to sign in as.
      (unanswered.current ? onSignedIn : onDeadLink)();
    } else if (refused.field === "sign_in_name") {
      askForName(refused.message);
    } else {
      setError(refused.message);
    }
  };

  if (!onPassword) {
    return (
      <AccessPage key="name" step="Step 1 of 2" title="Set up this Hatchdoor">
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
      step="Step 2 of 2"
      title="Choose a password"
      footLink={{ label: "Back", onClick: () => askForName(null) }}
    >
      <form onSubmit={(event) => void finish(event)} noValidate>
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
        <KeepSignedIn checked={keep} onChange={setKeep} />
        <SubmitButton busy={busy}>Finish setup</SubmitButton>
      </form>
    </AccessPage>
  );
}

/** Counted as the server counts them. */
function missingChars(password: string): number {
  return MIN_PASSWORD_CHARS - [...password.normalize("NFC")].length;
}

function passwordHint(password: string): string {
  const missing = missingChars(password);
  const now =
    password === ""
      ? "A few words in a row work well."
      : missing > 0
        ? `${missing} more to go.`
        : "Long enough.";
  return `At least ${MIN_PASSWORD_CHARS} characters. ${now}`;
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
