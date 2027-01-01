import { useId, useRef, useState, type FormEvent } from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { isDemoRefusal } from "../../lib/nothingChanges";
import { SettingsLine } from "../settings";
import {
  ErrorLine,
  FormButtons,
  joinNames,
  ProvedDialog,
  say,
  useStillHere,
  type OwnPage,
} from "../signing-in";
import { Control, Toggle } from "./Control";
import {
  isLocked,
  saveSecurity,
  SECOND_STEP,
  SIGN_IN_DAYS,
  valueOf,
  type SecurityReport,
} from "./security";
import { inDays } from "./words";

const LONGEST = 30;

/** Who needs a code, and how long a sign-in lasts. */
export function SigningInRules({
  report,
  page,
  onLength,
}: {
  report: SecurityReport;
  page: OwnPage | null;
  onLength: () => void;
}) {
  const [isAsking, setIsAsking] = useState(false);
  const fromEveryone = valueOf(report, SECOND_STEP) !== "admins";
  const without = report.without_a_code;
  const days = valueOf(report, SIGN_IN_DAYS);
  return (
    <>
      <SettingsLine
        title="Everyone needs a code from their phone"
        control={
          <Control isLocked={isLocked(report, SECOND_STEP)}>
            <Toggle
              label="Everyone needs a code from their phone"
              on={fromEveryone}
              onClick={() => {
                say(null);
                setIsAsking(true);
              }}
            />
          </Control>
        }
      >
        {fromEveryone
          ? "Asked after the password. Admins always need one."
          : `Off. People who aren't admins choose for themselves. ${
              without.length > 0
                ? `${joinNames(without)} ${without.length === 1 ? "has" : "have"} none.`
                : "Everyone still has one."
            } Admins always need one.`}
      </SettingsLine>
      <SettingsLine
        title="How long a sign-in lasts"
        control={
          <Control isLocked={isLocked(report, SIGN_IN_DAYS)}>
            <button
              type="button"
              className="settings-mini"
              aria-label="Change how long a sign-in lasts"
              onClick={onLength}
            >
              Change
            </button>
          </Control>
        }
      >
        {inDays(days)} at most, for those who tick "Keep me signed in".
        Otherwise it ends after a day without use.
      </SettingsLine>
      {isAsking ? (
        <CodeRule
          lifts={fromEveryone}
          without={without}
          page={page}
          onClose={() => setIsAsking(false)}
        />
      ) : null}
    </>
  );
}

function CodeRule({
  lifts: liftsNow,
  without: withoutNow,
  page,
  onClose,
}: {
  lifts: boolean;
  without: string[];
  page: OwnPage | null;
  onClose: () => void;
}) {
  // As it was when the question came up.
  const [{ lifts, without }] = useState({
    lifts: liftsNow,
    without: withoutNow,
  });
  const run = async (proof?: string) => {
    const saved = await saveSecurity(
      { [SECOND_STEP]: lifts ? "admins" : "everyone" },
      proof,
    );
    return "refused" in saved ? saved.refused : null;
  };
  return lifts ? (
    <ProvedDialog
      className="own-dialog"
      title="Let people choose about the code?"
      action="Let them choose"
      page={page}
      run={run}
      done="People who aren't admins now choose for themselves."
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        People who aren't admins may then sign in with a password alone. It has
        to be at least 15 characters. Those who have a code keep it until they
        stop using it themselves.
      </p>
      <p>
        Admins always need a code, you included. This goes into the server's
        record.
      </p>
    </ProvedDialog>
  ) : (
    <ProvedDialog
      className="own-dialog"
      title="Ask everyone for a code?"
      action="Ask everyone"
      isDanger={false}
      page={page}
      run={run}
      done="Everyone needs a code from their phone."
      onDone={onClose}
      onCancel={onClose}
    >
      {without.length > 0 ? (
        <p>
          <b>{joinNames(without)}</b> {without.length === 1 ? "has" : "have"} no
          code yet. They stay signed in, and set one up the next time they sign
          in.
        </p>
      ) : (
        <p>Everyone here already has one, so nobody notices anything.</p>
      )}
    </ProvedDialog>
  );
}

export function SignInLength({
  days: before,
  onDone,
  onCancel,
}: {
  days: string;
  onDone: () => void;
  onCancel: () => void;
}) {
  const id = useId();
  const onPhone = useIsMobile(640);
  const field = useRef<HTMLInputElement>(null);
  const stillHere = useStillHere();
  const [days, setDays] = useState(before);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [isRefusedOnADemo, setIsRefusedOnADemo] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    const wanted = days.trim();
    if (!/^\d+$/.test(wanted) || +wanted < 1 || +wanted > LONGEST) {
      setError(`Pick a number from 1 to ${LONGEST}.`);
      field.current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const saved = await saveSecurity({ [SIGN_IN_DAYS]: String(+wanted) });
    setBusy(false);
    if ("refused" in saved) {
      if (isDemoRefusal(saved.refused)) {
        setIsRefusedOnADemo(true);
        return;
      }
      setError(saved.refused.message);
      field.current?.focus();
      return;
    }
    if (stillHere.current) {
      onDone();
    }
    say(`A sign-in now lasts ${inDays(wanted)} at most.`);
  };
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        For everyone who ticks "Keep me signed in on this device". The longest
        is {LONGEST} days.
      </p>
      <div className="settings-field">
        <label className="settings-row-label" htmlFor={id}>
          Days
        </label>
        <div className="settings-inline">
          <input
            ref={field}
            id={id}
            className="settings-input settings-input-short"
            type="text"
            inputMode="numeric"
            autoFocus={!onPhone}
            autoComplete="off"
            aria-invalid={error !== null || undefined}
            aria-describedby={error ? `${id}-error` : undefined}
            value={days}
            onChange={(event) => {
              setDays(event.target.value);
              setError(null);
            }}
          />
          <span className="settings-unit">days</span>
        </div>
        <ErrorLine id={`${id}-error`} message={error} />
      </div>
      <p className="settings-row-help">
        If you make it shorter, devices signed in longer ago than that are
        signed out now.
      </p>
      <FormButtons
        busy={busy}
        isRefusedOnADemo={isRefusedOnADemo}
        action="Save"
        onCancel={onCancel}
      />
    </form>
  );
}
