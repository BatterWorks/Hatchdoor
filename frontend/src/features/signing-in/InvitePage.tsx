import type { ReactNode } from "react";

import { FirstWayIn } from "./FirstWayIn";
import { DeadLinkPage, SentLink, type LiveLink } from "./SentLink";
import { checkInvite, join, type Invited } from "./signInApi";
import { useFirstWayIn } from "./useFirstWayIn";

const THING = "invite";

/** `/invite#<code>`, on which someone an admin added chooses how they sign
 * in. */
export function InviteRoute({
  onSignedIn,
  onLeave,
  demo,
}: {
  onSignedIn: () => void;
  onLeave: () => void;
  demo: ReactNode;
}) {
  return (
    <SentLink
      check={checkInvite}
      thing={THING}
      demo={demo}
      onLeave={onLeave}
      dead={
        <DeadLinkPage thing={THING} onLeave={onLeave}>
          <p className="access-text">
            It was used already, it is more than 7 days old, or an admin made a
            newer one or cancelled it.
          </p>
          <p className="access-text">
            If you already chose your password with it, just sign in. Otherwise
            ask the admin who sent it for a new one.
          </p>
        </DeadLinkPage>
      }
    >
      {(link) => (
        // Another link opened in the same tab is another person's.
        <JoinPage key={link.code} link={link} onSignedIn={onSignedIn} />
      )}
    </SentLink>
  );
}

function JoinPage({
  link: {
    code,
    about: {
      sign_in_name: name,
      invited_by: admin,
      code_optional: codeOptional,
    },
    onDeadLink,
    onChanged,
  },
  onSignedIn,
}: {
  link: LiveLink<Invited>;
  onSignedIn: () => void;
}) {
  const joining = useFirstWayIn({
    finish: async (chosen) => {
      const answer = await join(code, { name, ...chosen });
      if (answer.refused?.code === "sign_in_name_changed") {
        const now = await checkInvite(code);
        if (typeof now === "object") {
          onChanged(now);
        }
      }
      return answer;
    },
    deadLinkCode: "invite_link_dead",
    codeOptional,
    onSignedIn,
    onDeadLink,
  });
  return (
    <FirstWayIn
      joining={joining}
      name={name}
      // One that ends here has no steps to count.
      steps={[
        joining.endsWithPassword ? undefined : "Step 1 of 2",
        "Step 2 of 2",
      ]}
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
              {codeOptional
                ? " An admin decided you don't need a code from your phone, so your password has to be longer."
                : null}
            </p>
          </>
        ),
      }}
      end="Start using Hatchdoor"
    />
  );
}
