import { useEffect, useState } from "react";
import { useLocation, useSearchParams } from "react-router-dom";

import { notifyUnauthorized } from "../../api/api";
import { sayRefusal } from "../../lib/nothingChanges";
import { isVisitor } from "../../lib/visiting";
import {
  ChangeKey,
  EndedKey,
  endsIn,
  isHeld,
  KeyNotice,
  MakeKey,
  OwnKeys,
  Pill,
  SharedTokenNotice,
  tokenFrom2x,
  usedWhen,
} from "../agent-keys";
import { KeptNotice, OpenLine, SettingsPart } from "../settings";
import { onDay, othersOf, tieName } from "./deviceWords";
import { ErrorLine } from "./ErrorLine";
import { joinNames } from "./joinNames";
import { EndOtherSignIns, EndSignIn, OwnDevices } from "./OwnDevices";
import {
  loadOwnPage,
  mayStopCodes,
  proofStands,
  say,
  useOwnPage,
  workingTie,
  type OwnPage,
  type OwnSignIn,
} from "./ownPage";
import { ConnectAccount, RemoveAccount } from "./OwnService";
import {
  AddPassword,
  ChangePassword,
  NewPhone,
  OwnWaysIn,
  RemovePassword,
  StopUsingCode,
} from "./OwnWaysIn";
import { ProofDialog } from "./Proof";
import { NEW_PHONE, PARTS, YOUR_PAGE, type Part } from "./ownParts";
import { noteTripFailure, tripFailure } from "./serviceTrip";
import { signOut } from "./signInApi";

/** The page under "You" in Settings: how a person signs in, where they are
 * signed in, the keys of their agents, and the way out. */
