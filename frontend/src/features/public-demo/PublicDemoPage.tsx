import { useEffect, useRef, type ReactNode } from "react";

import type { VaultId } from "../../types";
import { CONTEXTUAL_HELP } from "../help";
import { SettingsLine } from "../settings";
import {
  ManualLink,
  notesOpen,
  WhenPublic,
  type PublicTime,
} from "../signing-in";
import { CouldNotRead } from "./CouldNotRead";
import { usePublicDemo, type DemoReport } from "./publicDemo";
import { WhatVisitorsSee } from "./WhatVisitorsSee";

/** Whether this server is a public demo, what would keep it from starting as
 * one, and whom visitors look around as. */
export function PublicDemoPage({
  onSaw,
  onPick,
  onOpenAgents,
  onOpenVault,
}: {
  /** The reader has before them when it last was one. */
  onSaw: () => void;
  onPick: () => void;
  onOpenAgents: () => void;
  onOpenVault: (vault: VaultId) => void;
}) {
  const { report, readAgain } = usePublicDemo();
  const hasLastTime = Boolean(report?.last_time);
  const saw = useRef(onSaw);
  useEffect(() => {
    saw.current = onSaw;
  });
  useEffect(() => {
    if (hasLastTime) {
      saw.current();
    }
  }, [hasLastTime]);
  if (!report) {
    return report === null ? <CouldNotRead onAgain={readAgain} /> : null;
  }
  const picked = report.people.find(({ id }) => id === report.person_id);
  return (
    <>
      {report.last_time ? <LastTime time={report.last_time} /> : null}
      <SettingsLine
        title="This server is a demo"
        control={
          <span className="demo-switch">{report.demo ? "On" : "Off"}</span>
        }
      >
        {report.demo ? (
          "Yes. The switch is in the setup file on the server."
        ) : (
          <>
            No. The switch is in the setup file on the server: add{" "}
            <code>HATCHDOOR_DEMO_MODE=true</code> there and restart. While it is
            on, nobody can sign in and no agent key works.{" "}
            <ManualLink to={CONTEXTUAL_HELP.publicDemo}>
              How to set up a demo
            </ManualLink>
          </>
        )}
      </SettingsLine>
      <WouldNotStart
        report={report}
        onOpenAgents={onOpenAgents}
        onOpenVault={onOpenVault}
      />
      <SettingsLine
        title="Visitors look around"
        control={
          report.named_on_server ? (
            <span
              className="settings-tag"
              title="This value comes from your .env file, which always wins. To change it, edit that file and restart Hatchdoor."
            >
              set in .env
            </span>
          ) : (
            <button
              type="button"
              className="settings-mini"
              aria-label={
                picked ? "Change whom visitors look around as" : undefined
              }
              onClick={onPick}
            >
              {picked ? "Change" : "Pick someone"}
            </button>
          )
        }
      >
        {picked ? (
          <>
            As <b>{picked.sign_in_name}</b>
            {picked.admin ? ", an admin" : ""}. They see what{" "}
            {picked.sign_in_name} sees.
          </>
        ) : report.nobody_has_that_name ? (
          "As somebody who is not here."
        ) : (
          "As nobody. They get the notes of every Vault, and no Settings."
        )}
      </SettingsLine>
      {/* A name nobody has is not the same as nobody picked: such a demo does
          not start, so visitors see nothing. */}
      {report.nobody_has_that_name ? null : (
        <WhatVisitorsSee report={report} person={picked ?? null} />
      )}
    </>
  );
}

function LastTime({ time }: { time: PublicTime }) {
  const notes = notesOpen(time);
  return (
    <SettingsLine title="The last time" control={null}>
      <WhenPublic time={time} isFirst />.{" "}
      {time.person ? (
        <>Visitors looked around as {time.person}.</>
      ) : notes ? (
        `Nobody was picked, so visitors could read ${notes}.`
      ) : (
        "Nobody was picked, and no Vault was on, so there was nothing to read."
      )}
    </SettingsLine>
  );
}

function WouldNotStart({
  report,
  onOpenAgents,
  onOpenVault,
}: {
  report: DemoReport;
  onOpenAgents: () => void;
  onOpenVault: (vault: VaultId) => void;
}) {
  const reasons: [string, ReactNode][] = [];
  if (report.nobody_has_that_name) {
    reasons.push([
      "name",
      report.named_on_server ? (
        <>
          The setup file says visitors look around as{" "}
          <b>{report.named_on_server}</b>, and nobody here has that name.
          Correct it there and restart.
        </>
      ) : (
        "Whoever was picked is not here any more. Pick someone else below."
      ),
    ]);
  } else if (report.agents_can_connect && !report.person_id) {
    reasons.push([
      "agents",
      <>
        Agents can connect, and nobody is picked. Pick a person below, or switch
        off{" "}
        <button type="button" className="settings-link" onClick={onOpenAgents}>
          Agent access
        </button>
        .
      </>,
    ]);
  }
  for (const { vault_id: id, name } of report.two_way_vaults) {
    reasons.push([
      id,
      <>
        {name} syncs both ways with Git. Set it to Pull-only on{" "}
        <button
          type="button"
          className="settings-link"
          onClick={() => onOpenVault(id)}
        >
          its page
        </button>
        .
      </>,
    ]);
  }
  if (report.demo || reasons.length === 0) {
    return null;
  }
  return (
    <div className="settings-notice settings-notice-warn demo-stops">
      <b>With the switch on, this server would not start:</b>
      <ul>
        {reasons.map(([key, reason]) => (
          <li key={key}>{reason}</li>
        ))}
      </ul>
    </div>
  );
}
