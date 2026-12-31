import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
  type Mock,
} from "vitest";

import {
  connectAgent,
  DISMISSED_KEY,
  dismissFirstRun,
  fetchAgentSetup,
  fetchFreshInstall,
  recordSearchResults,
  reopenFirstRun,
  resetFirstRunForTests,
  SEARCH_KEY,
  setUsageReport,
  shouldShowFirstRun,
  type AgentSetup,
} from "./firstRun";

type Call = { url: string; method: string; body: unknown };

/** Answers each request by `METHOD url`, recording what was sent. */
function serve(routes: Record<string, { status?: number; body: unknown }>): {
  fetchMock: Mock;
  calls: Call[];
} {
  const calls: Call[] = [];
  const fetchMock = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push({
        url,
        method,
        body: init?.body ? JSON.parse(String(init.body)) : undefined,
      });
      const route = routes[`${method} ${url}`];
      if (!route) return new Response("{}", { status: 404 });
      return new Response(JSON.stringify(route.body), {
        status: route.status ?? 200,
      });
    }) as unknown as Mock;
  return { fetchMock, calls };
}

function setting(
  key: string,
  value: string | null,
  extra: Partial<{ locked: string | null }> = {},
) {
  return { key, value, locked: null, ...extra };
}

function settingsBody(
  overrides: Record<string, ReturnType<typeof setting>> = {},
  lastAgent: unknown = null,
) {
  const base = {
    HATCHDOOR_MCP_ENABLED: setting("HATCHDOOR_MCP_ENABLED", "false"),
    HATCHDOOR_MCP_WRITE_ENABLED: setting(
      "HATCHDOOR_MCP_WRITE_ENABLED",
      "false",
    ),
    HATCHDOOR_UPDATE_CHECK_ENABLED: setting(
      "HATCHDOOR_UPDATE_CHECK_ENABLED",
      "false",
    ),
    ...overrides,
  };
  return { settings: Object.values(base), last_agent: lastAgent };
}

const OFF: AgentSetup = {
  mcpEnabled: false,
  mcpLocked: false,
  writesEnabled: false,
  updateCheckEnabled: false,
  updateCheckLocked: false,
  usageReportEnabled: false,
  usageReportLocked: false,
  lastAgent: null,
};

beforeEach(() => {
  window.localStorage.clear();
  resetFirstRunForTests();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("shouldShowFirstRun", () => {
  const base = {
    demoMode: false,
    freshInstall: true,
    dismissed: false,
    reopened: false,
  };

  it("shows on a fresh install until dismissed", () => {
    expect(shouldShowFirstRun(base)).toBe(true);
    expect(shouldShowFirstRun({ ...base, dismissed: true })).toBe(false);
  });

  it("never shows on its own to an upgraded install", () => {
    expect(shouldShowFirstRun({ ...base, freshInstall: false })).toBe(false);
  });

  it("shows on any install once reopened from Help", () => {
    expect(
      shouldShowFirstRun({ ...base, freshInstall: false, reopened: true }),
    ).toBe(true);
  });

  it("never shows in demo mode, even reopened", () => {
    expect(shouldShowFirstRun({ ...base, demoMode: true })).toBe(false);
    expect(
      shouldShowFirstRun({ ...base, demoMode: true, reopened: true }),
    ).toBe(false);
  });
});

describe("browser memory", () => {
  it("remembers a dismissal across loads, and forgets it when reopened", () => {
    dismissFirstRun();
    expect(window.localStorage.getItem(DISMISSED_KEY)).toBe("1");
    resetFirstRunForTests();
    reopenFirstRun();
    expect(window.localStorage.getItem(DISMISSED_KEY)).toBeNull();
  });

  it("keeps the first search that found something, and ignores empty ones", () => {
    recordSearchResults("  ", 3);
    recordSearchResults("nothing", 0);
    expect(window.localStorage.getItem(SEARCH_KEY)).toBeNull();
    recordSearchResults("recipes", 12);
    recordSearchResults("later", 4);
    expect(JSON.parse(window.localStorage.getItem(SEARCH_KEY)!)).toEqual({
      query: "recipes",
      count: 12,
    });
  });

  it("does not throw when storage does", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("blocked", "SecurityError");
    });
    expect(() => dismissFirstRun()).not.toThrow();
    expect(() => recordSearchResults("recipes", 1)).not.toThrow();
  });
});

describe("fetchFreshInstall", () => {
  it("reads the server's fresh_install flag", async () => {
    serve({
      "GET /api/v1/whats-new": { body: { fresh_install: true, releases: [] } },
    });
    expect(await fetchFreshInstall()).toBe(true);
  });

  it("treats a failed read as not fresh", async () => {
    serve({ "GET /api/v1/whats-new": { status: 500, body: {} } });
    expect(await fetchFreshInstall()).toBe(false);
  });
});

