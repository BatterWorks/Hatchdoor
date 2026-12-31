import { useEffect } from "react";
import { useSearchParams } from "react-router-dom";

import { KeptNotice, SettingsPart } from "../settings";
import { onDay, say, useOwnPage } from "../signing-in";
import { HowPeopleReach, NameProxy } from "./HowPeopleReach";
import {
  loadSecurity,
  useSecurity,
  valueOf,
  SIGN_IN_DAYS,
  TRUSTED_PROXY,
} from "./security";
import { SignInLength, SigningInRules } from "./SigningInRules";
import { WhatWasTried } from "./WhatWasTried";
import { checklist, type Check } from "./words";

/** What is open, in the address as `?page=security&open=...`. */
const PARTS = ["lately", "codes", "length", "reach", "proxy"] as const;
type Open = (typeof PARTS)[number];

const TITLE = "Security";

/** "Security" in Settings, for admins: everything that keeps others out, as a
 * list to look down, with a page behind each line. */
export function SecurityPage() {
  const { report, answered } = useSecurity();
  const { page, said } = useOwnPage();
  const [searchParams, setSearchParams] = useSearchParams();
  const asked = searchParams.get("open");
  const open = PARTS.find((part) => part === asked) ?? null;
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);

  const goTo = (part: Open | null) => {
    say(null);
    setSearchParams({ page: "security", ...(part ? { open: part } : {}) });
  };
  if (!report) {
    return (
      <SettingsPart title={TITLE}>
        {answered ? (
          <div className="settings-notice settings-notice-err" role="alert">
            Could not read how this server is protected.{" "}
            <button
              type="button"
              className="settings-link"
              onClick={() => void loadSecurity()}
            >
              Try again
            </button>
          </div>
        ) : null}
      </SettingsPart>
    );
  }
  const notice = said ? (
    <KeptNotice said={said} onClose={() => say(null)} />
  ) : null;
  const back = { label: TITLE, onClick: () => goTo(null) };
  switch (open) {
    case "lately":
      return (
        <SettingsPart
          key={open}
          title="What was tried"
          blurb="Wrong guesses, and changes to who can get in."
          notice={notice}
          back={back}
        >
          <WhatWasTried
            report={report}
            page={page}
            onOpenPerson={(person) =>
              setSearchParams({ page: "people", person })
            }
            onOpenAgents={() => setSearchParams({ page: "agents" })}
          />
        </SettingsPart>
      );
    case "codes":
      return (
        <SettingsPart
          key={open}
          title="Signing in"
          blurb="What everyone needs to get in, and for how long."
          notice={notice}
          back={back}
        >
          <SigningInRules
            report={report}
            page={page}
            onLength={() => goTo("length")}
          />
        </SettingsPart>
      );
    case "length":
      return (
        <SettingsPart
          key={open}
          title="How long a sign-in lasts"
          back={{ label: "Back", onClick: () => goTo("codes") }}
        >
          <SignInLength
            days={valueOf(report, SIGN_IN_DAYS)}
            onDone={() => goTo("codes")}
            onCancel={() => goTo("codes")}
          />
        </SettingsPart>
      );
    case "reach":
      return (
        <SettingsPart
          key={open}
          title="How people reach this server"
          notice={notice}
          back={back}
        >
          <HowPeopleReach
            report={report}
            page={page}
            onProxy={() => goTo("proxy")}
          />
        </SettingsPart>
      );
    case "proxy":
      return (
        <SettingsPart
          key={open}
          title="Name your proxy"
          back={{ label: "Back", onClick: () => goTo("reach") }}
        >
          <NameProxy
            named={valueOf(report, TRUSTED_PROXY)}
            arrival={report.arrival}
            page={page}
            onDone={() => goTo("reach")}
            onCancel={() => goTo("reach")}
          />
        </SettingsPart>
      );
    default: {
      const checks = checklist(report, onDay);
      const looks = checks.filter(({ state }) => state === "look").length;
      return (
        <SettingsPart
          key="security"
          title={TITLE}
          blurb={
            looks === 0
              ? "Everything is in order."
              : looks === 1
                ? "One thing to look at."
                : `${looks} things to look at.`
          }
          notice={notice}
        >
          <ul className="security-checks">
            {checks.map((check) => (
              <CheckLine
                key={`${check.title}|${check.summary}`}
                check={check}
                onOpen={() =>
                  check.opens === "agents"
                    ? setSearchParams({ page: "agents" })
                    : goTo(check.opens)
                }
              />
            ))}
          </ul>
        </SettingsPart>
      );
    }
  }
}

const MARKS = {
  fine: ["✓", "In order"],
  look: ["!", "Needs a look"],
  choice: ["·", "Your choice"],
};

/** One line of the checklist, a button as a whole (design system, "Checklist
 * of a server"). */
function CheckLine({
  check: { state, title, summary },
  onOpen,
}: {
  check: Check;
  onOpen: () => void;
}) {
  const [mark, meaning] = MARKS[state];
  return (
    <li>
      <button
        type="button"
        className="settings-open-line"
        data-state={state}
        onClick={onOpen}
      >
        <span className="security-mark" role="img" aria-label={meaning}>
          {mark}
        </span>
        <span>
          <b>{title}</b>
          <small>{summary}</small>
        </span>
        <i aria-hidden="true">›</i>
      </button>
    </li>
  );
}
