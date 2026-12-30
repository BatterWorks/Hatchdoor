import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router-dom";

import { UiButton } from "../../components/ui";
import { AccessError, AccessPage } from "./AccessBox";
import { FirstWayIn } from "./FirstWayIn";
import { DamagedPage } from "./SignInPage";
import {
  checkInvite,
  join,
  readSession,
  signOut,
  type Invited,
  type CheckedInvite,
} from "./signInApi";
import { useFirstWayIn } from "./useFirstWayIn";

/**
 * `/invite#<code>`, which the link an admin sends opens. The code sits behind
 * the `#`, as in a setup link. Only finishing uses the link up, so someone
 * else who is signed in here is asked first. `demo` is what a demo shows here:
 * it has no people to add.
 */
export function InviteRoute({
  onSignedIn,
  onLeave,
  demo,
}: {
  onSignedIn: () => void;
  /** To the app, or its sign-in page. */
  onLeave: () => void;
  demo: ReactNode;
}) {
  const code = useLocation().hash.slice(1);
  const [link, setLink] = useState<CheckedInvite | null>(null);
  /** Who is signed in to this browser already. */
  const [other, setOther] = useState<string | null>(null);
  const check = useCallback(() => {
    let gone = false;
    void (async () => {
      const answer = await checkInvite(code);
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
  }, [code]);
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
        <AccessPage title="Your invite">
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
      return code === "" ? (
        <Navigate to="/" replace />
      ) : (
        <DeadInvitePage onLeave={onLeave} />
      );
    default:
      return other !== null ? (
        <SomeoneElsePage
          invited={link}
          other={other}
          onLeave={onLeave}
          onSignedOut={() => setOther(null)}
        />
      ) : (
        <JoinPage
          // Another link opened in the same tab is another person's.
          key={code}
          code={code}
          invited={link}
          onSignedIn={onSignedIn}
          onDeadLink={() => setLink("dead")}
          onRenamed={setLink}
        />
      );
  }
}

function JoinPage({
  code,
  invited: { sign_in_name: name, invited_by: admin },
  onSignedIn,
  onDeadLink,
  onRenamed,
}: {
  code: string;
  invited: Invited;
  onSignedIn: () => void;
  onDeadLink: () => void;
  /** An admin gave them another name since the link was opened. */
  onRenamed: (invited: Invited) => void;
}) {
  const joining = useFirstWayIn({
    finish: async (chosen) => {
      const answer = await join(code, { name, ...chosen });
      if (answer.refused?.code === "sign_in_name_changed") {
        const now = await checkInvite(code);
        if (typeof now === "object") {
          onRenamed(now);
        }
      }
      return answer;
    },
    deadLinkCode: "invite_link_dead",
    onSignedIn,
    onDeadLink,
  });
  return (
    <FirstWayIn
      joining={joining}
      name={name}
      steps={["Step 1 of 2", "Step 2 of 2"]}
      welcome={{
        title: `Welcome, ${name}`,
        text: (
          <>
            <p className="access-text">
              <b>{admin}</b> added you to this Hatchdoor. Choose a password, and
              you're in.
            </p>
            <p className="access-text">
              Your sign-in name is <b>{name}</b>.
            </p>
          </>
        ),
      }}
      end="Start using Hatchdoor"
    />
  );
}

function SomeoneElsePage({
  invited: { sign_in_name: name },
  other,
  onLeave,
  onSignedOut,
}: {
  invited: Invited;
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
    <AccessPage title={`This invite is for ${name}`}>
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

function DeadInvitePage({ onLeave }: { onLeave: () => void }) {
  return (
    <AccessPage title="This invite no longer works">
      <p className="access-text">
        It was used already, it is more than 7 days old, or an admin made a
        newer one or cancelled it.
      </p>
      <p className="access-text">
        If you already chose your password with it, just sign in. Otherwise ask
        the admin who sent it for a new one.
      </p>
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
