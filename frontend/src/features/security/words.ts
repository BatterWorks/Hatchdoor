import { isHiddenInDemo } from "../../lib/visiting";
import {
  joinNames,
  notesOpen,
  whenPublic,
  type PublicTime,
} from "../signing-in";
import {
  cameThroughProxy,
  HTTPS_ONLY,
  isHiddenValue,
  isOn,
  SECOND_STEP,
  SIGN_IN_DAYS,
  TRUSTED_PROXY,
  valueOf,
  type SecurityEvent,
  type SecurityReport,
} from "./security";

/** Below this many in 30 days, they are what people mistype. */
const A_FEW = 100;

export const counted = (count: number, one: string, more = `${one}s`) =>
  `${count.toLocaleString("en-GB")} ${count === 1 ? one : more}`;

export const tries = (count: number) => counted(count, "try", "tries");

/** "4 days", for how long a sign-in lasts. */
export const inDays = (days: string) => counted(Number(days), "day");

/** What happened, as one sentence. */
export function eventWords({
  what,
  by,
  person,
  key,
  service,
  tries: count,
}: SecurityEvent): string {
  const who = by ?? "Someone";
  switch (what) {
    case "guessing":
      return `Someone is guessing at ${person}: ${tries(count ?? 0)}.`;
    case "admin_made":
      return `${who} made ${person} an admin.`;
    case "admin_key_made":
      return person && person !== by
        ? `${who} made an admin key for ${person}, ${key}.`
        : `${who} made an admin key, ${key}.`;
    case "second_step_lifted":
      return by
        ? `${by} let people who aren't admins choose about the code.`
        : "The server's setup file now lets people who aren't admins choose about the code.";
    case "way_in_reset":
      return by
        ? `${by} chose a new password with a reset link.`
        : `Someone reset the sign-in of ${person} with the command on the server.`;
    case "code_removed":
      return `${who} removed the code of ${person}.`;
    case "account_removed":
      return `${who} removed ${service} from ${person}.`;
    case "service_connected":
      return by
        ? `${by} connected ${service}, an outside sign-in service.`
        : `The server's settings file now names ${service}, an outside sign-in service.`;
    case "service_changed":
      return by
        ? `${by} changed ${service}, the outside sign-in service.`
        : `The server's settings file changed the outside sign-in service, ${service}.`;
    case "service_disconnected":
      return by
        ? `${by} disconnected ${service}, the outside sign-in service.`
        : `The server's settings file no longer names ${service}, the outside sign-in service.`;
  }
}

export type Part = "lately" | "codes" | "reach" | "folder" | "service" | "demo";

/** One line of the checklist. */
export type Check = {
  state: "fine" | "look" | "choice";
  title: string;
  summary: string;
  /** The part it opens, or the page of the agent switches, or the reader's own
   * keys. */
  opens: Part | "agents" | "own-keys";
};

/** The people somebody guesses at now, the most tried first. */
export const guessedLately = ({
  wrong_tries: { names },
  guessing_from,
}: SecurityReport) =>
  names
    .filter(({ lately }) => lately >= guessing_from)
    .sort((a, b) => b.lately - a.lately);

function guessing(report: SecurityReport): Check {
  const { wrong_tries: all, guessing_from } = report;
  const at = guessedLately(report);
  const opens = "lately";
  if (at.length > 0 || all.nobody_lately >= guessing_from) {
    const count = at.reduce((sum, { lately }) => sum + lately, 0);
    return {
      state: "look",
      title: "Someone is guessing passwords",
      summary:
        at.length > 0
          ? `${tries(count)} on ${joinNames(at.map((name) => name.sign_in_name))} since yesterday.`
          : `${tries(all.nobody_lately)} on names nobody here has, since yesterday.`,
      opens,
    };
  }
  const count = all.passwords + all.codes;
  return {
    state: "fine",
    title: "Nobody is guessing passwords",
    summary:
      count === 0
        ? "No wrong tries in 30 days."
        : count < A_FEW
          ? `${counted(count, "wrong try", "wrong tries")} in 30 days, the kind people make by mistake.`
          : `${counted(count, "wrong try", "wrong tries")} in 30 days. No name had many since yesterday.`,
    opens,
  };
}

function codeRule(report: SecurityReport): Check {
  const without = report.without_a_code;
  return valueOf(report, SECOND_STEP) === "admins"
    ? {
        state: "choice",
        title: "People who aren't admins choose about the code",
        summary:
          without.length > 0
            ? `${joinNames(without)} ${without.length === 1 ? "has" : "have"} none.`
            : "Everyone still has one.",
        opens: "codes",
      }
    : {
        state: "fine",
        title: "Everyone needs a code from their phone",
        summary: "A guessed password alone lets nobody in.",
        opens: "codes",
      };
}

function connections(report: SecurityReport): Check {
  const { proxy_is_named, address, https } = report.arrival;
  const proxy = cameThroughProxy(report.arrival);
  const opens = "reach";
  if (proxy && !proxy_is_named) {
    return {
      state: "look",
      title:
        valueOf(report, TRUSTED_PROXY) || isHiddenValue(report, TRUSTED_PROXY)
          ? "The wrong proxy is named"
          : "A proxy in front isn't named",
      summary:
        "Hatchdoor can't see where visitors come from, or whether they use HTTPS.",
      opens,
    };
  }
  if (proxy && !address) {
    return {
      state: "look",
      title: "Your proxy doesn't say where visitors come from",
      summary: "So Hatchdoor can't tell your home from the outside.",
      opens,
    };
  }
  return https
    ? {
        state: "fine",
        title: "Connections are encrypted",
        summary: isOn(report, HTTPS_ONLY)
          ? "Everywhere, at home too."
          : "From outside always. At home the plain address works too.",
        opens,
      }
    : {
        state: "look",
        title: "Connections aren't encrypted",
        summary:
          "On your home network someone could read a password on the way. From outside, Hatchdoor refuses it.",
        opens,
      };
}

