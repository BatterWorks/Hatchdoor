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
  ManualLink,
  NameField,
  SubmitButton,
} from "./AccessBox";
import { FirstWayIn } from "./FirstWayIn";
import { DamagedPage } from "./SignInPage";
import { checkSetupCode, finishSetup, type SetupLink } from "./signInApi";
import { useFirstWayIn } from "./useFirstWayIn";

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
  const [name, setName] = useState("");
  const [named, setNamed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameField = useRef<HTMLInputElement>(null);
  const chosenName = name.trim();
  const joining = useFirstWayIn({
    finish: (chosen) => finishSetup(code, { name: chosenName, ...chosen }),
    deadLinkCode: "setup_link_dead",
    onSignedIn,
    onDeadLink,
    onNameRefused: (message) => {
      setError(message);
      setNamed(false);
    },
  });

  const takeName = (event: FormEvent) => {
    event.preventDefault();
    const wrong =
      chosenName === ""
        ? "Pick a sign-in name first."
        : /\s/.test(chosenName)
          ? "A sign-in name has no spaces."
          : null;
    setError(wrong);
    if (wrong) {
      nameField.current?.focus();
    } else {
      setNamed(true);
    }
  };

  if (named) {
    return (
      <FirstWayIn
        joining={joining}
        name={chosenName}
        steps={["Step 2 of 3", "Step 3 of 3"]}
        end="Finish setup"
        onBack={() => {
          joining.backToPassword();
          setNamed(false);
        }}
      />
    );
  }
  return (
    <AccessPage key="name" step="Step 1 of 3" title="Set up this Hatchdoor">
      <p className="access-text">
        You opened the setup link, so you become the first admin. An admin adds
        the other people and changes the settings.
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
