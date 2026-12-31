// A server for the tests of "People and groups": it keeps the people in memory,
// answers as the real one does, and asks an admin for a proof.

import { vi } from "vitest";

import type { AgentKey } from "../features/agent-keys";
import type { ListedPerson } from "../features/people/people";
import { aKey, SECRET } from "./ownPageServer";

export const RIGHT_CODE = "123456";

const WAYS: ListedPerson["signs_in_with"] = ["password", "authenticator"];

export const NORA: ListedPerson = {
  id: "id-nora",
  sign_in_name: "nora",
  admin: true,
  you: true,
  signs_in_with: WAYS,
};
export const INES: ListedPerson = {
  id: "id-ines",
  sign_in_name: "ines",
  admin: true,
  you: false,
  signs_in_with: WAYS,
};
export const TOMAS: ListedPerson = {
  id: "id-tomas",
  sign_in_name: "tomas",
  admin: false,
  you: false,
  signs_in_with: WAYS,
};
export const LOTTE: ListedPerson = {
  id: "id-lotte",
  sign_in_name: "lotte",
  admin: false,
  you: false,
  invite: { ends_at: "2027-01-04T10:00:00Z", ran_out: false },
  signs_in_with: [],
};
export const BRAM: ListedPerson = {
  id: "id-bram",
  sign_in_name: "bram",
  admin: false,
  you: false,
  invite: { ends_at: "2026-12-20T10:00:00Z", ran_out: true },
  signs_in_with: [],
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

export function fakePeople(
  people: ListedPerson[] = [NORA, INES, TOMAS, LOTTE, BRAM],
) {
  const server = {
    people,
    provedUntil: null as string | null,
    /** What the next change is refused with. */
    refusal: null as { code: string; error: string; field?: string } | null,
    /** The public address, when one is set. */
    address: null as string | null,
    isAway: false,
    /** The two switches over every agent key. */
    agents: { connect: true, change_notes: true },
    /** The changes sent, as `[method, route, body]`. */
    sent: [] as [string, string, Record<string, unknown>][],
  };
  const linkTo = (page: string, code: string, ends_at: string) => ({
    code,
    link: server.address && `${server.address}/${page}#${code}`,
    ends_at,
  });
  const invite = (code: string) =>
    linkTo("invite", code, "2027-01-06T10:00:00Z");
  const update = (id: string, part: Partial<ListedPerson>) => {
    server.people = server.people.map((person) =>
      person.id === id ? { ...person, ...part } : person,
    );
    return new Response(null, { status: 204 });
  };
  const lacksProof = (proof: unknown) => {
    if (server.provedUntil) {
      return null;
    }
    if (proof !== RIGHT_CODE) {
      return json(
        proof
          ? { code: "wrong_proof", error: "That code isn't right." }
          : { code: "proof_needed", error: "Type your code first." },
        403,
      );
    }
    server.provedUntil = "2026-12-30T10:15:00Z";
    return null;
  };
  const answer = (
    route: string,
    body: Record<string, unknown>,
    method: string,
  ) => {
    if (server.refusal) {
      return json(server.refusal, 409);
    }
    const [id, ...parts] = route.split("/");
    const part = parts.length > 0 ? parts.join("/") : undefined;
    const person = server.people.find((each) => each.id === id);
    if (parts[0] === "agent-keys" && person) {
      const keys = person.agent_keys ?? [];
      if (method === "DELETE") {
        return update(id, {
          agent_keys: keys.filter((key) => key.id !== parts[1]),
        });
      }
      const refused = lacksProof(body.proof);
      if (!refused) {
        const { name, level, vaults, ends_at } = body as unknown as AgentKey;
        const you = server.people.find((each) => each.you);
        const made = { name, level, vaults, ends_at, id: "key-new" };
        update(id, {
          agent_keys: [
            aKey({
              ...made,
              person_id: id,
              made_by: you?.sign_in_name,
              last_used_at: null,
            }),
            ...keys,
          ],
        });
      }
      return (
        refused ?? json({ id: "key-new", key: SECRET, address: null }, 201)
      );
    }
    switch (part) {
      case undefined:
        server.people = [
          ...server.people,
          {
            ...LOTTE,
            id: "id-new",
            sign_in_name: String(body.sign_in_name),
            invite: { ends_at: "2027-01-06T10:00:00Z", ran_out: false },
          },
        ];
        return json(
          { id: "id-new", sign_in_name: body.sign_in_name, ...invite("fresh") },
          201,
        );
      case "invite":
        update(id, {
          invite: { ends_at: "2027-01-06T10:00:00Z", ran_out: false },
        });
        return json(invite("again"));
      case "sign-in-name":
        return update(id, { sign_in_name: String(body.sign_in_name) });
      case "admin":
        return (
          lacksProof(body.proof) ?? update(id, { admin: body.admin === true })
        );
      case "reset-link": {
        const refused = lacksProof(body.proof);
        const ends_at = "2026-12-31T10:00:00Z";
        if (!refused) {
          update(id, { reset_link: { ends_at, made_on_server: false } });
        }
        return refused ?? json(linkTo("reset", "back-in", ends_at));
      }
      case "reset-link/cancel":
        return update(id, { reset_link: undefined });
      case "sign-ins/end":
        return lacksProof(body.proof) ?? new Response(null, { status: 204 });
      case "authenticator/remove":
        return (
          lacksProof(body.proof) ?? update(id, { signs_in_with: ["password"] })
        );
      case "sign-in-service/remove":
        return lacksProof(body.proof) ?? update(id, { tie: undefined });
      default: {
        const refused = person?.admin ? lacksProof(body.proof) : null;
        if (!refused) {
          server.people = server.people.filter((each) => each.id !== id);
        }
        return refused ?? new Response(null, { status: 204 });
      }
    }
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    if (server.isAway) {
      throw new TypeError("Failed to fetch");
    }
    const url = String(input);
    if (url === "/api/v1/people" && !init?.method) {
      return json({ people: server.people, groups: [] });
    }
    if (url.startsWith("/api/v1/people")) {
      const route = url.slice("/api/v1/people/".length);
      const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
      server.sent.push([String(init?.method), route, body]);
      return answer(route, body, String(init?.method));
    }
    const you = server.people.find((person) => person.you);
    if (url === "/api/v1/me") {
      return json({
        sign_in_name: you?.sign_in_name,
        password: { changed_at: null },
        authenticator: { added_at: null },
        tie: null,
        proved_until: server.provedUntil,
        sign_ins: [],
        agent_keys: you?.agent_keys ?? [],
        agents: server.agents,
        notices: [],
      });
    }
    return json({ state: "signed_in", person: you });
  });
  return server;
}