/** "4 people use it". */
export const usedBy = (people: number) =>
  people === 0
    ? "Nobody uses it yet"
    : people === 1
      ? "1 person uses it"
      : `${people} people use it`;

function outsideService({
  service,
  an_admin_has_a_password: hasPassword,
}: SecurityReport): Check {
  const opens = "service";
  if (!service) {
    return {
      state: "choice",
      title: "No outside sign-in service",
      summary:
        "You don't need one. It lets people use a sign-in they already have.",
      opens,
    };
  }
  return hasPassword
    ? {
        state: "fine",
        title: `${service.name} is connected`,
        summary:
          "And at least one admin has a password, for the day it is down.",
        opens,
      }
    : {
        state: "look",
        title: `Only ${service.name} lets the admins in`,
        summary:
          "If it stops working, only the command on the server gets you back in.",
        opens,
      };
}

function agents(report: SecurityReport): Check {
  const { agent_keys: keys } = report;
  return {
    state: "choice",
    title: !isOn(report, "HATCHDOOR_MCP_ENABLED")
      ? "Agents can't connect"
      : isOn(report, "HATCHDOOR_MCP_WRITE_ENABLED")
        ? "Agents may change notes"
        : "Agents may only read",
    summary:
      keys === 0
        ? "No keys on this server yet."
        : `${counted(keys, "key")} on this server. No key does more than its person can.`,
    opens: "agents",
  };
}

function sharedToken(
  { token_from_2x: token }: SecurityReport,
  onDay: (moment: string) => string,
): Check[] {
  return token
    ? [
        {
          state: "look",
          title: "Agents still share the token from 2.x",
          summary: `It stops on ${onDay(token.ends_at)}. Give each agent its own key before then.`,
          opens: token.yours ? "own-keys" : "agents",
        },
      ]
    : [];
}

/** Whether there is something to do before people can have home folders. */
export const hasNoHomeFolders = ({ home_folders: here }: SecurityReport) =>
  !here.ready &&
  (isHiddenInDemo(here, "to_add") ||
    Boolean(here.to_add || here.in_the_way?.length));

const noHomeFolders = (report: SecurityReport): Check[] =>
  hasNoHomeFolders(report)
    ? [
        {
          state: "look",
          title: "There is no place for home folders yet",
          summary:
            "Only admins can add Vaults, and no Vault can be given away.",
          opens: "folder",
        },
      ]
    : [];

/** "earlier today", "until yesterday" or "until 20 December". */
function untilWhen(moment: string, onDay: (moment: string) => string): string {
  const daysAgo = (days: number) => {
    const day = new Date();
    day.setDate(day.getDate() - days);
    return day.toDateString();
  };
  const day = new Date(moment).toDateString();
  return day === daysAgo(0)
    ? "earlier today"
    : day === daysAgo(1)
      ? "until yesterday"
      : `until ${onDay(moment)}`;
}

/** What visitors got the last time, as the end of "anyone could". */
function wasOpen(time: PublicTime): string {
  const notes = notesOpen(time);
  return time.person
    ? `anyone could look around as ${time.person}`
    : notes
      ? `anyone could read ${notes}`
      : "there were no notes to read";
}

/** The line about a public demo: the last one, and the first after a time it
 * was one, until the reader looked at that. */
function publicDemo(
  { public_demo: { on, person, look_at: time } }: SecurityReport,
  onDay: (moment: string) => string,
): Check {
  const opens = "demo";
  if (time) {
    return {
      state: "look",
      title: `This server was a public demo ${untilWhen(time.to, onDay)}`,
      summary: `${whenPublic(time)}, ${wasOpen(time)}.`,
      opens,
    };
  }
  return {
    state: "choice",
    title: on ? "This server is a public demo" : "Not a public demo",
    summary: on
      ? `Anyone can look around${person ? ` as ${person}` : ""}. Nobody can change anything.`
      : person
        ? `If it becomes one, visitors look around as ${person}.`
        : "Everyone has to sign in.",
    opens,
  };
}

/** Everything the page checks, what needs a look first. */
export function checklist(
  report: SecurityReport,
  onDay: (moment: string) => string,
): Check[] {
  const shown = guessedLately(report).map((name) => name.sign_in_name);
  const news = report.events
    .filter(
      ({ is_new, what, person }) =>
        is_new &&
        // The line about guessing says it already.
        !(what === "guessing" && shown.includes(person ?? "")),
    )
    .map((event) => ({
      state: "look" as const,
      title: eventWords(event),
      summary: `New since you last looked · ${onDay(event.at)}`,
      opens: "lately" as const,
    }));
  const checks: Check[] = [
    ...sharedToken(report, onDay),
    ...noHomeFolders(report),
    guessing(report),
    ...news,
    codeRule(report),
    {
      state: "fine",
      title: `A sign-in ends after ${inDays(valueOf(report, SIGN_IN_DAYS))} at most`,
      summary: "So a forgotten device doesn't stay open for good.",
      opens: "codes",
    },
    connections(report),
    outsideService(report),
    agents(report),
    publicDemo(report, onDay),
  ];
  const isLook = ({ state }: Check) => state === "look";
  const wasPublic = (check: Check) => isLook(check) && check.opens === "demo";
  return [
    ...checks.filter(wasPublic),
    ...checks.filter((each) => isLook(each) && !wasPublic(each)),
    ...checks.filter((each) => !isLook(each)),
  ];
}
