import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useNavigate } from "react-router-dom";

import { useNamesOf, type NoticedKey } from "../agent-keys";
import { CONTEXTUAL_HELP } from "../help";
import { SettingsModal } from "../settings";
import { ManualLink } from "./AccessBox";
import { onDay, othersOf, tieName } from "./deviceWords";
import { ErrorLine } from "./ErrorLine";
import { ListOf } from "./ListOf";
import { EndOtherSignIns } from "./OwnDevices";
import { RemoveAccount } from "./OwnService";
import {
  loadOwnPage,
  settleNotices,
  useOwnPageAsRead,
  type Notice,
  type OwnPage,
} from "./ownPage";
import { CHANGE_PASSWORD, isAStep, OWN_KEYS, PUBLIC_DEMO } from "./ownParts";
import { notesOpen, type PublicTime } from "./publicTime";
import { WhenPublic } from "./WhenPublic";

/** The way out of "That wasn't me", while it is being walked. */
type Steps = {
  notices: Notice[];
  passwordWas: string | null;
  /** Whether they went to look at their agent keys. */
  keysSeen: boolean;
};

/** Whether some other dialog waits for an answer. Two at once would fight
 * over the keyboard. */
const dialogIsOpen = () =>
  // The sheets of a phone's top bar stay in the page while they are closed.
  document.querySelector('[aria-modal="true"]:not([aria-hidden="true"])') !==
  null;

/** Do this once no other dialog is open. Gives what calls it off. */
function whenFree(then: () => void): () => void {
  let waiting: number | undefined;
  const look = () => {
    if (dialogIsOpen()) {
      waiting = window.setTimeout(look, 300);
    } else {
      then();
    }
  };
  look();
  return () => window.clearTimeout(waiting);
}

const idsOf = (page: OwnPage) => page.notices.map(({ id }) => id);

/**
 * "Since you were last here": what happened to how a person gets in while they
 * were away, asked once, on a device that did not do it itself. `children`,
 * What's new, waits until there is nothing left to ask.
 */
export function SinceLastVisit({ children }: { children: ReactNode }) {
  const { page, answered } = useOwnPageAsRead();
  const navigate = useNavigate();
  const location = useLocation();
  const [steps, setSteps] = useState<Steps | null>(null);
  // The notices there were at the last visit's start. One that comes in with
  // a change made here waits for the next one.
  const [due, setDue] = useState<string[] | null>(null);

  useEffect(() => {
    void loadOwnPage();
  }, []);
  // The first read that worked, which can come later than the first one.
  useEffect(
    () => (page && due === null ? whenFree(() => setDue(idsOf(page))) : void 0),
    [page, due],
  );
  // An app kept open on a phone is opened again without loading.
  useEffect(() => {
    let stop = () => {};
    let gone = false;
    const look = () => {
      if (document.visibilityState !== "visible") {
        return;
      }
      void loadOwnPage().then((read) => {
        if (read && !gone) {
          stop();
          stop = whenFree(() => setDue(idsOf(read)));
        }
      });
    };
    document.addEventListener("visibilitychange", look);
    return () => {
      gone = true;
      stop();
      document.removeEventListener("visibilitychange", look);
    };
  }, []);

  // Without the page What's new came through, and it stays until it is read.
  const [cameThrough, setCameThrough] = useState(false);
  if (answered && !page && !cameThrough) {
    setCameThrough(true);
  }

  const undecided = due === null && page && page.notices.length > 0;
  if (!answered || (undecided && !cameThrough)) {
    return null;
  }
  if (page && steps) {
    // Two of the steps are pages of their own, and this comes back after each.
    return isAStep(location.pathname + location.search) ? null : (
      <ShutThemOut
        page={page}
        steps={steps}
        onChangePassword={() => void navigate(CHANGE_PASSWORD)}
        onShowKeys={() => {
          setSteps({ ...steps, keysSeen: true });
          void navigate(OWN_KEYS);
        }}
        onDone={() => setSteps(null)}
      />
    );
  }
  const notices = page?.notices.filter(({ id }) => due?.includes(id)) ?? [];
  const ofDemo = notices.filter(({ what }) => what === "public_demo");
  if (ofDemo.length > 0) {
    return (
      <WasPublic
        notices={ofDemo}
        onShowDemo={() => void navigate(PUBLIC_DEMO)}
      />
    );
  }
  const ofToken = notices.filter(({ what }) => what === "key_from_2x");
  if (ofToken.length > 0) {
    return (
      <NewKeysNeeded
        notices={ofToken}
        onShowKeys={() => void navigate(OWN_KEYS)}
      />
    );
  }
  if (page && notices.length > 0) {
    return (
      <News
        notices={notices}
        onShowKeys={() => void navigate(OWN_KEYS)}
        onNotMe={() => {
          setSteps({
            notices,
            passwordWas: page.password?.changed_at ?? null,
            keysSeen: false,
          });
          void navigate("/settings?page=you");
        }}
      />
    );
  }
  return children;
}

