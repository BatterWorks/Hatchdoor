// A server for the tests of the Security page: it keeps the page in memory,
// saves its settings as the real one does, and asks for a proof first.

import { vi } from "vitest";

import type {
  ConnectedService,
  SecurityReport,
  SeenArrival,
} from "../features/security/security";
import type { DemoReport } from "../features/public-demo/publicDemo";
import type { OwnPage } from "../features/signing-in/ownPage";
import { INES, NORA, RIGHT_CODE, TOMAS } from "./peopleServer";

export const AT_HOME: SeenArrival = {
  address: "192.168.1.20",
  at_home: true,
  https: true,
  proxy: "172.20.0.2",
  proxy_is_named: true,
  claimed_address: null,
};
export const PLAIN: SeenArrival = {
  ...AT_HOME,
  https: false,
  proxy: null,
  proxy_is_named: false,
};
/** Through a proxy that nobody named. */
export const HIDDEN: SeenArrival = {
  address: "172.20.0.2",
  at_home: true,
  https: false,
  proxy: "172.20.0.2",
  proxy_is_named: false,
  claimed_address: "192.168.1.20",
};

const NO_TRIES: SecurityReport["wrong_tries"] = {
  passwords: 0,
  codes: 0,
  agent_keys: 0,
  links: 0,
  made_to_wait: 0,
  plain_http: 0,
  names: [],
  nobody: 0,
  nobody_lately: 0,
};

const DEFAULTS: Record<string, string> = {
  HATCHDOOR_SECOND_STEP: "everyone",
  HATCHDOOR_SIGN_IN_DAYS: "30",
  HATCHDOOR_TRUSTED_PROXY: "",
  HATCHDOOR_HTTPS_ONLY: "false",
  HATCHDOOR_MCP_ENABLED: "true",
  HATCHDOOR_MCP_WRITE_ENABLED: "false",
};
/** The settings that ask for a proof. */
const PROVED = [
  "HATCHDOOR_SECOND_STEP",
  "HATCHDOOR_TRUSTED_PROXY",
  "HATCHDOOR_HTTPS_ONLY",
];

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

type Over = Partial<Omit<SecurityReport, "wrong_tries" | "settings">> & {
  wrong_tries?: Partial<SecurityReport["wrong_tries"]>;
  values?: Record<string, string>;
  /** Set by the environment. */
  locked?: string[];
  /** The settings whose value a demo leaves out. */
  hidden?: string[];
  /** What `GET /api/v1/security/demo` says. */
  demo?: DemoReport;
  /** The reader's own page, where it differs. */
  me?: Partial<OwnPage>;
};