export function YourSignIn({
  arrivedWith = null,
}: {
  /** What the change that brought the reader here did. */
  arrivedWith?: string | null;
}) {
  const [arrival, setArrival] = useState(arrivedWith);
  const { page, answered, said } = useOwnPage();
  const [searchParams, setSearchParams] = useSearchParams();
  const location = useLocation();
  const asked = searchParams.get("open");
  const asksFor = PARTS.find((part) => part === asked) ?? null;
  // A key that is gone leaves the list it was in.
  const key = page?.agent_keys.find(({ id }) => id === searchParams.get("key"));
  const open =
    asksFor === "key" && !key
      ? "keys"
      : asksFor === "no-code" && !(page && mayStopCodes(page))
        ? "sign-in"
        : asksFor;
  /** The question that is open, and on which device. */
  const [asking, setAsking] = useState<
    OwnSignIn | "others" | "new-phone" | "tie" | "untie" | "no-password" | null
  >(() => (tripFailure()?.purpose === "tie" ? "tie" : null));
  // Why the trip to the outside sign-in service that just ended connected
  // nothing.
  const [failure, setFailure] = useState(() => {
    const last = tripFailure();
    return last?.purpose === "tie" ? last : null;
  });
  useEffect(() => () => noteTripFailure(null), []);
  // The browser's Back leaves a question behind with the part it was on.
  const [askedOn, setAskedOn] = useState(open);
  if (askedOn !== open) {
    setAskedOn(open);
    setAsking(null);
  }
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);

  const goTo = (
    part: Part | null,
    keyId?: string,
    { replace = false }: { replace?: boolean } = {},
  ) => {
    setArrival(null);
    say(null);
    setAsking(null);
    setSearchParams(
      {
        page: "you",
        ...(part ? { open: part } : {}),
        ...(keyId ? { key: keyId } : {}),
      },
      { state: { from: open }, replace },
    );
  };
  // A form goes back to the list it was opened from.
  const from = (location.state as { from?: Part | null } | null)?.from;
  const back = from === "devices" ? "devices" : "sign-in";

  if (!page) {
    return (
      <SettingsPart title={YOUR_PAGE} actions={<SignOut />}>
        {answered ? (
          <div className="settings-notice settings-notice-err" role="alert">
            Could not read how you sign in.{" "}
            <button
              type="button"
              className="settings-link"
              onClick={() => void loadOwnPage()}
            >
              Try again
            </button>
          </div>
        ) : null}
      </SettingsPart>
    );
  }
  const others = othersOf(page);
  // The server takes the ID from the sign-in, for what is the reader's own.
  const you = { id: "", name: page.sign_in_name, you: true };
  // Without a service there is no question to say it in.
  const lost = page.sign_in_service ? null : (failure?.message ?? null);
  const news = said ?? arrival ?? lost;
  const kept = news ? (
    <KeptNotice
      said={news}
      onClose={() => {
        setArrival(null);
        setFailure(null);
        say(null);
      }}
    />
  ) : null;
  switch (open) {
    case "sign-in":
      return (
        <SettingsPart
          key={open}
          title="How you sign in"
          notice={kept}
          back={{ label: YOUR_PAGE, onClick: () => goTo(null) }}
        >
          <OwnWaysIn
            page={page}
            onChangePassword={() => goTo("password")}
            onRemovePassword={() => {
              say(null);
              setAsking("no-password");
            }}
            onNoCode={() => goTo("no-code")}
            onTie={() => {
              say(null);
              setFailure(null);
              setAsking("tie");
            }}
            onUntie={() => {
              say(null);
              setAsking("untie");
            }}
            onNewPhone={() => {
              if (proofStands(page)) {
                goTo("new-phone");
              } else {
                say(null);
                setAsking("new-phone");
              }
            }}
          />
          {asking === "new-phone" ? (
            <ProofDialog
              page={page}
              to={NEW_PHONE}
              onProved={() => goTo("new-phone")}
              onCancel={() => setAsking(null)}
            />
          ) : asking === "tie" && page.sign_in_service ? (
            <ConnectAccount
              page={page}
              service={page.sign_in_service}
              failure={failure}
              onClose={() => setAsking(null)}
            />
          ) : asking === "no-password" ? (
            <RemovePassword
              page={page}
              service={workingTie(page) ?? "the sign-in service"}
              onCancel={() => setAsking(null)}
              onDone={() => setAsking(null)}
            />
          ) : asking === "untie" && page.tie ? (
            <RemoveAccount
              page={page}
              tie={page.tie}
              onCancel={() => setAsking(null)}
              onDone={() => setAsking(null)}
            />
          ) : null}
        </SettingsPart>
      );
    case "devices":
      return (
        <SettingsPart
          key={open}
          title="Where you are signed in"
          blurb="A device you no longer use can be signed out from here."
          notice={kept}
          back={{ label: YOUR_PAGE, onClick: () => goTo(null) }}
          actions={
            others.length > 0 ? (
              <button
                type="button"
                className="settings-btn"
                onClick={() => {
                  say(null);
                  setAsking("others");
                }}
              >
                Sign out everywhere else
              </button>
            ) : null
          }
        >
          <OwnDevices
            page={page}
            onEnd={(signIn) => {
              say(null);
              setAsking(signIn);
            }}
          />
          {asking === "others" ? (
            <EndOtherSignIns
              page={page}
              onCancel={() => setAsking(null)}
              onDone={() => setAsking(null)}
            />
          ) : typeof asking === "object" && asking ? (
            <EndSignIn
              page={page}
              signIn={asking}
              onCancel={() => setAsking(null)}
              onDone={() => setAsking(null)}
              onChangePassword={() => goTo("password")}
            />
          ) : null}
        </SettingsPart>
      );
    case "password":
      return <PasswordPart key={open} page={page} onLeave={() => goTo(back)} />;
    case "new-phone":
      return (
        <SettingsPart
          key={open}
          title={
            page.authenticator
              ? "Move your codes to a new phone"
              : "Set up a code from your phone"
          }
          back={{ label: "Back", onClick: () => goTo(back) }}
        >
          <NewPhone
            page={page}
            onCancel={() => goTo(back)}
            // Or the browser's Back would lead here again, and be sent on.
            onRefused={() => goTo(back, undefined, { replace: true })}
            onDone={() => goTo(back)}
          />
        </SettingsPart>
      );
    case "no-code":
      return (
        <SettingsPart
          key={open}
          title="Stop using a code?"
          back={{ label: "Back", onClick: () => goTo("sign-in") }}
        >
          <StopUsingCode
            page={page}
            onCancel={() => goTo("sign-in")}
            onDone={() => goTo("sign-in")}
          />
        </SettingsPart>
      );
    case "keys":
      return (
        <SettingsPart
          key={open}
          title="Agent keys"
          blurb="One key for each agent that works in your Vaults."
          notice={kept}
          back={{ label: YOUR_PAGE, onClick: () => goTo(null) }}
          actions={
            <button
              type="button"
              className="settings-btn settings-btn-hot"
              onClick={() => goTo("new-key")}
            >
              Make a key
            </button>
          }
        >
          <KeyNotice
            keys={page.agent_keys}
            switches={page.agents}
            isAdmin={page.admin}
          />
          <SharedTokenNotice keys={page.agent_keys} isAdmin={page.admin} />
          <OwnKeys
            keys={page.agent_keys}
            switches={page.agents}
            onOpen={({ id }) => goTo("key", id)}
          />
        </SettingsPart>
      );
    case "new-key":
      return (
        <MakeKey
          key={open}
          page={page}
          owner={you}
          back={{ label: "Back", onClick: () => goTo("keys") }}
        />
      );
    case "key":
      return key?.ended ? (
        <EndedKey
          agentKey={key}
          back={{ label: "Back", onClick: () => goTo("keys") }}
        />
      ) : key ? (
        <ChangeKey
          key={key.id}
          page={page}
          agentKey={key}
          owner={you}
          back={{ label: "Back", onClick: () => goTo("keys") }}
        />
      ) : null;
    default:
      return (
        <SettingsPart
          key="you"
          title={YOUR_PAGE}
          blurb={
            <>
              You are signed in as <b>{page.sign_in_name}</b>
              {page.admin ? ", an admin" : ""}.
            </>
          }
          notice={kept}
          actions={<SignOut />}
        >
          <OpenLine
            title="How you sign in"
            summary={waysIn(page)}
            mark={
              page.tie?.waiting ? (
                <Pill>{`${page.tie.service} waiting`}</Pill>
              ) : null
            }
            onOpen={() => goTo("sign-in")}
          />
          <OpenLine
            title="Where you are signed in"
            summary={devicesOf(page)}
            onOpen={() => goTo("devices")}
          />
          <OpenLine
            title="Agent keys"
            summary={keysOf(page)}
            mark={keyMark(page)}
            onOpen={() => goTo("keys")}
          />
        </SettingsPart>
      );
  }
}