/** Settle them, and say so when that did not work. */
function useSettle(notices: Notice[], mine: boolean, onSettled?: () => void) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const settle = async () => {
    setError(null);
    setBusy(true);
    const refusal = await settleNotices(notices, mine);
    setBusy(false);
    if (refusal) {
      setError(refusal.message);
    } else {
      onSettled?.();
    }
  };
  return {
    settle: () => void settle(),
    busy,
    error: <ErrorLine message={error} />,
  };
}

/** After an update from 2.x, whose one token every agent still has. Nobody did
 * it to the reader, so nothing asks whether it was them. */
function NewKeysNeeded({
  notices,
  onShowKeys,
}: {
  notices: Notice[];
  onShowKeys: () => void;
}) {
  const later = useSettle(notices, true);
  const showKeys = useSettle(notices, true, onShowKeys);
  const heading = useRef<HTMLHeadingElement>(null);
  const busy = later.busy || showKeys.busy;
  return (
    <SettingsModal
      label="Your agents need a new key"
      initialFocus={heading}
      className="settings-modal-form own-dialog"
    >
      <h3 ref={heading} tabIndex={-1}>
        Your agents need a new key
      </h3>
      <p>
        Your agents still share the one token from 2.x. It stops on{" "}
        <b>{onDay(notices[0].key?.ends_at ?? "")}</b>. Before then, make each
        agent a key of its own.
      </p>
      {later.error}
      {showKeys.error}
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn"
          onClick={later.settle}
          disabled={busy}
        >
          Later
        </button>
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={showKeys.settle}
          disabled={busy}
        >
          Go to my keys
        </button>
      </div>
    </SettingsModal>
  );
}

/** What visitors could look at while this server was a public demo. */
function WhatWasOpen({ time }: { time: PublicTime }) {
  const notes = notesOpen(time);
  return time.person ? (
    <>
      Anyone with the address could look around as {time.person}, without
      signing in. Nobody could change anything.
    </>
  ) : notes ? (
    <>
      Nobody was picked to look around as, so anyone with the address could read{" "}
      <b>{notes}</b>. Nobody could change anything.
    </>
  ) : (
    "Nobody was picked to look around as, and no Vault was on, so there was nothing to read."
  );
}

/** For each admin, once this server is no public demo any more. Nobody did it
 * to the reader's sign-in, so nothing asks whether it was them. */
function WasPublic({
  notices,
  onShowDemo,
}: {
  notices: Notice[];
  onShowDemo: () => void;
}) {
  const fine = useSettle(notices, true);
  const showDemo = useSettle(notices, true, onShowDemo);
  const heading = useRef<HTMLHeadingElement>(null);
  const busy = fine.busy || showDemo.busy;
  const times = notices.flatMap(({ id, public_demo: time }) =>
    time ? { ...time, id } : [],
  );
  return (
    <SettingsModal
      label="Since you were last here"
      initialFocus={heading}
      className="settings-modal-form own-dialog"
    >
      <h3 ref={heading} tabIndex={-1}>
        Since you were last here
      </h3>
      {times.map((time) => (
        <Fragment key={time.id}>
          <p className="own-news">
            This server was a <b>public demo</b> <WhenPublic time={time} />.
          </p>
          <p className="own-news">
            <WhatWasOpen time={time} />
          </p>
        </Fragment>
      ))}
      {times.some(({ person }) => !person) ? (
        <p className="own-news">
          Didn't expect this? The switch is in the setup file on the server, so
          someone who can reach that file turned it on.
        </p>
      ) : null}
      {fine.error}
      {showDemo.error}
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn"
          onClick={showDemo.settle}
          disabled={busy}
        >
          What visitors could see
        </button>
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={fine.settle}
          disabled={busy}
        >
          Fine
        </button>
      </div>
    </SettingsModal>
  );
}