export function fakeSecurity({
  wrong_tries,
  values = {},
  locked = [],
  hidden = [],
  demo,
  me = {},
  ...over
}: Over = {}) {
  const server = {
    report: {
      as_of: "2026-12-30T10:00:00Z",
      events: [],
      guessing_from: 30,
      without_a_code: [],
      agent_keys: 0,
      home_folders: { ready: true },
      service: null,
      an_admin_has_a_password: true,
      shipped_strong_words: ["phr", "phrh", "mfa"],
      arrival: AT_HOME,
      public_demo: { on: false, person: null },
      ...over,
      wrong_tries: { ...NO_TRIES, ...wrong_tries },
      settings: [],
    } as SecurityReport,
    values: { ...DEFAULTS, ...values } as Record<string, string>,
    people: [NORA, INES, TOMAS],
    /** How the browser is seen once a setting is saved. */
    arrivalAfter: null as SeenArrival | null,
    /** The seconds to wait after too many wrong codes. */
    slowedFor: null as number | null,
    /** What the next save is refused with. */
    refusal: null as string | null,
    /** What the next service is refused with, by field. */
    serviceRefusal: null as { field: string; error: string } | null,
    me,
    /** The same once the service changed. */
    meAfter: null as Partial<OwnPage> | null,
    /** How many connected an account at the next service before. */
    usersThere: 0,
    demo,
    isAway: false,
    provedUntil: null as string | null,
    /** The changes sent, as `[route, body]`. */
    sent: [] as [string, Record<string, unknown>][],
  };
  const lacksProof = (proof: unknown) => {
    if (server.provedUntil || proof === RIGHT_CODE) {
      server.provedUntil = "2026-12-30T10:15:00Z";
      return null;
    }
    return json(
      proof
        ? { code: "wrong_proof", error: "That code isn't right." }
        : { code: "proof_needed", error: "Type your code first." },
      403,
    );
  };
  const settings = () =>
    Object.entries(server.values).map(([key, value]) => ({
      key,
      ...(hidden.includes(key) ? { hidden_in_a_demo: ["value"] } : { value }),
      locked: locked.includes(key) ? ("environment" as const) : null,
    }));
  const change = (route: string, body: Record<string, unknown>) => {
    if (route === "/api/v1/security/seen") {
      const { events } = server.report;
      server.report = {
        ...server.report,
        events: events.map((event) => ({ ...event, is_new: false })),
      };
      return new Response(null, { status: 204 });
    }
    if (route === "/api/v1/security/demo/seen") {
      const { on, person } = server.report.public_demo;
      server.report = { ...server.report, public_demo: { on, person } };
      return new Response(null, { status: 204 });
    }
    if (server.slowedFor) {
      return new Response(
        JSON.stringify({ code: "too_many_tries", error: "Too many tries." }),
        { status: 429, headers: { "Retry-After": String(server.slowedFor) } },
      );
    }
    if (route === "/api/settings") {
      const updates = body.updates as Record<string, string>;
      const refused = Object.keys(updates).some((key) => PROVED.includes(key))
        ? lacksProof(body.proof)
        : null;
      if (refused) {
        return refused;
      }
      if (server.refusal) {
        const fields = [{ key: "", message: server.refusal }];
        return json({ error: "Not saved.", fields }, 400);
      }
      server.values = { ...server.values, ...updates };
      const arrival = server.arrivalAfter ?? server.report.arrival;
      server.report = { ...server.report, arrival };
      return json({ settings: settings() });
    }
    const refused = lacksProof(body.proof);
    if (!refused && route === "/api/v1/security/demo" && server.demo) {
      const person_id = body.person_id as string | null;
      server.demo = { ...server.demo, person_id };
    }
    const { service: connected } = server.report;
    if (!refused && connected && route.endsWith("/sign-in-service/direct")) {
      const service = { ...connected, direct: body.direct === true };
      server.report = { ...server.report, service };
    }
    if (!refused && route.endsWith("/sign-in-service/disconnect")) {
      server.report = { ...server.report, service: null };
    }
    if (refused || route !== "/api/v1/security/sign-in-service") {
      return refused ?? new Response(null, { status: 204 });
    }
    if (server.serviceRefusal) {
      return json({ code: "unusable", ...server.serviceRefusal }, 422);
    }
    const { name, address, client_id, strong_words } =
      body as unknown as ConnectedService;
    const service: ConnectedService = {
      name: name || "id.example.org",
      address,
      client_id,
      strong_words,
      set_on_server: false,
      // Another address is another service.
      ...(connected?.address === address
        ? connected && {
            direct: connected.direct,
            people: connected.people,
            only_way_in: connected.only_way_in,
          }
        : { direct: false, people: server.usersThere, only_way_in: [] }),
    } as ConnectedService;
    server.report = { ...server.report, service };
    server.me = server.meAfter ?? server.me;
    return new Response(null, { status: 204 });
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    if (server.isAway) {
      throw new TypeError("Failed to fetch");
    }
    const url = String(input);
    if (init?.method && init.method !== "GET") {
      const body = JSON.parse(String(init.body)) as Record<string, unknown>;
      server.sent.push([url, body]);
      return change(url, body);
    }
    switch (url) {
      case "/api/v1/security":
        return json({ ...server.report, settings: settings() });
      case "/api/v1/security/demo":
        return json(server.demo);
      case "/api/v1/security/news":
        return json({
          news:
            server.report.public_demo.look_at !== undefined ||
            server.report.events.some((each) => each.is_new),
        });
      case "/api/v1/people":
        return json({ people: server.people, groups: [] });
      case "/api/v1/me":
        return json({
          sign_in_name: "nora",
          admin: true,
          other_admins: ["ines"],
          password: { changed_at: "2026-11-03T10:00:00Z" },
          authenticator: { added_at: "2026-11-03T10:00:00Z" },
          code_needed: true,
          tie: null,
          sign_in_service: server.report.service?.name ?? null,
          proved_until: server.provedUntil,
          sign_ins: [],
          agent_keys: [],
          agents: { connect: true, change_notes: true },
          notices: [],
          ...server.me,
        });
      default:
        return json({ state: "signed_in", person: NORA });
    }
  });
  return server;
}