/** The form for a new password, or for the first one. */
function PasswordPart({
  page,
  onLeave,
}: {
  page: OwnPage;
  onLeave: () => void;
}) {
  // It is on the page from the moment it counts, before this form is gone.
  const [isFirst] = useState(page.password === null);
  // The way out for someone who forgot it, asked on this page: the steps of
  // "That wasn't me" wait until the reader leaves it.
  const [isRemoving, setIsRemoving] = useState(false);
  return (
    <SettingsPart
      title={isFirst ? "Choose a password" : "Change your password"}
      back={{ label: "Back", onClick: onLeave }}
    >
      {isFirst ? (
        <AddPassword page={page} onCancel={onLeave} onDone={onLeave} />
      ) : (
        <ChangePassword
          page={page}
          onForgotten={() => setIsRemoving(true)}
          onCancel={onLeave}
          onDone={onLeave}
        />
      )}
      {isRemoving ? (
        <RemovePassword
          page={page}
          service={workingTie(page) ?? "the sign-in service"}
          onCancel={() => setIsRemoving(false)}
          onDone={onLeave}
        />
      ) : null}
    </SettingsPart>
  );
}

/** "A password, a code from your phone and Pocket ID: nora". */
function waysIn({ password, authenticator, tie }: OwnPage): string {
  const ways = joinNames([
    ...(password ? ["a password"] : []),
    ...(authenticator ? ["a code from your phone"] : []),
    ...(tie && !tie.waiting ? [tieName(tie)] : []),
  ]);
  return ways.charAt(0).toUpperCase() + ways.slice(1);
}

/** "3 devices, this one included". No visitor to a demo is on one of them. */
function devicesOf(page: OwnPage): string {
  const count = page.sign_ins.length;
  if (isVisitor()) {
    return count === 0 ? "Nowhere" : `${count} device${count === 1 ? "" : "s"}`;
  }
  return othersOf(page).length > 0
    ? `${count} devices, this one included`
    : "Only on this device";
}

/** "3 keys, Claude Code on the laptop used 20 minutes ago". */
function keysOf({ agent_keys }: OwnPage): string {
  const keys = agent_keys.filter((key) => !key.ended);
  if (keys.length === 0) {
    return "None yet";
  }
  const last = keys
    .filter((key) => key.last_used_at)
    .sort((a, b) => (a.last_used_at! < b.last_used_at! ? 1 : -1))[0];
  const count = `${keys.length} key${keys.length === 1 ? "" : "s"}`;
  return last ? `${count}, ${last.name} ${usedWhen(last)}` : count;
}

/** The one thing to know about the keys before opening their page. */
function keyMark({ agent_keys, agents }: OwnPage) {
  const token = tokenFrom2x(agent_keys);
  const word = token?.ends_at
    ? `2.x token ends ${onDay(token.ends_at)}`
    : !agents.connect
      ? "switched off"
      : agent_keys.some(endsIn)
        ? "one ends soon"
        : agent_keys.some((key) => isHeld(key, agents))
          ? "only reading for now"
          : null;
  return word ? <Pill>{word}</Pill> : null;
}

function SignOut() {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const leave = async () => {
    setError(null);
    setBusy(true);
    const refused = await signOut();
    setBusy(false);
    if (refused) {
      sayRefusal(refused, setError);
      return;
    }
    notifyUnauthorized();
  };
  return (
    <>
      <ErrorLine message={error} />
      <button
        type="button"
        className="settings-btn"
        onClick={() => void leave()}
        disabled={busy}
      >
        Sign out
      </button>
    </>
  );
}
