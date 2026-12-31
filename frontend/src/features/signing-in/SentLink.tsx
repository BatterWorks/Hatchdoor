import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router-dom";

import { UiButton } from "../../components/ui";
import { AccessError, AccessPage } from "./AccessBox";
import { DamagedPage } from "./SignInPage";
import { readSession, signOut, type CheckedLink } from "./signInApi";

/** What the page of a link that works gets. */
export type LiveLink<T> = {
  code: string;
  /** What the server said about the link. */
  about: T;
  onDeadLink: () => void;
  /** The server says something else about it now. */
  onChanged: (about: T) => void;
};

/**
 * The page a link opens that an admin sent to one person, `/invite#<code>` or
 * `/reset#<code>`. The code sits behind the `#`, as in a setup link. Only
 * finishing uses the link up, so someone else who is signed in here is asked
 * first. `demo` is what a demo shows here: it has no people.
 */
export function SentLink<T extends { sign_in_name: string }>({
  check: ask,
  thing,
  dead,
  demo,
  onLeave,
  children,
}: {
  /** One function for as long as the page is open. */
  check: (code: string) => Promise<CheckedLink<T>>;
  /** What the link is called, as in "Your invite". */
  thing: string;
  /** What a link that no longer works shows. */
  dead: ReactNode;
  demo: ReactNode;
  /** To the app, or its sign-in page. */
  onLeave: () => void;
  children: (link: LiveLink<T>) => ReactNode;
}) {
  const code = useLocation().hash.slice(1);
  const [link, setLink] = useState<CheckedLink<T> | null>(null);
  /** Who is signed in to this browser already. */
  const [other, setOther] = useState<string | null>(null);
  const check = useCallback(() => {
    let gone = false;
    void (async () => {
      const answer = await ask(code);
      if (typeof answer !== "object") {
        if (!gone) {
          setLink(answer);
        }
        return;
      }
      const session = await readSession();
      if (!gone) {
        setOther(
          session?.state === "signed_in" ? session.person.sign_in_name : null,
        );
        // Without a session to go by, somebody could be signed in unasked.
        setLink(session ? answer : "unreachable");
      }
    })();
    return () => {
      gone = true;
    };
  }, [ask, code]);
  useEffect(check, [check]);

  switch (link) {
    case null:
      return <div className="access-page" aria-busy="true" />;
    case "demo":
      return demo;
    case "damaged":
      return <DamagedPage />;
    case "unreachable":
      return (
        <AccessPage title={`Your ${thing}`}>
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
      // The bare address is no link that died.
      return code === "" ? <Navigate to="/" replace /> : dead;
    default:
      return other !== null && other !== link.sign_in_name ? (
        <SomeoneElsePage
          thing={thing}
          name={link.sign_in_name}
          other={other}
          onLeave={onLeave}
          onSignedOut={() => setOther(null)}
        />
      ) : (
        children({
          code,
          about: link,
          onDeadLink: () => setLink("dead"),
          onChanged: (about) => {
            // Someone signed in here stays the same person under a new name.
            setOther((was) =>
              was === link.sign_in_name ? about.sign_in_name : was,
            );
            setLink(about);
          },
        })
      );
  }
}

function SomeoneElsePage({
  thing,
  name,
  other,
  onLeave,
  onSignedOut,
}: {
  thing: string;
  /** Whom the link is for. */
  name: string;
  other: string;
  onLeave: () => void;
  onSignedOut: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const goOn = async () => {
    setError(null);
    setBusy(true);
    const refused = await signOut();
    setBusy(false);
    if (refused) {
      setError(refused.message);
    } else {
      onSignedOut();
    }
  };
  return (
    <AccessPage title={`This ${thing} is for ${name}`}>
      <p className="access-text">
        You are signed in as <b>{other}</b> in this browser.
      </p>
      <p className="access-text">
        Opening the link didn't use it up, so you can still send it to {name}.
        If you are {name}, go on, and {other} gets signed out here.
      </p>
      <AccessError message={error} />
      <UiButton
        type="button"
        className="is-primary access-submit"
        onClick={onLeave}
        disabled={busy}
      >
        Back to my notes
      </UiButton>
      <UiButton
        type="button"
        className="access-submit"
        onClick={() => void goOn()}
        disabled={busy}
      >
        Sign {other} out and go on as {name}
      </UiButton>
    </AccessPage>
  );
}

/** Why a link that died did, and what to do now. */
export function DeadLinkPage({
  thing,
  onLeave,
  children,
}: {
  thing: string;
  onLeave: () => void;
  children: ReactNode;
}) {
  return (
    <AccessPage title={`This ${thing} no longer works`}>
      {children}
      <UiButton
        type="button"
        className="is-primary access-submit"
        onClick={onLeave}
      >
        Go to sign-in
      </UiButton>
    </AccessPage>
  );
}
