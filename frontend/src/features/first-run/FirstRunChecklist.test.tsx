import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { apiFetch } from "../../api/api";
import { runEffects } from "../../test/timing";
import { healthyVault } from "../../test/fixtures/vaults";
import type { VaultSummary } from "../../types";
import { FirstRunChecklist } from "./FirstRunChecklist";
import {
  DISMISSED_KEY,
  recordSearchResults,
  resetFirstRunForTests,
} from "./firstRun";

vi.mock("../../api/api", () => ({ apiFetch: vi.fn() }));
const mockedApiFetch = vi.mocked(apiFetch);

type Call = { path: string; method: string; body: unknown };
let calls: Call[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function settings({
  mcp = false,
  writes = false,
  update = false,
  usage = false,
  usageLocked = null as null | "environment",
  lastAgent = null as null | { name: string; connected_at: string },
} = {}) {
  return {
    settings: [
      {
        key: "HATCHDOOR_MCP_ENABLED",
        value: String(mcp),
        locked: null as string | null,
      },
      {
        key: "HATCHDOOR_MCP_WRITE_ENABLED",
        value: String(writes),
        locked: null,
      },
      {
        key: "HATCHDOOR_UPDATE_CHECK_ENABLED",
        value: String(update),
        locked: null,
      },
      {
        key: "HATCHDOOR_USAGE_REPORT_ENABLED",
        value: String(usage),
        locked: usageLocked,
      },
    ],
    last_agent: lastAgent,
  };
}

const OWN_PAGE = {
  password: { changed_at: null },
  authenticator: { added_at: null },
  sign_in_name: "nora",
  proved_until: null,
  agent_keys: [],
  notices: [],
};

/** Routes `METHOD path` to a body; a function sees the request body. */
function serve(routes: Record<string, unknown | ((body: unknown) => unknown)>) {
  mockedApiFetch.mockImplementation(async (input, init) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ path, method, body });
    const route = routes[`${method} ${path}`];
    if (route === undefined && path === "/api/v1/me") return json(OWN_PAGE);
    if (route === undefined) return json({}, 404);
    return json(typeof route === "function" ? route(body) : route);
  });
}

function renderChecklist(vaults: VaultSummary[] = []) {
  const props = {
    onVaultCreated: vi.fn(),
    onAddGitVault: vi.fn(),
    onOpenSearch: vi.fn(),
  };
  render(
    <MemoryRouter>
      <FirstRunChecklist vaults={vaults} {...props} />
    </MemoryRouter>,
  );
  return props;
}

function step(name: string): HTMLElement {
  return screen.getByRole("heading", { name }).closest("li")!;
}

/** The checklist's own help link, in the paragraph under its intro text. The
 * steps and the update-check block carry more links with the same name. */
function introHelpLink(): HTMLElement {
  const intro = screen.getByText(/^Four steps from nothing/);
  return within(intro.nextElementSibling as HTMLElement).getByRole("button", {
    name: "How does this work? Adding your notes",
  });
}

beforeEach(() => {
  calls = [];
  window.localStorage.clear();
  resetFirstRunForTests();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  mockedApiFetch.mockReset();
});

