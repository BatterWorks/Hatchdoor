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
import { ChooseWayIn } from "./ChooseWayIn";
import { FirstWayIn } from "./FirstWayIn";
import {
  forgetTrip,
  leaveToSetUp,
  noted,
  noteTripFailure,
  tripFailure,
  type TripFailure,
} from "./serviceTrip";
import { DamagedPage } from "./SignInPage";
import {
  agentsOf2xLast,
  checkSetupCode,
  finishSetup,
  readSession,
  type SetupLink,
  wasJustUpdated,
} from "./signInApi";
import { END_OF_SETUP, useFirstWayIn } from "./useFirstWayIn";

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
  const [service, setService] = useState<string | null>(null);
  const [updated, setUpdated] = useState(false);
  const [agentsLast, setAgentsLast] = useState<string | null>(null);
  // The outside service can have sent the reader back without letting them in.
  const [failure] = useState(tripFailure);
  useEffect(() => () => noteTripFailure(null), []);
  const check = useCallback(() => {
    let gone = false;
    void (async () => {
      const answer = await checkSetupCode(code);
      const session = answer === "live" ? await readSession() : null;
      if (!gone) {
        setService(session?.sign_in_service ?? null);
        setUpdated(wasJustUpdated(session));
        setAgentsLast(agentsOf2xLast(session));
        setLink(answer);
      }
    })();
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
          service={service}
          updated={updated}
          agentsLast={agentsLast}
          failure={failure}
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
  service,
  updated,
  agentsLast,
  failure,
  onSignedIn,
  onDeadLink,
}: {
  code: string;
  /** The outside sign-in service of this server, by name. */
  service: string | null;
  /** It ran 2.x with a web token until now. */
  updated: boolean;
  /** How long the agents of 2.x keep working, when there were any. */
  agentsLast: string | null;
  failure: TripFailure | null;
  onSignedIn: () => void;
  onDeadLink: () => void;
}) {
  // Back from the service, they had chosen a name.
  const [name, setName] = useState(() => {
    const trip = noted();
    return service && trip.to === `/setup#${code}` ? (trip.name ?? "") : "";
  });
  const [step, setStep] = useState<"name" | "choice" | "password">(
    name === "" ? "name" : "choice",
  );
  const steps = service ? 4 : 3;
  const [error, setError] = useState<string | null>(null);
  const nameField = useRef<HTMLInputElement>(null);
  const chosenName = name.trim();
  const joining = useFirstWayIn({
    finish: (chosen) => finishSetup(code, { name: chosenName, ...chosen }),
    deadLinkCode: "setup_link_dead",
    onSignedIn,
    onDeadLink,
    onNameRefused: (message) => refuseName(message),
  });
  const goToName = () => {
    // A reload asks for the name again: it can be another one by then.
    forgetTrip();
    setStep("name");
  };
  const refuseName = (message: string) => {
    setError(message);
    goToName();
  };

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
      setStep(service ? "choice" : "password");
    }
  };

  if (step === "choice" && service) {
    return (
      <ChooseWayIn
        step={`Step 2 of ${steps}`}
        service={service}
        failure={failure}
        leave={(another) => leaveToSetUp(code, chosenName, another)}
        onRefused={(refused) => {
          if (refused.code === "setup_link_dead") {
            onDeadLink();
          } else if (refused.field === "sign_in_name") {
            refuseName(refused.message);
          } else {
            return false;
          }
          return true;
        }}
        onPassword={() => setStep("password")}
        onBack={goToName}
      />
    );
  }
  if (step === "password") {
    return (
      <FirstWayIn
        joining={joining}
        name={chosenName}
        steps={[`Step ${steps - 1} of ${steps}`, `Step ${steps} of ${steps}`]}
        end={END_OF_SETUP}
        onBack={() => {
          joining.backToPassword();
          if (service) {
            setStep("choice");
          } else {
            goToName();
          }
        }}
      />
    );
  }
  return (
    <AccessPage
      key="name"
      step={`Step 1 of ${steps}`}
      title={updated ? "Hatchdoor was updated" : "Set up this Hatchdoor"}
    >
      {updated ? (
        <>
          <p className="access-text">
            Everyone now signs in with a name of their own, and you go first.
            This step is for the person who runs this server. If that is someone
            else, close this page and tell them.
          </p>
          <p className="access-text">
            Your Vaults stay where they are, and they will be yours.{" "}
            {agentsLast ? `Your agents keep working for ${agentsLast}. ` : null}
            The access token you used until now stops once you finish.
          </p>
        </>
      ) : (
        <p className="access-text">
          You opened the setup link, so you become the first admin. An admin
          adds the other people and changes the settings.
        </p>
      )}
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
