// A server for the tests of a person's own page: it answers `/api/v1/me` and
// the changes under it from one page in memory, asks for a proof as the real
// one does, and keeps what it was sent.

import { vi } from "vitest";

import type { AgentKey, KeyLevel } from "../features/agent-keys";
import type { VaultSummary } from "../types";
import type { OwnPage, OwnSignIn } from "../features/signing-in/ownPage";

export const RIGHT_CODE = "123456";
export const TOO_MANY_TRIES = "Too many wrong tries. Wait a moment.";
export const RIGHT_PASSWORD = "the old password";

export const HERE: OwnSignIn = {
  id: "here",
  this_device: true,
  way_in: "password",
  device: "Firefox on Linux",
  address: "192.168.1.20",
  place: "home",
  signed_in_at: "2026-12-02T10:00:00Z",
  last_used_at: "2026-12-30T10:00:00Z",
  kept: true,
  ends_at: "2027-01-29T10:00:00Z",
};
export const CHROME: OwnSignIn = {
  id: "chrome",
  this_device: false,
  way_in: "password",
  device: "Chrome on Windows",
  address: "203.0.113.40",
  place: "outside",
  signed_in_at: "2026-12-28T10:00:00Z",
  last_used_at: "2026-12-28T11:00:00Z",
  kept: false,
  ends_at: null,
};

/** A key as the server lists it. */
export const aKey = (over: Partial<AgentKey> = {}): AgentKey => ({
  id: "key-1",
  person_id: "id-lotte",
  name: "Claude Code on the laptop",
  level: "read_write",
  vaults: "every",
  made_at: "2026-11-04T10:00:00Z",
  made_by: null,
  ends_at: null,
  ended: false,
  last_used_at: "2026-12-30T09:40:00Z",
  ...over,
});
export const SECRET = "hdk-the-secret-of-this-test";

const LEVELS: KeyLevel[] = ["read", "read_write", "manage", "admin"];

/** What a request asks for, without the proof it gives. */
const without = (body: Record<string, unknown>) => {
  const rest = { ...body };
  delete rest.proof;
  return rest;
};

const refusal = (
  status: number,
  code: string,
  message: string,
  field?: string,
) => new Response(JSON.stringify({ code, error: message, field }), { status });

/** The moment of these tests. The page leaves the year out of a date in this
 * one, and tells whether a proof still counts. */
export const stopTheClock = () =>
  vi.useFakeTimers({
    toFake: ["Date"],
    now: new Date("2026-12-30T10:00:00Z"),
  });

