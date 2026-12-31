import { useEffect, useState, type ReactNode } from "react";

import { ChooseWayIn } from "./ChooseWayIn";
import { FirstWayIn } from "./FirstWayIn";
import { DeadLinkPage, SentLink, type LiveLink } from "./SentLink";
import {
  leaveToJoin,
  noteTripFailure,
  tripFailure,
  type TripFailure,
} from "./serviceTrip";
import { checkInvite, join, type Invited } from "./signInApi";
import { END_OF_INVITE, useFirstWayIn } from "./useFirstWayIn";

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
  // The outside service can have sent the reader back without letting them in.
  const [failure] = useState(tripFailure);
  useEffect(() => () => noteTripFailure(null), []);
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
        <JoinPage
          key={link.code}
          link={link}
          failure={failure}
          onSignedIn={onSignedIn}
        />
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
      sign_in_service: service,
    },
    onDeadLink,
    onChanged,
  },
  failure,
  onSignedIn,
}: {
  link: LiveLink<Invited>;
  failure: TripFailure | null;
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
  const [isChoosing, setIsChoosing] = useState(Boolean(service));
  const longer = codeOptional
    ? "An admin decided you don't need a code from your phone, so your password has to be longer."
    : null;
  const welcome = (ask: string, more: string | null = null) => ({
    title: `Welcome, ${name}`,
    text: (
      <>
        <p className="access-text">
          <b>{admin}</b> added you to this Hatchdoor. {ask}, and you're in.
        </p>
        <p className="access-text">
          Your sign-in name is <b>{name}</b>.{more ? ` ${more}` : null}
        </p>
      </>
    ),
  });
  if (service) {
    const steps = joining.endsWithPassword ? 2 : 3;
    return isChoosing ? (
      <ChooseWayIn
        step={`Step 1 of ${steps}`}
        welcome={welcome("Choose how you want to sign in")}
        service={service}
        codeOptional={codeOptional}
        failure={failure}
        leave={(another) => leaveToJoin(code, another)}
        onRefused={(refused) => {
          const isDead = refused.code === "invite_link_dead";
          if (isDead) {
            onDeadLink();
          }
          return isDead;
        }}
        onPassword={() => setIsChoosing(false)}
      />
    ) : (
      <FirstWayIn
        joining={joining}
        name={name}
        steps={[`Step 2 of ${steps}`, "Step 3 of 3"]}
        note={longer ?? undefined}
        end={END_OF_INVITE}
        onBack={() => {
          joining.backToPassword();
          setIsChoosing(true);
        }}
      />
    );
  }
  return (
    <FirstWayIn
      joining={joining}
      name={name}
      // One that ends here has no steps to count.
      steps={[
        joining.endsWithPassword ? undefined : "Step 1 of 2",
        "Step 2 of 2",
      ]}
      welcome={welcome("Choose a password", longer)}
      end={END_OF_INVITE}
    />
  );
}
