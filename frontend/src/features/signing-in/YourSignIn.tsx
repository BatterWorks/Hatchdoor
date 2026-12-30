import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useSearchParams } from "react-router-dom";

import { notifyUnauthorized } from "../../api/api";
import { OpenLine } from "../settings";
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
import { ChangePassword, NewPhone, OwnWaysIn } from "./OwnWaysIn";
import { ProofDialog } from "./Proof";
import { signOut } from "./signInApi";

/** What is open on the page, in the address as `?page=you&open=...`, so Back
 * and a reload work as they do for every Settings page. */
const PARTS = ["sign-in", "devices", "password", "new-phone"] as const;
type Part = (typeof PARTS)[number];

/** The address of the form that changes the password. */
export const CHANGE_PASSWORD = "/settings?page=you&open=password";

/** The page under "You" in Settings: how a person signs in, where they are
 * signed in, and the way out. */
export function YourSignIn() {
  const { page, answered, said } = useOwnPage();
  const [searchParams, setSearchParams] = useSearchParams();
  const location = useLocation();
  const asked = searchParams.get("open");
  const open = PARTS.find((part) => part === asked) ?? null;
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

  const goTo = (part: Part | null) => {
    say(null);
    setAsking(null);
    setSearchParams(part ? { page: "you", open: part } : { page: "you" }, {
      state: { from: open },
    });
  };
  // A form goes back to the list it was opened from.
  const from = (location.state as { from?: Part | null } | null)?.from;
  const back = from === "devices" ? "devices" : "sign-in";

  if (!page) {
    return (
      <Section title="Your sign-in" actions={<SignOut />}>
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
      </Section>
    );
  }
  const others = othersOf(page);
  const kept = said ? (
    <div className="settings-notice is-kept" role="status">
      <span>{said}</span>
      <button type="button" className="settings-link" onClick={() => say(null)}>
        Close
      </button>
    </div>
  ) : null;
  switch (open) {
    case "sign-in":
      return (
        <Section
          key={open}
          title="How you sign in"
          notice={kept}
          back={{ label: "Your sign-in", onClick: () => goTo(null) }}
        >
          <OwnWaysIn
            page={page}
            onChangePassword={() => goTo("password")}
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
              onProved={() => goTo("new-phone")}
              onCancel={() => setAsking(null)}
            />
          ) : null}
        </Section>
      );
    case "devices":
      return (
        <Section
          key={open}
          title="Where you are signed in"
          blurb="A device you no longer use can be signed out from here."
          notice={kept}
          back={{ label: "Your sign-in", onClick: () => goTo(null) }}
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
        </Section>
      );
    case "password":
      return (
        <Section
          key={open}
          title="Change your password"
          back={{ label: "Back", onClick: () => goTo(back) }}
        >
          <ChangePassword
            page={page}
            onCancel={() => goTo(back)}
            onDone={() => goTo(back)}
          />
        </Section>
      );
    case "new-phone":
      return (
        <Section
          key={open}
          title="Move your codes to a new phone"
          back={{ label: "Back", onClick: () => goTo(back) }}
        >
          <NewPhone
            page={page}
            onCancel={() => goTo(back)}
            onDone={() => goTo(back)}
          />
        </Section>
      );
    default:
      return (
        <Section
          key="you"
          title="Your sign-in"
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
        </Section>
      );
  }
}

const waysIn = ({ authenticator }: OwnPage) =>
  authenticator ? "A password and a code from your phone" : "A password";

function Section({
  title,
  blurb,
  notice,
  back,
  actions,
  children,
}: {
  title: string;
  blurb?: ReactNode;
  notice?: ReactNode;
  back?: { label: string; onClick: () => void };
  actions?: ReactNode;
  children: ReactNode;
}) {
  const main = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const opened = back !== undefined;
  // The line that was pressed is gone with the list it stood in.
  useEffect(() => {
    if (!opened) {
      return;
    }
    if (document.activeElement === document.body) {
      heading.current?.focus({ preventScroll: true });
    }
    if (window.matchMedia("(max-width: 900px)").matches) {
      main.current?.scrollIntoView?.({ block: "start" });
    }
  }, [opened]);
  return (
    <div className="settings-main own-page" ref={main}>
      {back ? (
        <p className="settings-back">
          <button
            type="button"
            className="settings-link"
            onClick={back.onClick}
          >
            ‹ {back.label}
          </button>
        </p>
      ) : null}
      {notice}
      <div className="settings-sec-head">
        <div>
          <h2 className="settings-sec-title" ref={heading} tabIndex={-1}>
            {title}
          </h2>
          {blurb ? <p className="settings-sec-blurb">{blurb}</p> : null}
        </div>
        {actions ? <div className="settings-sec-actions">{actions}</div> : null}
      </div>
      {children}
    </div>
  );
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
