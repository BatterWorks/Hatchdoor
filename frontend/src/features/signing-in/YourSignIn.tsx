import { useEffect, useState } from "react";
import { useLocation, useSearchParams } from "react-router-dom";

import { notifyUnauthorized } from "../../api/api";
import {
  ChangeKey,
  EndedKey,
  endsIn,
  isHeld,
  KeyNotice,
  MakeKey,
  OwnKeys,
  Pill,
  usedWhen,
} from "../agent-keys";
import { KeptNotice, OpenLine, SettingsPart } from "../settings";
import { othersOf } from "./deviceWords";
import { ErrorLine } from "./ErrorLine";
import { EndOtherSignIns, EndSignIn, OwnDevices } from "./OwnDevices";
import {
  loadOwnPage,
  proofStands,
  say,
  useOwnPage,
  type OwnPage,
  type OwnSignIn,
} from "./ownPage";
import {
  ChangePassword,
  NewPhone,
  OwnWaysIn,
  StopUsingCode,
} from "./OwnWaysIn";
import { ProofDialog } from "./Proof";
import { PARTS, YOUR_PAGE, type Part } from "./ownParts";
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
  const mayStopCodes = page?.authenticator && !page.code_needed;
  const open =
    asksFor === "key" && !key
      ? "keys"
      : asksFor === "no-code" && !mayStopCodes
        ? "sign-in"
        : asksFor;
  /** The question that is open, and on which device. */
  const [asking, setAsking] = useState<
    OwnSignIn | "others" | "new-phone" | null
  >(null);
  // The browser's Back leaves a question behind with the part it was on.
  const [askedOn, setAskedOn] = useState(open);
  if (askedOn !== open) {
    setAskedOn(open);
    setAsking(null);
  }
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);

  const goTo = (part: Part | null, keyId?: string) => {
    setArrival(null);
    say(null);
    setAsking(null);
    setSearchParams(
      {
        page: "you",
        ...(part ? { open: part } : {}),
        ...(keyId ? { key: keyId } : {}),
      },
      { state: { from: open } },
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
  const news = said ?? arrival;
  const kept = news ? (
    <KeptNotice
      said={news}
      onClose={() => {
        setArrival(null);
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
            onNoCode={() => goTo("no-code")}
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
              onProved={() => goTo("new-phone")}
              onCancel={() => setAsking(null)}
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
          ) : asking && asking !== "new-phone" ? (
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
      return (
        <SettingsPart
          key={open}
          title="Change your password"
          back={{ label: "Back", onClick: () => goTo(back) }}
        >
          <ChangePassword
            page={page}
            onCancel={() => goTo(back)}
            onDone={() => goTo(back)}
          />
        </SettingsPart>
      );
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
            onOpen={() => goTo("sign-in")}
          />
          <OpenLine
            title="Where you are signed in"
            summary={
              others.length > 0
                ? `${page.sign_ins.length} devices, this one included`
                : "Only on this device"
            }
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

const waysIn = ({ authenticator }: OwnPage) =>
  authenticator ? "A password and a code from your phone" : "A password";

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
  const word = !agents.connect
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
      setError(refused.message);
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
