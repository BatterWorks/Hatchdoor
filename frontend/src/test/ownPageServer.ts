// A server for the tests of a person's own page: it answers `/api/v1/me` and
// the changes under it from one page in memory, asks for a proof as the real
// one does, and keeps what it was sent.

import { vi } from "vitest";

import type { OwnPage, OwnSignIn } from "../features/signing-in/ownPage";

export const RIGHT_CODE = "123456";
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
      proved_until: null,
      sign_ins: [HERE, CHROME],
      notices: [],
      ...over,
    } as OwnPage,
    /** The changes sent, as `[route, body]`. */
    sent: [] as [string, Record<string, unknown>][],
  };
  const change = (part: Partial<OwnPage>) => {
    server.page = { ...server.page, ...part };
    return new Response(null, { status: 204 });
  };
  const onlyHere = () => ({
    sign_ins: server.page.sign_ins.filter((signIn) => signIn.this_device),
  });
  const answer = (route: string, body: Record<string, unknown>) => {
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
    if (!server.page.proved_until) {
      if (!body.proof) {
        return refusal(403, "proof_needed", "Type your code first.", "proof");
      }
      if (body.proof !== RIGHT_CODE) {
        return refusal(403, "wrong_proof", "That code isn't right.", "proof");
      }
      change({ proved_until: "2026-12-30T10:15:00Z" });
    }
    const others = body.sign_out_others ? onlyHere() : {};
    switch (route) {
      case "password":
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
        return change(others);
      case "sign-ins/end":
        return change({
          sign_ins: server.page.sign_ins.filter(({ id }) => id !== body.id),
        });
      case "sign-ins/end-others":
        return change(onlyHere());
      default:
        return change({});
    }
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (url === "/api/v1/me") {
      return new Response(JSON.stringify(server.page));
    }
    if (!url.startsWith("/api/v1/me/")) {
      return new Response(null, { status: 204 });
    }
    const route = url.slice("/api/v1/me/".length);
    const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
    server.sent.push([route, body]);
    return answer(route, body);
  });
  return server;
}