describe("FirstRunChecklist", () => {
  it("opens on adding notes, with the Git option and the public demo", async () => {
    serve({ "GET /api/settings": settings() });
    const props = renderChecklist();

    expect(
      screen.getByRole("heading", { name: "Set up Hatchdoor" }),
    ).toBeVisible();
    expect(screen.getByText("1 of 4 done")).toBeVisible();
    expect(step("Add your notes")).toHaveAttribute("data-state", "open");
    expect(step("Choose a search model")).toHaveAttribute("data-state", "done");
    expect(
      screen.getByRole("link", { name: "Open the public demo" }),
    ).toHaveAttribute("href", "https://hatchdoor.battercloud.cc");
    fireEvent.click(
      screen.getByRole("button", { name: "Use a Git repository instead" }),
    );
    expect(props.onAddGitVault).toHaveBeenCalled();
    // The update-check block arrives with the settings response and brings a
    // second help link, so wait for it before picking out the intro's.
    await screen.findByText("Optional: tell me when there is a new version");
    expect(introHelpLink()).toBeVisible();
  });

  it("adds a picked folder as a Vault, named after the folder", async () => {
    serve({
      "GET /api/settings": settings(),
      "GET /api/v1/folders": {
        root: "/data/vault",
        root_found: true,
        path: "",
        markdown: { count: 412, at_least: false },
        vault: null,
        folders: [
          {
            name: "Notes",
            path: "Notes",
            markdown: { count: 412, at_least: false },
            vault: null,
            has_subfolders: false,
          },
        ],
        skipped_invalid_names: 0,
      },
      "GET /api/v1/vaults": {
        registry_revision: 7,
        collection_revision: 0,
        vaults: [],
      },
      "POST /api/v1/vaults": (body: unknown) => ({
        vault: { ...healthyVault("Notes"), ...(body as object) },
      }),
    });
    const props = renderChecklist();

    fireEvent.click(screen.getByRole("button", { name: "Pick a folder" }));
    fireEvent.click(await screen.findByRole("button", { name: /^Notes/ }));
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Notes");
    fireEvent.click(screen.getByRole("button", { name: "Add these notes" }));

    await waitFor(() => expect(props.onVaultCreated).toHaveBeenCalled());
    const create = calls.find(
      (call) => call.method === "POST" && call.path === "/api/v1/vaults",
    );
    expect(create?.body).toEqual({
      expected_registry_revision: 7,
      name: "Notes",
      source: { type: "local", path: "/data/vault/Notes" },
    });
  });

  it("adds a folder just made in the picker as a Vault, named after it (#494)", async () => {
    serve({
      "GET /api/settings": settings(),
      "GET /api/v1/folders": {
        root: "/data/vault",
        root_found: true,
        path: "",
        markdown: { count: 0, at_least: false },
        vault: null,
        folders: [],
        skipped_invalid_names: 0,
      },
      "POST /api/v1/folders": (body: unknown) => ({
        name: (body as { name: string }).name,
        path: (body as { name: string }).name,
        markdown: { count: 0, at_least: false },
        vault: null,
        has_subfolders: false,
      }),
      "GET /api/v1/vaults": {
        registry_revision: 7,
        collection_revision: 0,
        vaults: [],
      },
      "POST /api/v1/vaults": (body: unknown) => ({
        vault: { ...healthyVault("Journal"), ...(body as object) },
      }),
    });
    const props = renderChecklist();

    fireEvent.click(screen.getByRole("button", { name: "Pick a folder" }));
    fireEvent.click(await screen.findByRole("button", { name: /New folder/ }));
    const name = screen.getByLabelText(/Name of the new folder/);
    fireEvent.change(name, { target: { value: "Journal" } });
    fireEvent.keyDown(name, { key: "Enter" });

    expect(
      await screen.findByRole("button", { name: /^Journal/ }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue(
      "Journal",
    );
    expect(
      calls.filter((call) => call.method === "POST").map((call) => call.path),
    ).toEqual(["/api/v1/folders"]);

    fireEvent.click(screen.getByRole("button", { name: "Add these notes" }));
    await waitFor(() => expect(props.onVaultCreated).toHaveBeenCalled());
    const create = calls.find(
      (call) => call.method === "POST" && call.path === "/api/v1/vaults",
    );
    expect(create?.body).toEqual({
      expected_registry_revision: 7,
      name: "Journal",
      source: { type: "local", path: "/data/vault/Journal" },
    });
  });

  it("ticks adding notes once a Vault exists", () => {
    serve({ "GET /api/settings": settings() });
    renderChecklist([healthyVault("Recipes")]);
    expect(step("Add your notes")).toHaveAttribute("data-state", "done");
    expect(within(step("Add your notes")).getByText("Recipes")).toBeVisible();
    expect(step("Connect your agent")).toHaveAttribute("data-state", "open");
  });

  /** Fill in the form of the connect step and send it. */
  async function connect(name: string, code: string) {
    fireEvent.change(await screen.findByLabelText("Name of the key"), {
      target: { value: name },
    });
    fireEvent.change(screen.getByLabelText("The code from your phone"), {
      target: { value: code },
    });
    fireEvent.click(screen.getByRole("button", { name: "Connect an agent" }));
  }
  const block = () => document.querySelector(".key-block")!.textContent!;

  it("says so when this became a demo meanwhile, and keeps the name", async () => {
    serve({ "GET /api/settings": settings() });
    renderChecklist([healthyVault("Recipes")]);
    await screen.findByLabelText("Name of the key");
    const answers = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (path, init) =>
      init?.method === "PATCH"
        ? json({ code: "demo_read_only", error: "No." }, 403)
        : answers(path, init),
    );
    await connect("Codex", "123456");
    expect(
      await screen.findByText("This is a demo. Nothing can be changed here."),
    ).toBeVisible();
    expect(screen.getByLabelText("Name of the key")).toHaveValue("Codex");
  });

  it("connects an agent that reads, and shows what to paste into each app", async () => {
    serve({
      "GET /api/settings": settings(),
      "PATCH /api/settings": settings({ mcp: true }),
      "POST /api/v1/me/agent-keys": {
        id: "k1",
        key: "hdk-new",
        address: "https://notes.example.com/mcp",
      },
    });
    renderChecklist([healthyVault("Recipes")]);

    // It says what is missing before it asks anything of the server.
    fireEvent.click(
      await screen.findByRole("button", { name: "Connect an agent" }),
    );
    expect(screen.getByText(/Give the key a name/)).toBeVisible();
    await connect("Codex on the desktop", "123456");
    await screen.findByText("Copy this now.");

    const sent = calls.filter((call) => call.method !== "GET");
    expect(sent.map(({ path, body }) => [path, body])).toEqual([
      [
        "/api/settings",
        {
          updates: { HATCHDOOR_MCP_ENABLED: "true" },
          confirm: [],
          proof: "123456",
        },
      ],
      [
        "/api/v1/me/agent-keys",
        {
          name: "Codex on the desktop",
          level: "read",
          vaults: "every",
          ends_at: null,
        },
      ],
    ]);
    expect(block()).toContain("claude mcp add");
    for (const [label, marker] of [
      ["Codex", "[mcp_servers.hatchdoor]"],
      ["OpenClaw", '"streamable-http"'],
      ["Hermes", "mcp_servers:"],
      ["Another app", "Address"],
    ]) {
      fireEvent.click(screen.getByRole("button", { name: label }));
      expect(block()).toContain(marker);
      expect(block()).toContain("Bearer hdk-new");
      expect(block()).toContain("https://notes.example.com/mcp");
    }
    expect(screen.getByText(/Waiting for your agent to connect/)).toBeVisible();
    expect(
      screen.getByText(/can search and read, but not create/),
    ).toBeVisible();
  });

  it("keeps a new key on the page until its own agent uses it", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const lastAgent = { name: "Hermes", connected_at: "2026-12-01T10:00:00Z" };
    let used: string | null = null;
    let mcp = false;
    serve({
      "GET /api/settings": () => settings({ mcp, lastAgent }),
      "PATCH /api/settings": () => {
        mcp = true;
        return settings({ mcp, lastAgent });
      },
      "POST /api/v1/me/agent-keys": {
        id: "k1",
        key: "hdk-new",
        address: null,
      },
      "GET /api/v1/me": () => ({
        ...OWN_PAGE,
        agent_keys: [{ id: "k1", last_used_at: used }],
      }),
    });
    renderChecklist([healthyVault("Recipes")]);
    await connect("Codex", "123456");
    await screen.findByText("Copy this now.");
    const poll = () => {
      runEffects();
      return act(() => vi.advanceTimersByTimeAsync(5_000));
    };

    // Another agent was here before, or comes first.
    await poll();
    expect(block()).toContain("hdk-new");

    used = "2026-12-31T10:00:00Z";
    await poll();
    await waitFor(() =>
      expect(step("Connect your agent")).toHaveAttribute("data-state", "done"),
    );
  });

  it("says a wrong code at the code, and shows no key", async () => {
    serve({ "GET /api/settings": settings() });
    const usual = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) =>
      init?.method === "PATCH"
        ? json({ code: "wrong_proof", error: "That code isn't right." }, 403)
        : usual(input, init),
    );
    renderChecklist([healthyVault("Recipes")]);
    await connect("Codex", "000000");
    expect(await screen.findByText("That code isn't right.")).toBeVisible();
    expect(screen.queryByText("Copy this now.")).toBeNull();
  });

  it("offers no key while the configuration file keeps agents out", async () => {
    const off = settings();
    off.settings[0].locked = "environment";
    serve({ "GET /api/settings": off });
    renderChecklist([healthyVault("Recipes")]);
    expect(await screen.findByText(/Agents can't connect/)).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Connect an agent" }),
    ).toBeNull();
  });

  it("ticks itself when the agent connects, naming it and when", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let connected = false;
    serve({
      "GET /api/settings": () =>
        settings({
          mcp: true,
          lastAgent: connected
            ? {
                name: "Claude Code",
                connected_at: new Date(Date.now() - 120_000).toISOString(),
              }
            : null,
        }),
    });
    renderChecklist([healthyVault("Recipes")]);
    await screen.findByText(/Agents may connect to this server already/);

    connected = true;
    runEffects();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    await waitFor(() =>
      expect(step("Connect your agent")).toHaveAttribute("data-state", "done"),
    );
    expect(
      within(step("Connect your agent")).getByText("Claude Code"),
    ).toBeVisible();
    expect(
      within(step("Connect your agent")).getByText(/connected 2 minutes ago/),
    ).toBeVisible();
  });

  it("ticks the search step from a search that found something in this browser", async () => {
    serve({ "GET /api/settings": settings() });
    const props = renderChecklist([healthyVault("Recipes")]);
    fireEvent.click(screen.getByRole("button", { name: "Try a search" }));
    fireEvent.click(screen.getByRole("button", { name: "Open search" }));
    expect(props.onOpenSearch).toHaveBeenCalled();

    act(() => recordSearchResults("recipes", 12));
    expect(step("Try a search")).toHaveAttribute("data-state", "done");
    expect(
      within(step("Try a search")).getByText(/found 12 notes/),
    ).toBeVisible();
  });

  it("says so when everything is done, and closes for good", async () => {
    recordSearchResults("recipes", 3);
    serve({
      "GET /api/settings": settings({
        mcp: true,
        lastAgent: { name: "Codex", connected_at: new Date().toISOString() },
      }),
    });
    renderChecklist([healthyVault("Recipes")]);
    expect(
      await screen.findByRole("heading", { name: "You're set up" }),
    ).toBeVisible();
    expect(screen.getByText("4 of 4 done")).toBeVisible();
    fireEvent.click(
      screen.getByRole("button", { name: "Close the checklist" }),
    );
    expect(window.localStorage.getItem(DISMISSED_KEY)).toBe("1");
  });

  it("names each of its four help links after what it explains (#460)", async () => {
    serve({ "GET /api/settings": settings() });
    renderChecklist([healthyVault("Recipes")]);
    await screen.findByRole("button", { name: "Connect an agent" });

    const links = screen.getAllByRole("button", {
      name: /^How does this work\?/,
    });
    expect(links.map((link) => link.getAttribute("aria-label"))).toEqual([
      "How does this work? Adding your notes",
      "How does this work? Connecting your agent",
      "How does this work? Letting your agent change notes",
      "How does this work? Hearing about new releases",
      "How does this work? What the usage report sends",
    ]);
    for (const link of links) {
      expect(link).toHaveTextContent(/^How does this work\?$/);
    }
  });

  it("offers the update check off, and turns it on when asked", async () => {
    serve({
      "GET /api/settings": settings(),
      "PATCH /api/settings": settings({ update: true }),
    });
    renderChecklist();
    const toggle = await screen.findByRole("button", {
      name: "Tell me when there is a new version",
    });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-pressed", "true"));
    expect(calls.find((call) => call.method === "PATCH")?.body).toEqual({
      updates: { HATCHDOOR_UPDATE_CHECK_ENABLED: "true" },
      confirm: [],
    });
    expect(
      screen.getByRole("button", { name: "Send a usage report" }),
    ).toHaveAttribute("aria-pressed", "false");
  });

  it("offers the usage report off, with its sentence and Help link, and changes only that setting", async () => {
    serve({
      "GET /api/settings": settings(),
      "PATCH /api/settings": settings({ usage: true }),
    });
    renderChecklist();
    const toggle = await screen.findByRole("button", {
      name: "Send a usage report",
    });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    const row = screen
      .getByText("Optional: send a usage report")
      .closest(".first-run-update") as HTMLElement;
    expect(row).toHaveTextContent(
      "This is telemetry, and it is off unless you turn it on. Once a day, Hatchdoor sends its maintainer a short report of how this server is set up, and nothing about your notes, to decide which platforms to test and which parts of Hatchdoor people rely on.",
    );
    expect(
      within(row).getByRole("button", {
        name: "How does this work? What the usage report sends",
      }),
    ).toBeInTheDocument();

    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-pressed", "true"));
    expect(calls.find((call) => call.method === "PATCH")?.body).toEqual({
      updates: { HATCHDOOR_USAGE_REPORT_ENABLED: "true" },
      confirm: [],
    });
    expect(
      screen.getByRole("button", {
        name: "Tell me when there is a new version",
      }),
    ).toHaveAttribute("aria-pressed", "false");
  });

  it("shows the usage report locked, with the reason, when the configuration file holds it", async () => {
    serve({
      "GET /api/settings": settings({ usageLocked: "environment" }),
    });
    renderChecklist();
    const row = (
      await screen.findByText("Optional: send a usage report")
    ).closest(".first-run-update") as HTMLElement;
    expect(row).toHaveTextContent(
      "Off, set in the server's configuration file",
    );
    expect(
      screen.queryByRole("button", { name: "Send a usage report" }),
    ).not.toBeInTheDocument();
  });
});
