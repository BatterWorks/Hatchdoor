import { useEffect } from "react";
import { useSearchParams } from "react-router-dom";

import { useIsVisitor } from "../../lib/visiting";
import { PickDemoPerson, PublicDemoPage } from "../public-demo";
import { KeptNotice, NoHomeFolders, SettingsPart } from "../settings";
import { onDay, say, useOwnPage } from "../signing-in";
import { HowPeopleReach, NameProxy } from "./HowPeopleReach";
import {
  loadSecurity,
  sawPublicDemo,
  useSecurity,
  valueOf,
  SIGN_IN_DAYS,
  TRUSTED_PROXY,
} from "./security";
import { ServiceForm, SignInService } from "./SignInService";
import { SignInLength, SigningInRules } from "./SigningInRules";
import { WhatWasTried } from "./WhatWasTried";
import { checklist, hasNoHomeFolders, type Check } from "./words";

/** What is open, in the address as `?page=security&open=...`. */
const PARTS = [
  "lately",
  "codes",
  "length",
  "reach",
  "proxy",
  "folder",
  "service",
  "connect-service",
  "change-service",
  "demo",
  "pick-demo-person",
] as const;
type Open = (typeof PARTS)[number];

const TITLE = "Security";

/** "Security" in Settings, for admins: everything that keeps others out, as a
 * list to look down, with a page behind each line. */
export function SecurityPage() {
  const { report, answered } = useSecurity();
  const { page, answered: isPageRead, said } = useOwnPage();
  const [searchParams, setSearchParams] = useSearchParams();
  const isVisitor = useIsVisitor();
  const asked = searchParams.get("open");
  const asksFor = PARTS.find((part) => part === asked) ?? null;
  const service = report?.service ?? null;
  // There is one at a time, and the server's settings file can name it.
  const open =
    (asksFor === "connect-service" && service) ||
    (asksFor === "change-service" && (!service || service.set_on_server))
      ? "service"
      : asksFor === "folder" && report && !hasNoHomeFolders(report)
        ? null
        : asksFor;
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
          {isPageRead ? (
            <NameProxy
              named={valueOf(report, TRUSTED_PROXY)}
              isHidden={isVisitor}
              arrival={report.arrival}
              page={page}
              onDone={() => goTo("reach")}
              onCancel={() => goTo("reach")}
            />
          ) : null}
        </SettingsPart>
      );
    case "folder":
      return (
        <SettingsPart
          key={open}
          title="A place for home folders"
          notice={notice}
          back={back}
        >
          <div className="settings-form is-page">
            <p>
              Each person gets a folder of their own there, and can add Vaults
              inside it.
            </p>
            <NoHomeFolders homeFolders={report.home_folders} />
          </div>
        </SettingsPart>
      );
    case "service": {
      const canTie =
        report.service &&
        page?.sign_in_service &&
        (!page.tie || page.tie.waiting);
      return (
        <SettingsPart
          key={open}
          title="Outside sign-in service"
          notice={
            said ? (
              <KeptNotice said={said} onClose={() => say(null)}>
                {canTie ? (
                  <button
                    type="button"
                    className="settings-link"
                    onClick={() =>
                      setSearchParams({ page: "you", open: "sign-in" })
                    }
                  >
                    Connect yours
                  </button>
                ) : null}
              </KeptNotice>
            ) : null
          }
          back={back}
        >
          <SignInService
            report={report}
            page={page}
            onConnect={() => goTo("connect-service")}
            onChange={() => goTo("change-service")}
            onOpenPeople={() => setSearchParams({ page: "people" })}
          />
        </SettingsPart>
      );
    }
    case "connect-service":
      return (
        <SettingsPart
          key={open}
          title="Connect a sign-in service"
          back={{ label: "Back", onClick: () => goTo("service") }}
        >
          {isPageRead ? (
            <ServiceForm
              report={report}
              page={page}
              onOpenPeople={() => setSearchParams({ page: "people" })}
              onDone={() => goTo("service")}
              onCancel={() => goTo("service")}
            />
          ) : null}
        </SettingsPart>
      );
    case "change-service":
      return (
        <SettingsPart
          key={open}
          title={`Change ${service?.name}`}
          back={{ label: "Back", onClick: () => goTo("service") }}
        >
          {isPageRead && service ? (
            <ServiceForm
              service={service}
              report={report}
              page={page}
              onOpenPeople={() => setSearchParams({ page: "people" })}
              onDone={() => goTo("service")}
              onCancel={() => goTo("service")}
            />
          ) : null}
        </SettingsPart>
      );
    case "demo":
      return (
        <SettingsPart
          key={open}
          title="Public demo"
          blurb="On a demo anyone can look around without signing in, and nobody can change anything."
          notice={notice}
          back={back}
        >
          <PublicDemoPage
            onSaw={() => void sawPublicDemo()}
            onPick={() => goTo("pick-demo-person")}
            onOpenAgents={() => setSearchParams({ page: "agents" })}
            onOpenVault={(vault) => setSearchParams({ vault })}
          />
        </SettingsPart>
      );
    case "pick-demo-person":
      return (
        <SettingsPart
          key={open}
          title="Who do visitors look around as?"
          back={{ label: "Back", onClick: () => goTo("demo") }}
        >
          {isPageRead ? (
            <PickDemoPerson
              page={page}
              onDone={() => goTo("demo")}
              onCancel={() => goTo("demo")}
            />
          ) : null}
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
                    : check.opens === "own-keys"
                      ? setSearchParams({ page: "you", open: "keys" })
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