export function fakeOwnPage(over: Partial<OwnPage> = {}) {
  const server = {
    page: {
      sign_in_name: "lotte",
      admin: true,
      other_admins: [],
      password: { changed_at: "2026-11-03T10:00:00Z" },
      authenticator: { added_at: "2026-11-03T10:00:00Z" },
      code_needed: true,
      tie: null,
      sign_in_service: null,
      proved_until: null,
      sign_ins: [HERE, CHROME],
      agent_keys: [],
      agents: { connect: true, change_notes: true },
      notices: [],
      ...over,
    } as OwnPage,
    /** The changes sent, as `[route, body]`. One that is no POST or PUT has
     * its method before the route. */
    sent: [] as [string, Record<string, unknown>][],
    /** What the server says its address is, once one is set. */
    address: null as string | null,
    /** Seconds this browser has to wait after too many wrong tries. */
    slowedFor: 0,
    /** The Vaults they reach. */
    vaults: [] as VaultSummary[],
  };
  const change = (part: Partial<OwnPage>) => {
    server.page = { ...server.page, ...part };
    return new Response(null, { status: 204 });
  };
  const onlyHere = () => ({
    sign_ins: server.page.sign_ins.filter((signIn) => signIn.this_device),
  });
  const more = (key: AgentKey, body: Record<string, unknown>) =>
    LEVELS.indexOf(body.level as KeyLevel) > LEVELS.indexOf(key.level) ||
    (body.vaults !== undefined && key.vaults !== "every");
  const answer = (
    route: string,
    body: Record<string, unknown>,
    method = "POST",
  ) => {
    const keyId = route.split("agent-keys/")[1];
    const key = server.page.agent_keys.find(({ id }) => id === keyId);
    if (method === "DELETE" && key) {
      return change({
        agent_keys: server.page.agent_keys.filter((each) => each !== key),
      });
    }
    const changed = () => {
      const changes = without(body);
      return change({
        agent_keys: server.page.agent_keys.map((each) =>
          each === key ? { ...each, ...changes } : each,
        ),
      });
    };
    if (method === "PATCH" && key && !more(key, body)) {
      return changed();
    }
    if (route === "notices/settle") {
      const ids = body.ids as string[];
      return change({
        notices: server.page.notices.filter(({ id }) => !ids.includes(id)),
      });
    }
    if (route === "authenticator/new-key") {
      return new Response(
        JSON.stringify({
          key: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
          address: "otpauth://totp/Hatchdoor:lotte?secret=ABCDEFGH",
          scan: ["10", "01"],
        }),
      );
    }
    if (server.slowedFor > 0) {
      return new Response(
        JSON.stringify({ code: "too_many_tries", error: TOO_MANY_TRIES }),
        { status: 429, headers: { "Retry-After": String(server.slowedFor) } },
      );
    }
    // jsdom goes nowhere but to a fragment.
    if (route === "proof/leave") {
      return new Response(JSON.stringify({ address: "#at-the-service" }));
    }
    if (!server.page.proved_until) {
      if (!body.proof) {
        return refusal(403, "proof_needed", "Type your code first.", "proof");
      }
      const isRight = server.page.authenticator
        ? body.proof === RIGHT_CODE
        : body.proof === RIGHT_PASSWORD;
      if (!isRight) {
        const what = server.page.authenticator
          ? "That code isn't right."
          : "That isn't your password.";
        return refusal(403, "wrong_proof", what, "proof");
      }
      change({ proved_until: "2026-12-30T10:15:00Z" });
    }
    const others = body.sign_out_others ? onlyHere() : {};
    switch (route) {
      case "password/remove":
        return change({
          password: null,
          sign_ins: server.page.sign_ins.filter(
            ({ this_device, way_in }) => this_device || way_in === "service",
          ),
        });
      case "password":
        if (method === "POST") {
          return change({ password: { changed_at: "2026-12-30T10:00:00Z" } });
        }
        return body.current_password === RIGHT_PASSWORD
          ? change({
              ...others,
              password: { changed_at: "2026-12-30T10:00:00Z" },
            })
          : refusal(
              403,
              "wrong_current_password",
              "That isn't your current password.",
              "current_password",
            );
      case "authenticator":
        return change({
          ...others,
          authenticator: { added_at: "2026-12-30T10:00:00Z" },
        });
      case "sign-in-service/leave":
        return new Response(JSON.stringify({ address: "#at-the-service" }));
      case "sign-in-service/remove":
        return change({ tie: null });
      case "authenticator/remove":
        return change({ ...others, authenticator: null });
      case "sign-ins/end":
        return change({
          sign_ins: server.page.sign_ins.filter(({ id }) => id !== body.id),
        });
      case "sign-ins/end-others":
        return change(onlyHere());
      case "agent-keys": {
        change({
          agent_keys: [
            aKey({ ...without(body), id: "key-new", last_used_at: null }),
            ...server.page.agent_keys,
          ],
        });
        return new Response(
          JSON.stringify({
            id: "key-new",
            key: SECRET,
            address: server.address,
          }),
          { status: 201 },
        );
      }
      default:
        return key ? changed() : change({});
    }
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (url === "/api/v1/me") {
      return new Response(JSON.stringify(server.page));
    }
    if (url === "/api/v1/vaults") {
      return new Response(
        JSON.stringify({
          registry_revision: 1,
          collection_revision: 1,
          demo_mode: false,
          vaults: server.vaults,
        }),
      );
    }
    if (!url.startsWith("/api/v1/me/")) {
      return new Response(null, { status: 204 });
    }
    const route = url.slice("/api/v1/me/".length);
    const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
    const method = init?.method;
    const isNamed = method === "PATCH" || method === "DELETE";
    server.sent.push([isNamed ? `${method} ${route}` : route, body]);
    return answer(route, body, method);
  });
  return server;
}