function News({
  notices,
  onNotMe,
  onShowKeys,
}: {
  notices: Notice[];
  onNotMe: () => void;
  onShowKeys: () => void;
}) {
  const { settle, busy, error } = useSettle(notices, true);
  // What an admin or an agent did to their keys was not them, and asks for no
  // steps.
  const isByOthers = notices.every(({ key, by }) => key && by);
  const showKeys = useSettle(notices, true, onShowKeys);
  // Never a button: this can open while somebody is typing.
  const heading = useRef<HTMLHeadingElement>(null);
  return (
    <SettingsModal
      label="Since you were last here"
      initialFocus={heading}
      className="settings-modal-form own-dialog"
    >
      <h3 ref={heading} tabIndex={-1}>
        Since you were last here
      </h3>
      {notices.map((notice, index) => (
        <p key={notice.id} className="own-news">
          <NewsLine notice={notice} before={notices[index - 1]} />
        </p>
      ))}
      {error}
      {showKeys.error}
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn"
          onClick={settle}
          disabled={busy || showKeys.busy}
        >
          {isByOthers ? "Fine" : "That was me"}
        </button>
        {isByOthers ? (
          <button
            type="button"
            className="settings-btn"
            onClick={showKeys.settle}
            disabled={busy || showKeys.busy}
          >
            See my keys
          </button>
        ) : (
          <button
            type="button"
            className="settings-btn settings-btn-danger"
            onClick={onNotMe}
            disabled={busy}
          >
            That wasn't me
          </button>
        )}
      </div>
    </SettingsModal>
  );
}

const WHAT_HAPPENED = {
  password_changed: "Your password was changed",
  password_added: "A password was added to your sign-in",
  password_removed: "Your password was removed",
  password_reset: "Your password was changed with a reset link",
  password_reset_from_server:
    "Your password was changed with a reset link made on the server",
  authenticator_added: "An authenticator app was added for your codes",
  authenticator_replaced: "Your codes were moved to another phone",
  code_given_up:
    "Your code from your phone was switched off and your password was changed",
};

/** What happened to the reader's account at the outside sign-in service. */
const DONE_TO_TIE = {
  tie_made: (service: string) =>
    `An account at ${service} was connected to your sign-in`,
  tie_removed: (service: string) =>
    `Your account at ${service} was removed from your sign-in`,
};

const DONE_TO_KEY = {
  key_made: "made",
  key_changed: "changed",
  key_cancelled: "cancelled",
};

/** "It can read Garden plans." */
function WhatItCan({ agentKey: { level, vaults } }: { agentKey: NoticedKey }) {
  const names = useNamesOf()(vaults);
  if (vaults !== "every" && !names) {
    return null;
  }
  const can = level === "read" ? "read" : "read and write in";
  const more =
    level === "admin"
      ? ", and do an admin's work"
      : level === "manage"
        ? ", and manage the ones you own"
        : "";
  return ` It can ${can} ${names ?? "every Vault you can reach"}${more}.`;
}

/** What happened to one of the reader's agent keys. `there`: where and when,
 * for one that they did themselves. */
