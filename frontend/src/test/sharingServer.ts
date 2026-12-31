// A server for the tests of who can open a Vault: it keeps the people, the
// groups, the Vaults and their grants in memory, and tells each reader what the
// real one tells them.

import { vi } from "vitest";

import type { ListedGroup, ListedPerson } from "../features/people/people";
import type { GrantLevel, VaultSummary } from "../types";
import type { HomeFolders } from "../features/signing-in";
import type { RemovedVault } from "../features/vault-access/removedVaults";
import { healthyVault } from "./fixtures/vaults";
import { RIGHT_CODE } from "./peopleServer";

export type SharedVault = {
  name: string;
  owner: string | null;
  grants: Record<string, GrantLevel>;
  /** What each group may do, by its name. */
  groups?: Record<string, GrantLevel>;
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
  groups = {},
  homeFolders = { ready: true },
  removed = [],
}: {
  viewer: string;
  vaults: SharedVault[];
  people?: string[];
  /** Who is in each group, by its name. */
  groups?: Record<string, string[]>;
  homeFolders?: HomeFolders;
  removed?: RemovedVault[];
}) {
  const server = {
    vaults,
    people,
    groups,
    admins: ["nora"],
    homeFolders,
    removed,
    /** Counts the changes to the list of Vaults. */
    revision: 1,
    /** What the next change is refused with. */
    refusal: null as { code: string; message?: string; error?: string } | null,
    /** The folder a Vault that is given away leaves behind. */
    leftBehind: undefined as string | undefined,
    /** Whether a change to a Vault never gets an answer. */
    isSilent: false,
    /** Whether the list of Vaults can't be read. */
    vaultsAway: false,
    /** What a read of the note counts, the last after a change, waits for. */
    held: Promise.resolve(),
    /** The changes sent to a Vault's access list. */
    sent: [] as unknown[][],
    /** Every address asked for. */
    asked: [] as string[],
  };
  const isAdmin = () => server.admins.includes(viewer);
  const person = (name: string) => ({
    person_id: `id-${name}`,
    sign_in_name: name,
    you: name === viewer,
  });
  const maybeJoined = (name: string) => ({
    ...person(name),
    joined: name !== "lotte",
  });
  const levelOf = (vault: SharedVault) => {
    if (vault.owner === viewer) {
      return "owner";
    }
    const routes = [
      vault.grants[viewer],
      ...Object.entries(vault.groups ?? {})
        .filter(([name]) => server.groups[name]?.includes(viewer))
        .map(([, level]) => level),
    ];
    return routes.includes("read_write")
      ? "read_write"
      : routes.find((level) => level);
  };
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
        shared_with: [
          ...Object.entries(vault.grants).map(([name, given]) => ({
            ...maybeJoined(name),
            level: given,
          })),
          ...Object.entries(vault.groups ?? {}).map(([name, given]) => ({
            group_id: `group-${name}`,
            name,
            level: given,
            people: (server.groups[name] ?? []).map(maybeJoined),
          })),
        ],
      },
    };
  };
  const listed = (name: string): ListedPerson => ({
    id: `id-${name}`,
    sign_in_name: name,
    admin: server.admins.includes(name),
    you: name === viewer,
    ...(name === "lotte" && {
      invite: { ends_at: "2027-01-04T10:00:00Z", ran_out: false },
    }),
  });
  const listedGroups = (): ListedGroup[] =>
    Object.entries(server.groups).map(([name, members]) => ({
      id: `group-${name}`,
      name,
      people: members.map((member) => `id-${member}`),
    }));
  /** What an admin does to a group. */
  const changeGroup = (method: string, url: string, body: never) => {
    const { name, person_ids } = (body ?? {}) as {
      name?: string;
      person_ids?: string[];
    };
    server.sent.push([method, url.slice("/api/v1/".length), body]);
    if (server.refusal) {
      return json(server.refusal, 409);
    }
    if (method === "POST") {
      const members = (person_ids ?? []).map((id) => id.slice("id-".length));
      server.groups = { ...server.groups, [String(name)]: members };
      return json({ id: `group-${name}`, name }, 201);
    }
    const [, group, member] =
      /group-([^/]+)(?:\/people\/id-(.+)|\/name)?$/.exec(url) ?? [];
    const { [group]: members = [], ...others } = server.groups;
    if (member) {
      const rest = members.filter((each) => each !== member);
      server.groups = {
        ...server.groups,
        [group]: method === "PUT" ? [...rest, member] : rest,
      };
      return new Response(null, { status: 204 });
    }
    server.groups = name ? { ...others, [name]: members } : others;
    server.vaults = server.vaults.map((vault) => {
      const { [group]: level, ...left } = vault.groups ?? {};
      return {
        ...vault,
        groups: name && level ? { ...left, [name]: level } : left,
      };
    });
    return new Response(null, { status: 204 });
  };
  /** Add a Vault, remove one for everyone, or do what an admin does to one. */
  const changeVaults = (
    name: string | undefined,
    part: string | undefined,
    body: { name: string; person_id: string; proof?: string },
  ) => {
    const gone = server.removed.find((vault) => vault.name === name);
    switch (part) {
      case undefined: {
        if (gone) {
          break;
        }
        if (name) {
          server.vaults = server.vaults.filter((vault) => vault.name !== name);
          return json({ registry_revision: server.revision });
        }
        const added = { name: body.name, owner: viewer, grants: {} };
        server.vaults = [...server.vaults, added];
        return json({ vault: summaryOf(added) }, 201);
      }
      case "/owner":
        server.vaults = server.vaults.map((vault) =>
          vault.name === name
            ? { ...vault, owner: body.person_id.slice("id-".length) }
            : vault,
        );
        return json({
          registry_revision: server.revision,
          left_behind: server.leftBehind,
        });
      case "/delete-files":
        if (body.proof !== RIGHT_CODE) {
          return json(
            { code: "proof_needed", error: "Type your code first." },
            403,
          );
        }
        break;
      default:
        server.vaults = [
          ...server.vaults,
          {
            name: String(name),
            owner: gone?.owner?.sign_in_name ?? null,
            grants: {},
          },
        ];
    }
    server.removed = server.removed.filter((vault) => vault !== gone);
    return new Response(null, { status: 204 });
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    server.asked.push(`${method} ${url}`);
    if (url === "/api/v1/vaults" && method === "GET") {
      if (server.vaultsAway) {
        return json({ error: "Away." }, 500);
      }
      const reached = server.vaults.filter((vault) => levelOf(vault));
      const others = server.vaults.filter((vault) => !levelOf(vault));
      return json({
        registry_revision: server.revision,
        collection_revision: 1,
        demo_mode: false,
        vaults: reached.map(summaryOf),
        ...(isAdmin() ? { unreadable_vaults: others.map(summaryOf) } : {}),
      });
    }
    if (url === "/api/v1/vaults/all/stats") {
      await server.held;
      return json({
        data: server.vaults
          .filter((vault) => levelOf(vault))
          .map((vault) => ({ vault_id: `vault-${vault.name}`, note_count: 7 })),
      });
    }
    const changeOfVaults =
      /^\/api\/v1\/(?:removed-)?vaults(?:\/vault-([^/?]+))?(\/owner|\/bring-back|\/delete-files)?(?:\?.*)?$/.exec(
        url,
      );
    if (changeOfVaults && method !== "GET") {
      const [, name, part] = changeOfVaults;
      const body = init?.body ? JSON.parse(String(init.body)) : null;
      server.sent.push([method, `${name ?? ""}${part ?? ""}`, body]);
      if (server.isSilent) {
        throw new TypeError("no answer");
      }
      if (server.refusal) {
        return json(server.refusal, 409);
      }
      server.revision += 1;
      return changeVaults(name, part, body);
    }
    if (url === "/api/v1/removed-vaults") {
      return json({
        registry_revision: server.revision,
        vaults: server.removed,
      });
    }
    if (url === "/api/v1/people") {
      return json({
        people: server.people.map(listed),
        groups: listedGroups(),
      });
    }
    if (url.startsWith("/api/v1/groups")) {
      const body = init?.body ? JSON.parse(String(init.body)) : null;
      return changeGroup(method, url, body as never);
    }
    if (url === "/api/v1/me") {
      return json({
        sign_in_name: viewer,
        admin: isAdmin(),
        other_admins: server.admins.filter((name) => name !== viewer),
        home_folders: server.homeFolders,
        password: null,
        authenticator: { added_at: null },
        code_needed: true,
        proved_until: null,
        sign_ins: [],
        agent_keys: [],
        agents: { connect: true, change_notes: true },
        notices: [],
      });
    }
    if (url === "/api/settings") {
      return isAdmin()
        ? json({ settings: [] })
        : json({ code: "not_an_admin", error: "Only an admin can." }, 403);
    }
    const access =
      /^\/api\/v1\/vaults\/vault-(.+)\/access\/(?:id-|groups\/group-)(.+)$/.exec(
        url,
      );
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
        const part = url.includes("/access/groups/") ? "groups" : "grants";
        const grants = { ...vault[part] };
        if (method === "PUT") {
          grants[whom] = body.level;
        } else {
          delete grants[whom];
        }
        return { ...vault, [part]: grants };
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
