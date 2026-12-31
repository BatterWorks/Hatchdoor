import { useState } from "react";

import { SettingsLine } from "../settings";
import { onDay, ProvedDialog, say, type OwnPage } from "../signing-in";
import {
  idOf,
  signEveryoneOut,
  type SecurityEvent,
  type SecurityReport,
} from "./security";
import { counted, eventWords, tries } from "./words";

/** The wrong guesses of 30 days, what changed about who can get in, and the
 * way to put everyone out. */
export function WhatWasTried({
  report: { events, wrong_tries: all },
  page,
  onOpenPerson,
  onOpenAgents,
}: {
  report: SecurityReport;
  page: OwnPage | null;
  onOpenPerson: (id: string) => void;
  onOpenAgents: () => void;
}) {
  const [isAsking, setIsAsking] = useState(false);
  const fresh = events.filter((event) => event.is_new);
  const earlier = events.filter((event) => !event.is_new);
  return (
    <>
      {fresh.length > 0 ? (
        <>
          <p className="settings-group-label">New since you last looked</p>
          <Events events={fresh} />
        </>
      ) : null}
      <p className="settings-group-label">In numbers</p>
      <dl className="settings-console security-numbers">
        <Cell label="Wrong passwords" count={all.passwords} />
        <Cell label="Wrong codes" count={all.codes} />
        <Cell label="Wrong agent keys" count={all.agent_keys} />
        <Cell label="Refused, no HTTPS" count={all.plain_http} />
      </dl>
      <p className="settings-row-help">
        In the last 30 days.{" "}
        {all.links > 0
          ? `${counted(all.links, "wrong invite or reset link was", "wrong invite or reset links were")} tried too. `
          : ""}
        {all.made_to_wait > 0
          ? `${tries(all.made_to_wait)} had to wait after too many wrong ones. `
          : ""}
        Nobody gets locked out.
      </p>
      <p className="settings-group-label">Names that were tried</p>
      {all.names.length === 0 && all.nobody === 0 ? (
        <p className="settings-muted settings-line-empty">None.</p>
      ) : null}
      {all.names.map((name) => (
        <SettingsLine
          key={name.person_id}
          title={
            <button
              type="button"
              className="settings-link"
              onClick={() => onOpenPerson(name.person_id)}
            >
              {name.sign_in_name}
            </button>
          }
          control={<Count count={name.tries} />}
        >
          {name.has_code
            ? "Has a code too, so a guessed password isn't enough."
            : "Has no code."}
        </SettingsLine>
      ))}
      {all.nobody > 0 ? (
        <SettingsLine
          title="Names nobody here has"
          control={<Count count={all.nobody} />}
        >
          Only counted, not shown: people sometimes type their password in the
          name box.
        </SettingsLine>
      ) : null}
      <p className="settings-group-label">If you think someone got in</p>
      <SettingsLine
        title="Sign everyone out"
        control={
          <button
            type="button"
            className="settings-mini"
            onClick={() => {
              say(null);
              setIsAsking(true);
            }}
          >
            Sign everyone out
          </button>
        }
      >
        Everyone, on every device except this one. Agent keys keep working.
      </SettingsLine>
      {earlier.length > 0 ? (
        <>
          <p className="settings-group-label">Before that</p>
          <Events events={earlier} />
        </>
      ) : null}
      {isAsking ? (
        <ProvedDialog
          className="own-dialog"
          title="Sign everyone out?"
          action="Sign everyone out"
          page={page}
          run={signEveryoneOut}
          done="Everyone is signed out, except you here."
          onDone={() => setIsAsking(false)}
          onCancel={() => setIsAsking(false)}
        >
          <p>
            Every person on every device has to sign in again, except you on
            this one. Use it when you think someone got in who shouldn't have.
          </p>
          <p>
            Agent keys keep working. You cancel those under{" "}
            <button
              type="button"
              className="settings-link"
              onClick={onOpenAgents}
            >
              Agent access
            </button>
            .
          </p>
        </ProvedDialog>
      ) : null}
    </>
  );
}

const Cell = ({ label, count }: { label: string; count: number }) => (
  <div className="settings-console-cell">
    <dt className="settings-console-lbl">{label}</dt>
    <dd className="settings-console-val">{count.toLocaleString("en-GB")}</dd>
  </div>
);

const Count = ({ count }: { count: number }) => (
  <span className="security-count">{tries(count)}</span>
);

const Events = ({ events }: { events: SecurityEvent[] }) =>
  events.map((event) => (
    <SettingsLine
      key={idOf(event)}
      title={eventWords(event)}
      control={event.is_new ? <span className="settings-tag">new</span> : null}
    >
      {onDay(event.at)}
    </SettingsLine>
  ));