function KeyNews({
  agentKey,
  what,
  by,
  byAgent,
  day,
  there,
}: {
  agentKey: NoticedKey;
  what: keyof typeof DONE_TO_KEY;
  by: string | null;
  byAgent?: string;
  day: string;
  there: ReactNode;
}) {
  const name = <b>{agentKey.name}</b>;
  const done = DONE_TO_KEY[what];
  const can =
    what === "key_cancelled" ? null : <WhatItCan agentKey={agentKey} />;
  if (by) {
    const doer = byAgent ? (
      <>
        Your agent <b>{byAgent}</b>
      </>
    ) : (
      <b>{by}</b>
    );
    return what === "key_made" ? (
      <>
        {doer} made an agent key for you on {day}: {name}.{can}
      </>
    ) : (
      <>
        {doer} {done} your agent key {name} on {day}.{can}
      </>
    );
  }
  return (
    <>
      {what === "key_made" ? "An agent key called" : "Your agent key"} {name}{" "}
      was {done} {there}.{can}
    </>
  );
}

function NewsLine({ notice, before }: { notice: Notice; before?: Notice }) {
  const device = <b>{notice.device ?? "an unknown device"}</b>;
  const day = onDay(notice.at);
  const { address, place } = notice;
  if (notice.what === "new_device") {
    const from =
      place === "outside"
        ? `, from outside your home (${address})`
        : place === "proxy"
          ? `, through a proxy (${address})`
          : address
            ? ` (${address})`
            : "";
    return (
      <>
        A new device signed in as you on {day}: {device}
        {from}.
      </>
    );
  }
  if (notice.what === "key_from_2x" || notice.what === "public_demo") {
    // They have dialogs of their own.
    return null;
  }
  const isThere =
    before?.device_id === notice.device_id && onDay(before.at) === day;
  const at = address ? ` (${address})` : "";
  if (
    notice.what === "key_made" ||
    notice.what === "key_changed" ||
    notice.what === "key_cancelled"
  ) {
    return notice.key ? (
      <KeyNews
        agentKey={notice.key}
        what={notice.what}
        by={notice.by}
        byAgent={notice.by_agent}
        day={day}
        there={
          isThere ? (
            "there"
          ) : (
            <>
              on {day}, on {device}
              {at}
            </>
          )
        }
      />
    ) : null;
  }
  if (notice.what === "authenticator_removed") {
    // Done by somebody else, so it was on no device of theirs.
    return (
      <>
        <b>{notice.by ?? "An admin"}</b> removed your authenticator code on{" "}
        {day}. If you asked for that, it was you.
      </>
    );
  }
  if (notice.what === "tie_removed" && notice.by) {
    return (
      <>
        <b>{notice.by}</b> removed your account at{" "}
        {notice.service ?? "the sign-in service"} on {day}. If you asked for
        that, it was you.
      </>
    );
  }
  const what =
    notice.what === "tie_made" || notice.what === "tie_removed"
      ? DONE_TO_TIE[notice.what](notice.service ?? "the sign-in service")
      : `${WHAT_HAPPENED[notice.what]}${
          notice.what === "password_reset" && notice.by
            ? ` from ${notice.by}`
            : ""
        }`;
  return isThere ? (
    <>{what} there the same day.</>
  ) : (
    <>
      {what} on {day}, on {device}
      {at}.
    </>
  );
}

/** The way back for someone whose own phone no longer gives the code that both
 * steps can ask for. */
function CodesGone({ admins }: { admins: string[] }) {
  return (
    <div className="settings-notice settings-notice-warn">
      Your phone no longer gives the code these steps ask for. If they don't
      work,{" "}
      {admins.length > 0 ? (
        <>
          ask <ListOf names={admins} last="or" bold /> to remove your
          authenticator code and make you a reset link.
        </>
      ) : (
        <>
          run the command on the server that prints a reset link.{" "}
          <ManualLink to={CONTEXTUAL_HELP.gettingBackIn}>
            How to get back in
          </ManualLink>
        </>
      )}
    </div>
  );
}