describe("fetchAgentSetup", () => {
  it("reads MCP, writes, the update check and the last agent", async () => {
    serve({
      "GET /api/settings": {
        body: settingsBody(
          {
            HATCHDOOR_MCP_ENABLED: setting("HATCHDOOR_MCP_ENABLED", "true"),
          },
          { name: "Claude Code", connected_at: "2026-10-03T09:00:00Z" },
        ),
      },
    });
    const result = await fetchAgentSetup();
    expect(result).toEqual({
      ok: true,
      value: {
        ...OFF,
        mcpEnabled: true,
        lastAgent: {
          name: "Claude Code",
          connected_at: "2026-10-03T09:00:00Z",
        },
      },
    });
  });
});

describe("the usage report setting", () => {
  it("is read as on and locked when the configuration file holds it on", async () => {
    serve({
      "GET /api/settings": {
        body: settingsBody({
          HATCHDOOR_USAGE_REPORT_ENABLED: setting(
            "HATCHDOOR_USAGE_REPORT_ENABLED",
            "true",
            { locked: "environment" },
          ),
        }),
      },
    });
    const result = await fetchAgentSetup();
    expect(result).toEqual({
      ok: true,
      value: { ...OFF, usageReportEnabled: true, usageReportLocked: true },
    });
  });

  it("is saved alone, leaving the update check as it was", async () => {
    const { calls } = serve({
      "PATCH /api/settings": {
        body: settingsBody({
          HATCHDOOR_USAGE_REPORT_ENABLED: setting(
            "HATCHDOOR_USAGE_REPORT_ENABLED",
            "true",
          ),
        }),
      },
    });
    const result = await setUsageReport(true);
    expect(result).toEqual({
      ok: true,
      value: { ...OFF, usageReportEnabled: true },
    });
    expect(calls.find((call) => call.method === "PATCH")?.body).toEqual({
      updates: { HATCHDOOR_USAGE_REPORT_ENABLED: "true" },
      confirm: [],
    });
  });
});

describe("connectAgent", () => {
  const MADE = {
    status: 201,
    body: { id: "k1", key: "hdk-secret", address: null },
  };
  const ON = {
    body: settingsBody({
      HATCHDOOR_MCP_ENABLED: setting("HATCHDOOR_MCP_ENABLED", "true"),
    }),
  };
  /** What was sent that changes something. */
  const changes = (calls: Call[]) =>
    calls
      .filter((call) => call.method !== "GET")
      .map(({ url, body }) => [url, body]);
  const A_READING_KEY = {
    name: "Codex",
    level: "read",
    vaults: "every",
    ends_at: null,
  };

  it("lets agents in, then makes a key that reads, with one proof", async () => {
    const { calls } = serve({
      "PATCH /api/settings": ON,
      "POST /api/v1/me/agent-keys": MADE,
    });
    const answer = await connectAgent(OFF, "Codex", "123456");
    expect(answer).toEqual({
      setup: { ...OFF, mcpEnabled: true },
      made: {
        id: "k1",
        name: "Codex",
        key: "hdk-secret",
        address: `${window.location.origin}/mcp`,
      },
    });
    // The switch over changing notes is not touched, whatever it says.
    expect(changes(calls)).toEqual([
      [
        "/api/settings",
        {
          updates: { HATCHDOOR_MCP_ENABLED: "true" },
          confirm: [],
          proof: "123456",
        },
      ],
      ["/api/v1/me/agent-keys", A_READING_KEY],
    ]);
  });

  it("only makes the key where agents may connect already", async () => {
    const { calls } = serve({ "POST /api/v1/me/agent-keys": MADE });
    await connectAgent({ ...OFF, mcpEnabled: true }, "Codex", "123456");
    expect(changes(calls)).toEqual([
      ["/api/v1/me/agent-keys", { ...A_READING_KEY, proof: "123456" }],
    ]);
  });

  it("sends the code with the key when agents could connect already", async () => {
    // Somebody switched it on after this page was read, so the code was not
    // taken for it.
    const { fetchMock, calls } = serve({
      "PATCH /api/settings": ON,
      "POST /api/v1/me/agent-keys": MADE,
    });
    const usual = fetchMock.getMockImplementation()!;
    fetchMock.mockImplementation(async (input, init) => {
      const answer = (await usual(input, init)) as Response;
      const isKey = init?.method === "POST";
      return isKey && !JSON.parse(String(init.body)).proof
        ? new Response(
            JSON.stringify({ code: "proof_needed", error: "The code." }),
            { status: 403 },
          )
        : answer;
    });
    expect(await connectAgent(OFF, "Codex", "123456")).toHaveProperty("made");
    expect(changes(calls).at(-1)).toEqual([
      "/api/v1/me/agent-keys",
      { ...A_READING_KEY, proof: "123456" },
    ]);
  });

  it("makes no key when letting agents in was refused", async () => {
    const { calls } = serve({
      "PATCH /api/settings": {
        status: 403,
        body: { code: "wrong_proof", error: "That code isn't right." },
      },
    });
    expect(await connectAgent(OFF, "Codex", "000000")).toEqual({
      refused: { code: "wrong_proof", message: "That code isn't right." },
    });
    expect(changes(calls)).toHaveLength(1);
  });
});
