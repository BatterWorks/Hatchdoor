// A server for the tests of who can open a Vault: it keeps the people, the
// Vaults and their grants in memory, and tells each reader what the real one
// tells them.

import { vi } from "vitest";

import type { ListedPerson } from "../features/people/people";
import type { GrantLevel, VaultSummary } from "../types";
import { healthyVault } from "./fixtures/vaults";

export type SharedVault = {
  name: string;
  owner: string | null;
  grants: Record<string, GrantLevel>;
  summary?: Partial<VaultSummary>;
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const NO_CHANGES = {
  mutate: false,
  pull: false,
  push: false,
  retry: false,
  commit: false,
  sync: false,
};

/** nora is an admin, tomas and wim are not, and lotte has not joined yet. */
export const PEOPLE = ["nora", "tomas", "wim", "lotte"];

export function fakeSharing({
  viewer,
  vaults,
  people = PEOPLE,
}: {
  viewer: string;
  vaults: SharedVault[];
  people?: string[];
}) {
  const server = {
    vaults,
    people,
    admins: ["nora"],
    /** What the next change is refused with. */
    refusal: null as { code: string; message?: string; error?: string } | null,
    /** The changes sent to a Vault's access list. */
    sent: [] as unknown[],
    /** Every address asked for. */
    asked: [] as string[],
  };
  const isAdmin = () => server.admins.includes(viewer);
  const person = (name: string) => ({
    person_id: `id-${name}`,
    sign_in_name: name,
    you: name === viewer,
  });
  const levelOf = (vault: SharedVault) =>
    vault.owner === viewer ? "owner" : vault.grants[viewer];
  const summaryOf = (vault: SharedVault): VaultSummary => {
    const level = levelOf(vault);
    const manages = level === "owner" || isAdmin();
    const base = healthyVault(vault.name, {
      source: { type: "local", path: `/vaults/${vault.name}` },
      ...vault.summary,
      vault_id: `vault-${vault.name}`,
    });
    return {
      ...base,
      source: manages ? base.source : undefined,
      capabilities: {
        ...base.capabilities,
        ...(level === "owner" || level === "read_write" ? {} : NO_CHANGES),
      },
      access: {
        ...(level && { level }),
        manages,
        ...(vault.owner !== null && { owner: person(vault.owner) }),
        shared_with: Object.entries(vault.grants).map(([name, given]) => ({
          ...person(name),
          level: given,
          joined: name !== "lotte",
        })),
      },
    };
  };
  const listed = (name: string): ListedPerson => ({
    id: `id-${name}`,
    sign_in_name: name,
    admin: server.admins.includes(name),
    you: name === viewer,
  });
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    server.asked.push(`${method} ${url}`);
    if (url === "/api/v1/vaults") {
      const reached = server.vaults.filter((vault) => levelOf(vault));
      const others = server.vaults.filter((vault) => !levelOf(vault));
      return json({
        registry_revision: 1,
        collection_revision: 1,
        demo_mode: false,
        vaults: reached.map(summaryOf),
        ...(isAdmin() ? { unreadable_vaults: others.map(summaryOf) } : {}),
      });
    }
    if (url === "/api/v1/vaults/all/stats") {
      return json({
        data: server.vaults
          .filter((vault) => levelOf(vault))
          .map((vault) => ({ vault_id: `vault-${vault.name}`, note_count: 7 })),
      });
    }
    if (url === "/api/v1/people") {
      return json({ people: server.people.map(listed) });
    }
    if (url === "/api/v1/me") {
      return json({
        sign_in_name: viewer,
        admin: isAdmin(),
        other_admins: [],
        password: null,
        authenticator: null,
        proved_until: null,
        sign_ins: [],
        notices: [],
      });
    }
    if (url === "/api/settings") {
      return isAdmin()
        ? json({ settings: [] })
        : json({ code: "not_an_admin", error: "Only an admin can." }, 403);
    }
    const access = /^\/api\/v1\/vaults\/vault-(.+)\/access\/id-(.+)$/.exec(url);
    if (access) {
      const [, name, whom] = access;
      const body = init?.body ? JSON.parse(String(init.body)) : null;
      server.sent.push([method, name, whom, body?.level ?? null]);
      if (server.refusal) {
        return json(server.refusal, 409);
      }
      server.vaults = server.vaults.map((vault) => {
        if (vault.name !== name) {
          return vault;
        }
        const grants = { ...vault.grants };
        if (method === "PUT") {
          grants[whom] = body.level;
        } else {
          delete grants[whom];
        }
        return { ...vault, grants };
      });
      return new Response(null, { status: 204 });
    }
    if (url.includes("/recent?")) {
      return json({ data: [] });
    }
    return json({ state: "signed_in", person: listed(viewer) });
  });
  return server;
}