function ShutThemOut({
  page,
  steps,
  onChangePassword,
  onShowKeys,
  onDone,
}: {
  page: OwnPage;
  steps: Steps;
  onChangePassword: () => void;
  onShowKeys: () => void;
  onDone: () => void;
}) {
  const { settle, busy, error } = useSettle(steps.notices, false, onDone);
  const heading = useRef<HTMLHeadingElement>(null);
  const [ending, setEnding] = useState(false);
  const [untying, setUntying] = useState(false);
  if (ending) {
    return (
      <EndOtherSignIns
        page={page}
        onCancel={() => setEnding(false)}
        onDone={() => setEnding(false)}
      />
    );
  }
  if (untying && page.tie) {
    return (
      <RemoveAccount
        page={page}
        tie={page.tie}
        onCancel={() => setUntying(false)}
        onDone={() => setUntying(false)}
      />
    );
  }
  // An account of whoever it was would let them in after all the rest.
  const theirs = steps.notices.find(({ what }) => what === "tie_made");
  // Whoever signed in here after that has the phone that gives the codes now.
  const since = page.sign_ins.find((signIn) => signIn.this_device);
  const codesGone = steps.notices.some(
    ({ what, at }) =>
      what === "authenticator_replaced" &&
      !(since && Date.parse(since.signed_in_at) >= Date.parse(at)),
  );
  const alone = othersOf(page).length === 0;
  const changed = (page.password?.changed_at ?? null) !== steps.passwordWas;
  return (
    <SettingsModal
      label="Shut them out"
      initialFocus={heading}
      className="settings-modal-form own-dialog"
    >
      <h3 ref={heading} tabIndex={-1}>
        Shut them out
      </h3>
      <p>
        {page.password
          ? "Someone may know your password."
          : `Someone may get in at ${page.tie?.service ?? "the sign-in service"} as you, so change how you sign in there too.`}{" "}
        Do these in order.
      </p>
      {codesGone ? <CodesGone admins={page.other_admins} /> : null}
      <ol className="access-todo own-steps">
        <li data-done={alone}>
          <b>Sign out everywhere else</b>
          <span className="settings-row-help">
            {alone
              ? "Done. Only this device is signed in."
              : "Whoever it is loses your notes at once."}
          </span>
          {alone ? null : (
            <button
              type="button"
              className="settings-btn"
              onClick={() => setEnding(true)}
            >
              Sign out everywhere else
            </button>
          )}
        </li>
        {page.password ? (
          <li data-done={changed}>
            <b>Change your password</b>
            <span className="settings-row-help">
              {changed ? "Done." : "The old one stops working."}
            </span>
            {changed ? null : (
              <button
                type="button"
                className="settings-btn"
                onClick={onChangePassword}
              >
                Change password
              </button>
            )}
          </li>
        ) : null}
        {theirs ? (
          <li data-done={!page.tie}>
            <b>Remove the {theirs.service} account</b>
            <span className="settings-row-help">
              {page.tie
                ? page.password
                  ? `${tieName(page.tie)}. It lets its owner in without your password.`
                  : `${tieName(page.tie)}. It is your only way in, so choose a password first.`
                : "Done. No account there lets anyone in as you."}
            </span>
            {page.tie && page.password ? (
              <button
                type="button"
                className="settings-btn"
                onClick={() => setUntying(true)}
              >
                Remove it
              </button>
            ) : page.tie ? (
              <button
                type="button"
                className="settings-btn"
                onClick={onChangePassword}
              >
                Choose a password
              </button>
            ) : null}
          </li>
        ) : null}
        <li data-done={steps.keysSeen || page.agent_keys.length === 0}>
          <b>Look at your agent keys</b>
          <span className="settings-row-help">
            {page.agent_keys.length === 0
              ? "Done. You have none."
              : "Cancel each one you didn't make. Signing out does not stop them."}
          </span>
          {page.agent_keys.length === 0 ? null : (
            <button type="button" className="settings-btn" onClick={onShowKeys}>
              Show my keys
            </button>
          )}
        </li>
      </ol>
      {codesGone || page.admin || page.other_admins.length === 0 ? null : (
        <p className="settings-row-help">
          Tell an admin too: <ListOf names={page.other_admins} bold />.
        </p>
      )}
      {error}
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={settle}
          disabled={busy}
        >
          Done
        </button>
      </div>
    </SettingsModal>
  );
}
