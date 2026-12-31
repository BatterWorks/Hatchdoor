import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useNavigate } from "react-router-dom";

import { CONTEXTUAL_HELP } from "../help";
import { SettingsModal } from "../settings";
import { ManualLink } from "./AccessBox";
import { onDay, othersOf } from "./deviceWords";
import { ErrorLine } from "./ErrorLine";
import { ListOf } from "./ListOf";
import { EndOtherSignIns } from "./OwnDevices";
import {
  loadOwnPage,
  settleNotices,
  useOwnPageAsRead,
  type Notice,
  type OwnPage,
} from "./ownPage";
import { CHANGE_PASSWORD } from "./YourSignIn";

/** The way out of "That wasn't me", while it is being walked. */
type Steps = { notices: Notice[]; passwordWas: string | null };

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
    // The second step is a page of its own, and this comes back after it.
    return location.pathname + location.search === CHANGE_PASSWORD ? null : (
      <ShutThemOut
        page={page}
        steps={steps}
        onChangePassword={() => void navigate(CHANGE_PASSWORD)}
        onDone={() => setSteps(null)}
      />
    );
  }
  const notices = page?.notices.filter(({ id }) => due?.includes(id)) ?? [];
  if (page && notices.length > 0) {
    return (
      <News
        notices={notices}
        onNotMe={() => {
          setSteps({
            notices,
            passwordWas: page.password?.changed_at ?? null,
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

function News({
  notices,
  onNotMe,
}: {
  notices: Notice[];
  onNotMe: () => void;
}) {
  const { settle, busy, error } = useSettle(notices, true);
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
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn"
          onClick={settle}
          disabled={busy}
        >
          That was me
        </button>
        <button
          type="button"
          className="settings-btn settings-btn-danger"
          onClick={onNotMe}
          disabled={busy}
        >
          That wasn't me
        </button>
      </div>
    </SettingsModal>
  );
}

const WHAT_HAPPENED = {
  password_changed: "Your password was changed",
  password_reset: "Your password was changed with a reset link",
  password_reset_from_server:
    "Your password was changed with a reset link made on the server",
  authenticator_added: "An authenticator app was added for your codes",
  authenticator_replaced: "Your codes were moved to another phone",
};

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
  if (notice.what === "authenticator_removed") {
    // Done by somebody else, so it was on no device of theirs.
    return (
      <>
        <b>{notice.by ?? "An admin"}</b> removed your authenticator code on{" "}
        {day}. If you asked for that, it was you.
      </>
    );
  }
  const what = `${WHAT_HAPPENED[notice.what]}${
    notice.what === "password_reset" && notice.by ? ` from ${notice.by}` : ""
  }`;
  return before?.device_id === notice.device_id && onDay(before.at) === day ? (
    <>{what} there the same day.</>
  ) : (
    <>
      {what} on {day}, on {device}
      {address ? ` (${address})` : ""}.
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
  onDone,
}: {
  page: OwnPage;
  steps: Steps;
  onChangePassword: () => void;
  onDone: () => void;
}) {
  const { settle, busy, error } = useSettle(steps.notices, false, onDone);
  const heading = useRef<HTMLHeadingElement>(null);
  const [ending, setEnding] = useState(false);
  if (ending) {
    return (
      <EndOtherSignIns
        page={page}
        onCancel={() => setEnding(false)}
        onDone={() => setEnding(false)}
      />
    );
  }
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
      <p>Someone may know your password. Do these in order.</p>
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
