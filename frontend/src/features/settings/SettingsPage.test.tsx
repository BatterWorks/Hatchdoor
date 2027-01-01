import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  createMemoryRouter,
  MemoryRouter,
  RouterProvider,
  useLocation,
} from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { apiFetch } from "../../api/api";
import { CONTEXTUAL_HELP, type ContextualHelp, helpLinkName } from "../help";
import { HelpContext } from "../help/useHelp";
import { LeaveGuardProvider } from "../../app/LeaveGuard";
import { useHasUnsavedSettings } from "./unsavedSettings";
import { holdNoteDraft, saveNoteDraft } from "../../lib/writeDrafts";
import { SettingsPage } from "./SettingsPage";

function renderSettingsPage({ path = "/settings" } = {}) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <SettingsPage />
    </MemoryRouter>,
  );
}

vi.mock("../../api/api", () => ({
  apiFetch: vi.fn(),
  notifyUnauthorized: vi.fn(),
}));
const mockedApiFetch = vi.mocked(apiFetch);

const settings = [
  {
    key: "HATCHDOOR_EMBED_LAYERS",
    value: "true",
    source: "default",
    locked: null,
    class: "reindex",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_SIDEBAR_CHANGED_ON_DISK",
    value: "true",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_SIDEBAR_RECENTLY_VIEWED",
    value: "true",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_NOTE_WIDTH",
    value: "default",
    source: "default",
    locked: null,
    class: "instant",
    kind: "choice",
  },
  {
    key: "HATCHDOOR_MCP_ENABLED",
    value: "false",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_MCP_WRITE_ENABLED",
    value: "false",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_MCP_RATE_LIMITS_ENABLED",
    value: "true",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_MCP_ALLOWED_ORIGINS",
    value: "http://localhost",
    source: "default",
    locked: null,
    class: "instant",
    kind: "text",
  },
  {
    key: "HATCHDOOR_PUBLIC_URL",
    value: "",
    source: "default",
    locked: null,
    class: "instant",
    kind: "text",
  },
  {
    key: "HATCHDOOR_MAX_ATTACHMENT_BYTES",
    value: "10485760",
    source: "default",
    locked: null,
    class: "instant",
    kind: "number",
  },
  {
    key: "HATCHDOOR_MCP_MAX_BASE64_BYTES",
    value: "10485760",
    source: "default",
    locked: null,
    class: "instant",
    kind: "number",
  },
  {
    key: "HATCHDOOR_UPDATE_CHECK_ENABLED",
    value: "false",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_USAGE_REPORT_ENABLED",
    value: "false",
    source: "default",
    locked: null,
    class: "instant",
    kind: "switch",
  },
  {
    key: "HATCHDOOR_GIT_AUTHOR_NAME",
    value: "Server author",
    source: "default",
    locked: null,
    class: "instant",
    kind: "text",
  },
  {
    key: "HATCHDOOR_GIT_AUTHOR_EMAIL",
    value: "author@example.test",
    source: "default",
    locked: null,
    class: "instant",
    kind: "text",
  },
  {
    // The retired instance-wide Git switch, at its shipped default. The page
    // hides it and must not let it hide anything else (#340).
    key: "HATCHDOOR_GIT_SYNC_ENABLED",
    value: "false",
    source: "default",
    locked: null,
    class: "instant",
    kind: "mode",
  },
] as const;

const json = (body: unknown) =>
  new Response(JSON.stringify(body), {
    headers: { "content-type": "application/json" },
  });

function vault(name: string, enabled = true) {
  return {
    vault_id: enabled
      ? "00000000-0000-4000-8000-000000000001"
      : "00000000-0000-4000-8000-000000000002",
    name,
    enabled,
    source: { type: "local", path: "/notes" },
    exclude_patterns: ["drafts/"],
    credential_configured: false,
    archive_folder: "Archive/",
    activation: enabled ? "active" : "disabled",
    local_content: "read_write",
    search: "ready",
    git: "disabled",
    watcher: enabled ? "running" : "disabled",
    capabilities: {
      browse: true,
      search: true,
      mutate: true,
      pull: false,
      push: false,
      retry: false,
    },
  };
}

const INSTALL_ID = "0b1c2d3e-4f50-4a61-8b72-93a4b5c6d7e8";

/** The report as the server sends it: already indented text. */
function usageReport(enabled: boolean, lastSentAt: string | null = null) {
  const id = enabled
    ? INSTALL_ID
    : "(created when the usage report is turned on)";
  return {
    enabled,
    install_id: enabled ? INSTALL_ID : null,
    last_sent_at: enabled ? lastSentAt : null,
    report: `{\n  "type": "event",\n  "payload": {\n    "id": "${id}",\n    "data": {\n      "schema": 1\n    }\n  }\n}`,
  };
}

/** An admin's own page, as far as this one asks. */
const OWN_PAGE = {
  password: { changed_at: null },
  authenticator: { added_at: null },
  sign_in_name: "nora",
  admin: true,
  other_admins: [],
  proved_until: null,
  sign_ins: [],
  agent_keys: [],
  agents: { connect: false, change_notes: false },
  notices: [],
};

function mockPage(
  vaults = [vault("Field notes")],
  onPatch?: (updates: Record<string, string>) => void,
  lastAgent: { name: string; connected_at: string } | null = null,
  loadedUsageReport = usageReport(false),
  externalSearchModel?: { model: string; address: string; note: string },
) {
  mockedApiFetch.mockImplementation(async (input, init) => {
    const url = String(input);
    if (url === "/api/settings" && init?.method === "PATCH") {
      const { updates } = JSON.parse(String(init.body)) as {
        updates: Record<string, string>;
      };
      onPatch?.(updates);
      return json({
        settings: settings.map((item) =>
          item.key in updates ? { ...item, value: updates[item.key] } : item,
        ),
        usage_report: usageReport(
          updates.HATCHDOOR_USAGE_REPORT_ENABLED === "true",
        ),
      });
    }
    if (url === "/api/settings")
      return json({
        settings,
        last_agent: lastAgent,
        usage_report: loadedUsageReport,
        ...(externalSearchModel
          ? { external_search_model: externalSearchModel }
          : {}),
      });
    if (url === "/api/v1/vaults")
      return json({
        registry_revision: 3,
        collection_revision: 3,
        vaults,
        demo_mode: false,
      });
    if (url === "/api/v1/vaults/all/stats")
      return json({
        data: vaults
          .filter((item) => item.enabled)
          .map((item) => ({ vault_id: item.vault_id, note_count: 12 })),
      });
    if (url.includes("/recent?limit=1"))
      return json({ data: [{ mtime_ns: 0 }] });
    if (url === "/api/v1/me") return json(OWN_PAGE);
    if (url === "/api/v1/people")
      return json({
        people: ["nora", "tomas"].map((name) => ({
          id: name,
          sign_in_name: name,
          admin: name === "nora",
          you: name === "nora",
        })),
      });
    // `/api/index-status` and `/api/git-status` were retired with their
    // consoles (#183): a request to either is now an unexpected request and
    // fails this stub, which is how the page is held to never polling again.
    throw new Error(`Unexpected API request: ${url}`);
  });
}

/** The dialog with this heading, once it is drawn. It waits on the text and then
 * asks by role once: a role query over the page is slow enough on a busy machine
 * to hold up what it waits for (#679, #886). */
async function findDialog(name: string) {
  await screen.findByText(name);
  return screen.getByRole("dialog", { name });
}
const question = () => findDialog("Unsaved changes");
const questionGone = () =>
  waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
  window.localStorage.clear();
});

describe("SettingsPage", () => {
  it("opens a Vault's own settings page from the management index", async () => {
    mockPage();
    renderSettingsPage();
    // Wait on the text, then look the button up by role once (#679). A role
    // query over the whole freshly drawn page is the file's first and costs
    // over a second under load, and it holds up the Vault list request while
    // it runs, so `findByRole` gets only a few attempts.
    await screen.findByText("Field notes");
    fireEvent.click(screen.getByRole("button", { name: /Field notes/ }));

    expect(
      await screen.findByRole("heading", { name: "Field notes" }),
    ).toBeVisible();
    expect(screen.getByText("This Vault is ready to use.")).toBeVisible();
    // The last part comes from a request the page sends once it opens.
    expect(
      await screen.findByText(
        "A folder on this server · 12 notes · no indexed changes yet",
      ),
    ).toBeVisible();
    expect(screen.getByDisplayValue("Archive/")).toBeVisible();
    expect(screen.getByPlaceholderText("Server author")).toBeVisible();
    expect(screen.getByText("Where this Vault came from")).toBeVisible();
    expect(screen.getByRole("button", { name: "Pause Vault" })).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Rebuild search index" }),
    ).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Disconnect Vault" }),
    ).toBeVisible();
  });

  it("returns to a This server section from an open Vault page", async () => {
    mockPage();
    renderSettingsPage();
    await screen.findByText("Field notes");
    fireEvent.click(screen.getByRole("button", { name: /Field notes/ }));
    expect(
      await screen.findByRole("heading", { name: "Field notes" }),
    ).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: /Notes handling/ }));

    expect(
      screen.queryByRole("heading", { name: "Field notes" }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: /Notes handling/ }),
    ).toBeVisible();
  });

  it("opens People and groups first under This server, with how many there are", async () => {
    mockPage();
    renderSettingsPage();
    const row = await screen.findByRole("button", {
      name: /People and groups/,
    });
    await waitFor(() => expect(row).toHaveTextContent("01People and groups2"));
    const sections = screen.getByRole("navigation", {
      name: "Settings sections",
    });
    expect(within(sections).getAllByRole("button")[0]).toBe(row);
    fireEvent.click(row);
    expect(
      await screen.findByRole("heading", { name: "People and groups" }),
    ).toBeVisible();
    expect(row).toHaveAttribute("data-active", "true");
    expect(
      screen.getByRole("button", { name: /Notes handling/ }),
    ).toHaveAttribute("data-active", "false");
  });

  it("keeps a paused Vault in Settings and nowhere in the server section", async () => {
    mockPage([vault("Field notes"), vault("Archive", false)]);
    renderSettingsPage();

    await screen.findByText("Archive");
    const paused = screen.getByRole("button", { name: /Archive/ });
    expect(paused).toHaveAttribute("data-paused", "true");
    expect(screen.getByText("paused")).toBeVisible();
    expect(screen.getByText("This server")).toBeVisible();
    expect(
      screen.getByRole("button", { name: /Notes handling/ }),
    ).toHaveTextContent("03");
    expect(
      screen.queryByRole("button", { name: "Versioning" }),
    ).not.toBeInTheDocument();
  });

  it("renders no instance-wide Search index or Versioning console", async () => {
    mockPage();
    renderSettingsPage();

    // Every question the two consoles answered is answered per Vault now
    // (#183), so the page no longer shows them and no longer polls the three
    // routes that fed them — the stub throws on an unexpected request.
    expect(
      await screen.findByRole("heading", { name: /Notes handling/ }),
    ).toBeVisible();
    expect(screen.queryByText("Search index")).not.toBeInTheDocument();
    expect(screen.queryByText("Up to date")).not.toBeInTheDocument();
    expect(screen.queryByText("Behind your settings")).not.toBeInTheDocument();
    const requested = mockedApiFetch.mock.calls.map((call) => String(call[0]));
    expect(requested).not.toContain("/api/index-status");
    expect(requested).not.toContain("/api/git-status");
  });

  it("offers the server commit identity with Git sync at its default (#340)", async () => {
    mockPage();
    renderSettingsPage();

    // Every Vault without its own commit identity falls back to these two, so
    // they stay editable however the retired instance-wide Git switch reads.
    expect(await screen.findByLabelText("Recorded as (name)")).toHaveValue(
      "Server author",
    );
    expect(screen.getByLabelText("Recorded as (email)")).toHaveValue(
      "author@example.test",
    );
    // The footer counts the rows the page renders: all sixteen, none hidden.
    expect(screen.getByText(/15 editable here, 0 set in/)).toBeVisible();
  });

  it("offers the sidebar's two switches in their own section, after Notes handling (#684)", async () => {
    mockPage();
    renderSettingsPage();

    const index = await screen.findByRole("button", { name: /Layout/ });
    expect(index).toHaveTextContent("04");
    expect(
      screen.getByRole("button", { name: /Agent access/ }),
    ).toHaveTextContent("05");
    fireEvent.click(index);

    expect(screen.getByRole("heading", { name: /Layout/ })).toBeVisible();
    for (const label of ["Show Changed on disk", "Show Recently viewed"]) {
      expect(screen.getByRole("button", { name: label })).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    }
    expect(
      screen.queryByRole("button", {
        name: "Meaning search in demoted layers",
      }),
    ).not.toBeInTheDocument();
  });

  it("offers the note width as Default, Wide or Full under Layout, and saves the choice (#698)", async () => {
    const saved: Record<string, string>[] = [];
    mockPage(undefined, (updates) => saved.push(updates));
    renderSettingsPage();
    fireEvent.click(await screen.findByRole("button", { name: /Layout/ }));

    const group = screen.getByRole("group", { name: "Note width" });
    const option = (name: string) =>
      within(group).getByRole("button", { name });
    expect(option("Default")).toHaveAttribute("aria-pressed", "true");
    expect(option("Wide")).toHaveAttribute("aria-pressed", "false");
    expect(option("Full")).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(option("Wide"));
    expect(option("Wide")).toHaveAttribute("aria-pressed", "true");
    expect(option("Default")).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() =>
      expect(saved).toEqual([{ HATCHDOOR_NOTE_WIDTH: "wide" }]),
    );
  });

  it("offers the public address under Agent access", async () => {
    mockPage();
    renderSettingsPage();
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );

    expect(await screen.findByText("Public address")).toBeVisible();
    expect(
      screen.getByPlaceholderText("https://notes.example.com"),
    ).toBeVisible();
  });

  it("says no agent has connected yet under Agent access", async () => {
    mockPage();
    renderSettingsPage();
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );

    expect(await screen.findByTestId("last-agent")).toHaveTextContent(
      "No agent has connected yet",
    );
  });

  it("names the last agent and when it connected under Agent access", async () => {
    const twoMinutesAgo = new Date(Date.now() - 2 * 60_000).toISOString();
    mockPage([vault("Field notes")], undefined, {
      name: "Claude Code",
      connected_at: twoMinutesAgo,
    });
    renderSettingsPage();
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );

    expect(await screen.findByTestId("last-agent")).toHaveTextContent(
      "Claude Code connected 2 minutes ago",
    );
  });

  it("names an external search model under Notes handling, read-only", async () => {
    mockPage([vault("Field notes")], undefined, null, usageReport(false), {
      model: "nomic-embed-text",
      address: "http://gpu:8000/v1",
      note: "Every note and every search query is sent to this address. Hatchdoor has not tested this model's search quality.",
    });
    renderSettingsPage();

    expect(
      await screen.findByTestId("external-search-model"),
    ).toHaveTextContent(
      "Search model: nomic-embed-text at http://gpu:8000/v1, set in .env. Every note and every search query is sent to this address. Hatchdoor has not tested this model's search quality.",
    );
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );
    expect(screen.queryByTestId("external-search-model")).toBeNull();
  });

  it("shows no search model line for a built-in model", async () => {
    mockPage();
    renderSettingsPage();
    expect(
      await screen.findByRole("heading", { name: /Notes handling/ }),
    ).toBeVisible();
    expect(screen.queryByTestId("external-search-model")).toBeNull();
  });

  it("shows the last agent only under Agent access", async () => {
    mockPage();
    renderSettingsPage();
    expect(
      await screen.findByRole("heading", { name: /Notes handling/ }),
    ).toBeVisible();
    expect(screen.queryByTestId("last-agent")).toBeNull();
  });

  // The page of a deleted note holds its text as it goes away, by when this
  // one has read the list (#974).
  it("lists a draft held after it opened", async () => {
    mockPage();
    renderSettingsPage();
    await screen.findByRole("heading", { name: /Notes handling/ });
    expect(screen.queryByRole("button", { name: /Unsaved drafts/ })).toBeNull();

    act(() => {
      saveNoteDraft("v", "Plan", {
        vaultId: "v",
        relativePath: "Plan",
        content: "Typed after.",
        baseContentHash: "h",
        savedAt: 1,
      });
      holdNoteDraft("v", "Plan");
    });
    expect(
      screen.getByRole("button", { name: /Unsaved drafts/ }),
    ).toHaveTextContent("1");
  });

  it("surfaces a held draft under This server and withdraws once it is discarded", async () => {
    window.localStorage.setItem(
      "hatchdoor:heldDraft:note:orphaned",
      JSON.stringify({
        id: "note:orphaned",
        kind: "note",
        slug: "orphaned",
        content: "unsaved",
        baseContentHash: "abc",
        savedAt: Date.now(),
      }),
    );
    mockPage();
    vi.spyOn(window, "confirm").mockReturnValue(true);
    renderSettingsPage();

    const draftsNav = await screen.findByRole("button", {
      name: /Unsaved drafts/,
    });
    expect(draftsNav).toHaveTextContent("1");

    fireEvent.click(draftsNav);
    expect(
      await screen.findByRole("heading", { name: "Unsaved drafts" }),
    ).toBeVisible();
    expect(screen.getByText("orphaned")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Discard" }));

    // The section is a migration artefact: gone for good once dealt with.
    expect(
      screen.queryByRole("button", { name: /Unsaved drafts/ }),
    ).not.toBeInTheDocument();
    expect(
      window.localStorage.getItem("hatchdoor:heldDraft:note:orphaned"),
    ).toBeNull();
  });

  describe("keeps each section's unsaved edits to itself (#338)", () => {
    async function editAcrossTwoSections() {
      fireEvent.click(
        await screen.findByRole("button", { name: /Agent access/ }),
      );
      fireEvent.change(await screen.findByLabelText("Public address"), {
        target: { value: "https://notes.example.test" },
      });
      fireEvent.click(screen.getByRole("button", { name: /Uploads/ }));
      fireEvent.change(
        await screen.findByLabelText("Largest file from this app"),
        { target: { value: "20" } },
      );
    }

    it("saving one section leaves another section's edit in place", async () => {
      const sent: Record<string, string>[] = [];
      mockPage(undefined, (updates) => sent.push(updates));
      renderSettingsPage();
      await editAcrossTwoSections();

      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText("Saved");
      expect(sent).toHaveLength(1);
      expect(Object.keys(sent[0])).toEqual(["HATCHDOOR_MAX_ATTACHMENT_BYTES"]);

      fireEvent.click(screen.getByRole("button", { name: /Agent access/ }));
      expect(await screen.findByLabelText("Public address")).toHaveValue(
        "https://notes.example.test",
      );
    });

    it("discarding one section leaves another section's edit in place", async () => {
      mockPage();
      renderSettingsPage();
      await editAcrossTwoSections();

      fireEvent.click(screen.getByRole("button", { name: "Discard" }));
      expect(screen.getByLabelText("Largest file from this app")).toHaveValue(
        10,
      );

      fireEvent.click(screen.getByRole("button", { name: /Agent access/ }));
      expect(await screen.findByLabelText("Public address")).toHaveValue(
        "https://notes.example.test",
      );
    });
  });

  it("says a layered folder leaves normal search and stays in the sidebar (#527)", async () => {
    mockPage();
    renderSettingsPage();
    await screen.findByLabelText("Meaning search in demoted layers");

    expect(
      screen.getByText(
        /stay out of normal search but still show in the sidebar/,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/out of the browser/)).not.toBeInTheDocument();
  });

  it("focuses the reindex confirmation and closes it on Escape", async () => {
    mockPage();
    renderSettingsPage();
    fireEvent.click(
      await screen.findByLabelText("Meaning search in demoted layers"),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    const dialog = await findDialog("Before this is saved");
    await waitFor(() =>
      expect(
        within(dialog).getByRole("button", { name: "Cancel" }),
      ).toHaveFocus(),
    );
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(
      screen.queryByRole("dialog", { name: "Before this is saved" }),
    ).not.toBeInTheDocument();
  });
});

describe("the two switches over every agent key", () => {
  it("asks at once, with the code, and leaves Save alone", async () => {
    const sent: unknown[] = [];
    mockPage();
    const base = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) => {
      if (init?.method !== "PATCH") {
        return base(input, init);
      }
      const body = JSON.parse(String(init.body)) as { proof?: string };
      sent.push(body);
      return body.proof === "123456"
        ? base(input, init)
        : new Response(
            JSON.stringify({
              code: "wrong_proof",
              error: "That code isn't right.",
            }),
            { status: 403 },
          );
    });
    renderSettingsPage({ path: "/settings?page=agents" });
    const toggle = await screen.findByRole("button", {
      name: "Let assistants connect (MCP)",
    });
    fireEvent.click(toggle);
    const dialog = await findDialog("Let agents connect?");
    expect(sent).toEqual([]);
    const code = within(dialog).getByLabelText("The code from your phone");
    const answer = () =>
      fireEvent.click(within(dialog).getByRole("button", { name: "Let them" }));
    fireEvent.change(code, { target: { value: "000000" } });
    answer();
    expect(await screen.findByText("That code isn't right.")).toBeVisible();
    expect(toggle).toHaveAttribute("aria-pressed", "false");

    fireEvent.change(code, { target: { value: "123456" } });
    answer();
    await waitFor(() => expect(toggle).toHaveAttribute("aria-pressed", "true"));
    expect(sent.at(-1)).toEqual({
      updates: { HATCHDOOR_MCP_ENABLED: "true" },
      confirm: [],
      proof: "123456",
    });
    expect(
      screen.getByText("Agents can connect now, each with a key."),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });
});

describe("Settings page state after an action (#645)", () => {
  /** Layers extra routes over `mockPage`'s, which still answer everything
   * else. */
  function withRoutes(
    routes: Record<string, (init: RequestInit | undefined) => Response>,
  ) {
    const base = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) => {
      const key = `${init?.method ?? "GET"} ${String(input)}`;
      for (const [pattern, handler] of Object.entries(routes))
        if (key.startsWith(pattern)) return handler(init);
      return base(input, init);
    });
  }

  it("keeps a typed Vault name through Pause, says it paused, and drops the notice on another Vault", async () => {
    mockPage([vault("Field notes"), vault("Archive", false)]);
    withRoutes({
      "POST /api/v1/vaults/00000000-0000-4000-8000-000000000001/disable": () =>
        json({
          vault: { ...vault("Field notes"), enabled: false },
          registry_revision: 4,
          collection_revision: 4,
        }),
    });
    renderSettingsPage();
    fireEvent.click(await screen.findByRole("button", { name: /Field notes/ }));
    await screen.findByRole("heading", { name: "Field notes" });

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Typed but not saved" },
    });
    fireEvent.change(screen.getByLabelText("Archive folder"), {
      target: { value: "zz-archive" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Pause Vault" }));

    expect(await screen.findByRole("status")).toHaveTextContent(
      "This Vault is paused.",
    );
    expect(screen.queryByText("Saved.")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Vault name")).toHaveValue(
      "Typed but not saved",
    );
    expect(screen.getByLabelText("Archive folder")).toHaveValue("zz-archive");
    // The page took on the paused state the answer carried.
    expect(screen.getByRole("button", { name: "Resume Vault" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: /Archive/ }));
    await screen.findByRole("heading", { name: "Archive" });
    expect(screen.queryByText("This Vault is paused.")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Vault name")).toHaveValue("Archive");
  });
});

describe("Resume keeps unsaved edits (#645)", () => {
  it("keeps a typed name through Resume and says the Vault is back on", async () => {
    mockPage([vault("Archive", false)]);
    const base = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) => {
      if (
        init?.method === "POST" &&
        String(input).startsWith(
          "/api/v1/vaults/00000000-0000-4000-8000-000000000002/enable",
        )
      )
        return json({
          vault: { ...vault("Archive", false), enabled: true },
          registry_revision: 4,
          collection_revision: 4,
        });
      return base(input, init);
    });
    renderSettingsPage();
    await screen.findByText("Archive");
    fireEvent.click(screen.getByRole("button", { name: /Archive/ }));
    await screen.findByRole("heading", { name: "Archive" });

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Typed before Resume" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Resume Vault" }));

    expect(await screen.findByRole("status")).toHaveTextContent(
      "This Vault is back on.",
    );
    expect(screen.getByLabelText("Vault name")).toHaveValue(
      "Typed before Resume",
    );
    expect(screen.getByRole("button", { name: "Pause Vault" })).toBeVisible();
  });
});

describe("How does this work? links (#423)", () => {
  const openHelp = vi.fn();

  async function openSection(name: RegExp, mock: () => void = mockPage) {
    mock();
    const view = render(
      <HelpContext.Provider
        value={{ openHelp, closeHelp: () => {}, isOpen: false }}
      >
        <MemoryRouter initialEntries={["/settings"]}>
          <SettingsPage />
        </MemoryRouter>
      </HelpContext.Provider>,
    );
    fireEvent.click(await screen.findByRole("button", { name }));
    return view;
  }

  function clickLinkIn(container: Element | null, to: ContextualHelp) {
    expect(container).not.toBeNull();
    fireEvent.click(
      within(container as HTMLElement).getByRole("button", {
        name: helpLinkName(to),
      }),
    );
  }

  it.each([
    [/Notes handling/, CONTEXTUAL_HELP.notesSettings],
    [/Agent access/, CONTEXTUAL_HELP.agentSettings],
    [/Uploads/, CONTEXTUAL_HELP.uploadSettings],
    [/Updates/, CONTEXTUAL_HELP.upgrade],
    [/Usage report/, CONTEXTUAL_HELP.usageReport],
  ] as const)("links the %s section to its page", async (name, target) => {
    const { container } = await openSection(name);
    clickLinkIn(container.querySelector(".settings-sec-head"), target);
    expect(openHelp).toHaveBeenLastCalledWith(
      target.page,
      "heading" in target ? target.heading : undefined,
    );
  });

  it("keeps the write switch's link when .env pins it", async () => {
    const pinned = settings.map((item) =>
      item.key === "HATCHDOOR_MCP_WRITE_ENABLED"
        ? { ...item, source: "environment", locked: "environment" }
        : item,
    );
    mockedApiFetch.mockImplementation(async (input) => {
      const url = String(input);
      if (url === "/api/settings")
        return json({ settings: pinned, last_agent: null });
      if (url === "/api/v1/vaults")
        return json({
          registry_revision: 3,
          collection_revision: 3,
          vaults: [vault("Field notes")],
          demo_mode: false,
        });
      if (url === "/api/v1/vaults/all/stats") return json({ data: [] });
      return json({ data: [] });
    });
    render(
      <HelpContext.Provider
        value={{ openHelp, closeHelp: () => {}, isOpen: false }}
      >
        <MemoryRouter initialEntries={["/settings"]}>
          <SettingsPage />
        </MemoryRouter>
      </HelpContext.Provider>,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );
    clickLinkIn(
      screen
        .getByText("HATCHDOOR_MCP_WRITE_ENABLED")
        .closest(".settings-plaque-row"),
      CONTEXTUAL_HELP.agentWrites,
    );
    expect(openHelp).toHaveBeenLastCalledWith(
      CONTEXTUAL_HELP.agentWrites.page,
      undefined,
    );
  });

  it("offers the update check off, saying exactly what it sends (#425)", async () => {
    await openSection(/Updates/);
    const row = screen
      .getByText("Tell me about new releases")
      .closest(".settings-row");
    expect(row).toHaveTextContent(
      "Once a day, Hatchdoor sends one request to GitHub's public list of Hatchdoor releases, carrying this server's IP address and the user-agent Hatchdoor, nothing else.",
    );
    expect(
      within(row as HTMLElement).getByRole("button", {
        name: "Tell me about new releases",
      }),
    ).toHaveAttribute("aria-pressed", "false");
    clickLinkIn(row, CONTEXTUAL_HELP.updateCheck);
    expect(openHelp).toHaveBeenLastCalledWith(
      CONTEXTUAL_HELP.updateCheck.page,
      CONTEXTUAL_HELP.updateCheck.heading,
    );
  });

  it("offers the usage report off, saying what is sent and showing the exact report (#477)", async () => {
    await openSection(/Usage report/);
    const row = screen
      .getByText("Send a usage report")
      .closest(".settings-row");
    expect(row).toHaveTextContent(
      "Once a day, Hatchdoor sends the report shown below to telemetry-hatchdoor.battercloud.cc, which Hatchdoor's maintainer runs, to decide which platforms to test and which parts of Hatchdoor people rely on.",
    );
    expect(
      within(row as HTMLElement).getByRole("button", {
        name: "Send a usage report",
      }),
    ).toHaveAttribute("aria-pressed", "false");

    const report = screen.getByTestId("usage-report");
    expect(report).toHaveTextContent("The report this server would send");
    expect(report.querySelector("pre")?.textContent).toBe(
      usageReport(false).report,
    );
    expect(report).not.toHaveTextContent("Install ID");
  });

  it("shows the install ID and the report it goes with once the usage report is on (#477)", async () => {
    await openSection(/Usage report/);
    fireEvent.click(
      screen.getByRole("button", { name: "Send a usage report" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    const report = await screen.findByText("The next report");
    const block = report.closest("[data-testid='usage-report']") as HTMLElement;
    expect(block.querySelector("pre")?.textContent).toBe(
      usageReport(true).report,
    );
    expect(within(block).getByText("Install ID")).toBeInTheDocument();
    expect(within(block).getAllByText(INSTALL_ID).length).toBeGreaterThan(0);
  });

  it("says no report has been sent yet once the usage report is on (#478)", async () => {
    await openSection(/Usage report/);
    expect(screen.getByTestId("usage-report")).not.toHaveTextContent(
      "Last report",
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Send a usage report" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await screen.findByText("The next report");
    expect(screen.getByTestId("usage-report-last-sent")).toHaveTextContent(
      "Last report None sent yet",
    );
  });

  it("shows when the last usage report was sent while it is on (#478)", async () => {
    const sentAt = new Date(Date.now() - 3 * 60 * 60_000).toISOString();
    await openSection(/Usage report/, () =>
      mockPage(undefined, undefined, null, usageReport(true, sentAt)),
    );

    const line = screen.getByTestId("usage-report-last-sent");
    expect(line).toHaveTextContent("Last report 3 hours ago");
    expect(line.querySelector("time")).toHaveAttribute("datetime", sentAt);
  });

  it("shows the usage report only in its own section", async () => {
    await openSection(/Updates/);
    expect(screen.queryByTestId("usage-report")).not.toBeInTheDocument();
  });

  it("names each help link in a section after what it explains (#460)", async () => {
    await openSection(/Agent access/);
    const links = screen.getAllByRole("button", {
      name: /^How does this work\?/,
    });
    const names = links.map((link) => link.getAttribute("aria-label"));
    expect(names).toEqual(
      expect.arrayContaining([
        "How does this work? Connecting your agent",
        "How does this work? Letting your agent change notes",
      ]),
    );
    expect(new Set(names).size).toBe(names.length);
    for (const link of links) {
      expect(link).toHaveTextContent(/^How does this work\?$/);
    }
  });

  it("links the write switch to the page on letting agents change notes", async () => {
    await openSection(/Agent access/);
    const row = screen
      .getByText("Let assistants change notes")
      .closest(".settings-row");
    clickLinkIn(row, CONTEXTUAL_HELP.agentWrites);
    expect(openHelp).toHaveBeenLastCalledWith(
      CONTEXTUAL_HELP.agentWrites.page,
      undefined,
    );
  });

  describe("keeps the open page in the address (#844)", () => {
    function Address() {
      const location = useLocation();
      return <p data-testid="address">{location.search}</p>;
    }

    function renderAt(address: string) {
      return render(
        <MemoryRouter initialEntries={[address]}>
          <SettingsPage />
          <Address />
        </MemoryRouter>,
      );
    }

    it("opens the section the address names", async () => {
      mockPage();
      renderAt("/settings?page=uploads");

      expect(
        await screen.findByLabelText("Largest file from this app"),
      ).toBeInTheDocument();
      expect(screen.getByRole("button", { name: /Uploads/ })).toHaveAttribute(
        "data-active",
        "true",
      );
    });

    it("writes the section a click opens into the address", async () => {
      mockPage();
      renderAt("/settings");

      fireEvent.click(await screen.findByRole("button", { name: /Uploads/ }));
      await waitFor(() =>
        expect(screen.getByTestId("address")).toHaveTextContent(
          "?page=uploads",
        ),
      );
    });

    it("falls back to the first section for a page it does not know", async () => {
      mockPage();
      renderAt("/settings?page=nonsense");

      expect(
        await screen.findByRole("button", { name: /Notes handling/ }),
      ).toHaveAttribute("data-active", "true");
    });
  });

  describe("asks before leaving with unsaved settings (#844)", () => {
    function renderLeavable() {
      const router = createMemoryRouter(
        [
          {
            path: "/settings",
            element: (
              <LeaveGuardProvider>
                <SettingsPage />
              </LeaveGuardProvider>
            ),
          },
          { path: "/", element: <p>Home</p> },
        ],
        { initialEntries: ["/settings?page=uploads"] },
      );
      render(<RouterProvider router={router} />);
      return router;
    }

    it("saves every section's changes on Save and leave", async () => {
      const sent: Record<string, string>[] = [];
      mockPage(undefined, (updates) => sent.push(updates));
      const router = renderLeavable();
      fireEvent.change(
        await screen.findByLabelText("Largest file from this app"),
        { target: { value: "20" } },
      );

      // Another page of Settings keeps the change, so it does not ask.
      await router.navigate("/settings?page=layout");
      expect(screen.queryByRole("dialog")).toBeNull();
      // A trip out of the app would lose it, and says so (#1048).
      const { result } = renderHook(() => useHasUnsavedSettings());
      expect(result.current).toBe(true);

      void router.navigate("/");
      const dialog = await question();
      expect(dialog).toHaveTextContent(
        "One setting you changed is not saved yet.",
      );
      fireEvent.click(screen.getByRole("button", { name: "Save and leave" }));

      expect(await screen.findByText("Home")).toBeInTheDocument();
      expect(sent).toHaveLength(1);
      expect(Object.keys(sent[0])).toEqual(["HATCHDOOR_MAX_ATTACHMENT_BYTES"]);
    });

    it("leaves without sending anything on Leave without saving", async () => {
      const sent: Record<string, string>[] = [];
      mockPage(undefined, (updates) => sent.push(updates));
      const router = renderLeavable();
      fireEvent.change(
        await screen.findByLabelText("Largest file from this app"),
        { target: { value: "20" } },
      );

      void router.navigate("/");
      // On the text first, as above: the role query took most of the limit.
      await screen.findByText("Leave without saving");
      fireEvent.click(
        screen.getByRole("button", { name: "Leave without saving" }),
      );

      expect(await screen.findByText("Home")).toBeInTheDocument();
      expect(sent).toHaveLength(0);
    });
  });
});

describe("a refused Save and leave shows why (#881)", () => {
  const FIELD = "00000000-0000-4000-8000-000000000001";
  const ADDRESS_WRONG = "Enter a full address starting with https://.";
  const HIGHLIGHTED = "Nothing was saved. Check the highlighted settings.";
  const refusal =
    (fields: { key: string | null; message: string }[], error = HIGHLIGHTED) =>
    () =>
      new Response(JSON.stringify({ error, fields }), { status: 422 });
  const refusedAddress = refusal([
    { key: "HATCHDOOR_PUBLIC_URL", message: ADDRESS_WRONG },
  ]);

  /** The page, a save of the settings answered by `answer`. */
  async function open(
    page: string,
    answer: () => Response | Promise<Response>,
  ) {
    mockPage();
    const usual = mockedApiFetch.getMockImplementation()!;
    const sent: Record<string, string>[] = [];
    mockedApiFetch.mockImplementation(async (input, init) => {
      if (init?.method !== "PATCH") return usual(input, init);
      if (String(input) !== "/api/settings")
        return json({
          vault: { ...vault("Field notes"), name: "Renamed" },
          registry_revision: 4,
          collection_revision: 4,
        });
      sent.push(
        (JSON.parse(String(init.body)) as { updates: Record<string, string> })
          .updates,
      );
      return answer();
    });
    const router = createMemoryRouter(
      [
        {
          path: "/settings",
          element: (
            <LeaveGuardProvider>
              <SettingsPage />
            </LeaveGuardProvider>
          ),
        },
        { path: "/", element: <p>Home</p> },
      ],
      { initialEntries: [`/settings${page}`] },
    );
    render(<RouterProvider router={router} />);
    await screen.findByText(/editable here/);
    // The Vault list comes from a request of its own.
    await screen.findAllByText("Field notes");
    return { router, sent };
  }

  const click = (name: string | RegExp) =>
    fireEvent.click(screen.getByRole("button", { name }));
  const type = async (label: string, value: string) =>
    fireEvent.change(await screen.findByLabelText(label), {
      target: { value },
    });
  type Router = ReturnType<typeof createMemoryRouter>;
  const saveAndLeave = async (router: Router) => {
    void router.navigate("/");
    await question();
    click("Save and leave");
    await questionGone();
  };
  const at = (router: Router) =>
    `${router.state.location.pathname}${router.state.location.search}`;

  it("opens the first section with a refused setting", async () => {
    const { router } = await open(
      "?page=agents",
      refusal([
        { key: "HATCHDOOR_MAX_ATTACHMENT_BYTES", message: "Too large." },
        { key: "HATCHDOOR_PUBLIC_URL", message: ADDRESS_WRONG },
      ]),
    );
    await type("Public address", "not an address");
    click(/Uploads/);
    await type("Largest file from this app", "9000");
    click(/Layout/);
    await saveAndLeave(router);

    const reason = await screen.findByText(ADDRESS_WRONG);
    expect(reason.closest(".settings-row")).toHaveClass("has-error");
    expect(screen.getByRole("alert")).toHaveTextContent(HIGHLIGHTED);
    expect(at(router)).toBe("/settings?page=agents");
    expect(screen.getByLabelText("Public address")).toHaveValue(
      "not an address",
    );
  });

  it("keeps a section that has a refused setting itself", async () => {
    const { router } = await open(
      "?page=agents",
      refusal([
        { key: "HATCHDOOR_PUBLIC_URL", message: ADDRESS_WRONG },
        { key: "HATCHDOOR_MAX_ATTACHMENT_BYTES", message: "Too large." },
      ]),
    );
    await type("Public address", "not an address");
    click(/Uploads/);
    await type("Largest file from this app", "9000");
    await saveAndLeave(router);

    expect(await screen.findByText("Too large.")).toBeVisible();
    expect(at(router)).toBe("/settings?page=uploads");
  });

  it("shows a refusal that names no setting on the section it is on", async () => {
    const { router } = await open(
      "?page=agents",
      refusal([{ key: null, message: "Not both at once." }]),
    );
    click("Limit how fast assistants work");
    click(/Layout/);
    await saveAndLeave(router);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Not both at once.",
    );
    expect(at(router)).toBe("/settings?page=layout");
  });

  it.each([
    ["names a setting", refusedAddress, ADDRESS_WRONG],
    [
      "names no setting",
      refusal([{ key: null, message: "Not both at once." }]),
      "Not both at once.",
    ],
  ])(
    "leaves a Vault's unedited page for the section when the refusal %s",
    async (_name, answer, reason) => {
      const { router } = await open("?page=agents", answer);
      await type("Public address", "not an address");
      click(/^Field notes/);
      await screen.findByLabelText("Vault name");
      await saveAndLeave(router);

      expect(await screen.findByText(reason)).toBeVisible();
      expect(at(router)).toBe("/settings?page=agents");
    },
  );

  it("stays on a Vault's page that had unsaved fields of its own", async () => {
    const { router } = await open("?page=agents", refusedAddress);
    await type("Public address", "not an address");
    click(/^Field notes/);
    await type("Vault name", "Renamed");
    await saveAndLeave(router);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "What you changed in another section is not saved yet.",
    );
    expect(at(router)).toBe(`/settings?vault=${FIELD}`);
  });

  it.each([
    ["is refused", refusedAddress],
    ["goes through", () => json({ settings })],
  ])(
    "leaves a reader alone who went Back before the save %s",
    async (_name, reply) => {
      let answer: ((response: Response) => void) | undefined;
      const { router } = await open(
        "?page=agents",
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      await type("Public address", "not an address");
      click(/^Field notes/);
      await screen.findByLabelText("Vault name");
      click(/Layout/);
      void router.navigate("/");
      await question();
      click("Save and leave");
      await waitFor(() => expect(answer).toBeDefined());
      // Answered in the same breath, before the page has drawn the move.
      await act(async () => {
        void router.navigate(-1);
        answer!(reply());
      });
      await screen.findByLabelText("Vault name");

      // Time for a move that should not come.
      await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
      expect(at(router)).toBe(`/settings?vault=${FIELD}`);
      expect(screen.queryByRole("dialog")).toBeNull();
    },
  );

  describe("while a section's own Save runs (#973)", () => {
    /** Leaves for Home during that save. `answer` ends it. */
    async function leaveDuringSave(before?: () => unknown) {
      let answer: ((response: Response) => void) | undefined;
      const { router, sent } = await open(
        "?page=agents",
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      await type("Public address", "not an address");
      click("Save");
      await waitFor(() => expect(answer).toBeDefined());
      await before?.();
      void router.navigate("/");
      await question();
      expect(screen.getByRole("button", { name: "Saving..." })).toBeDisabled();
      return { router, sent, answer: (reply: Response) => answer!(reply) };
    }
    const openVaultPage = async () => {
      click(/^Field notes/);
      await screen.findByLabelText("Vault name");
    };

    it.each([
      ["the section", undefined],
      ["a Vault's page", openVaultPage],
    ])("leaves %s once the save goes through", async (_name, before) => {
      const { sent, answer } = await leaveDuringSave(before);
      const words: string[] = [];
      const observer = new MutationObserver(() =>
        words.push(document.querySelector("[role=dialog]")?.textContent ?? ""),
      );
      observer.observe(document.body, {
        characterData: true,
        childList: true,
        subtree: true,
      });
      answer(json({ settings }));

      expect(await screen.findByText("Home")).toBeInTheDocument();
      observer.disconnect();
      expect(words.join()).not.toMatch(/0 settings/);
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(sent).toHaveLength(1);
    });

    it.each([
      ["the section", undefined],
      ["another section", () => click(/Layout/)],
      ["a Vault's page", openVaultPage],
    ])(
      "stays and shows why when it is refused, from %s",
      async (_n, before) => {
        const { router, sent, answer } = await leaveDuringSave(before);
        answer(refusedAddress());

        expect(await screen.findByText(ADDRESS_WRONG)).toBeVisible();
        await questionGone();
        expect(at(router)).toBe("/settings?page=agents");
        expect(screen.getByLabelText("Public address")).toHaveValue(
          "not an address",
        );
        expect(sent).toHaveLength(1);
      },
    );

    it("opens the page's own confirmation once when the server wants one", async () => {
      const { router, answer } = await leaveDuringSave();
      answer(
        new Response(JSON.stringify({ confirmation_required: "reindex" }), {
          status: 409,
        }),
      );
      await findDialog("Before this is saved");
      click("Cancel");
      await questionGone();
      await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(at(router)).toBe("/settings?page=agents");
    });

    it("then asks about another section's setting", async () => {
      let answer: ((response: Response) => void) | undefined;
      const { router, sent } = await open(
        "?page=uploads",
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      await type("Largest file from this app", "20");
      click(/Agent access/);
      await type("Public address", "not an address");
      click("Save");
      await waitFor(() => expect(answer).toBeDefined());
      void router.navigate("/");
      await question();
      answer!(json({ settings }));

      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Stay" })).toBeEnabled(),
      );
      expect(screen.getByRole("dialog")).toHaveTextContent(
        "One setting you changed is not saved yet.",
      );
      expect(sent).toHaveLength(1);
      expect(at(router)).toBe("/settings?page=agents");
    });

    it("waits for a Save and leave the reader went Back from", async () => {
      let answer: ((response: Response) => void) | undefined;
      const { router, sent } = await open(
        `?vault=${FIELD}`,
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      click(/Agent access/);
      await type("Public address", "not an address");
      void router.navigate("/");
      await question();
      click("Save and leave");
      await waitFor(() => expect(answer).toBeDefined());
      await act(() => router.navigate(-1));
      await screen.findByLabelText("Vault name");
      void router.navigate("/");
      await question();
      expect(screen.getByRole("button", { name: "Saving..." })).toBeDisabled();
      answer!(json({ settings }));
      expect(await screen.findByText("Home")).toBeInTheDocument();
      expect(sent).toHaveLength(1);
    });

    it("opens the section when that save is refused, from another section", async () => {
      let answer: ((response: Response) => void) | undefined;
      const { router } = await open(
        "?page=layout",
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      click(/Agent access/);
      await type("Public address", "not an address");
      void router.navigate("/");
      await question();
      click("Save and leave");
      await waitFor(() => expect(answer).toBeDefined());
      await act(() => router.navigate(-1));
      expect(at(router)).toBe("/settings?page=layout");
      void router.navigate("/");
      await question();
      answer!(refusedAddress());
      expect(await screen.findByText(ADDRESS_WRONG)).toBeVisible();
      await questionGone();
      expect(at(router)).toBe("/settings?page=agents");
    });

    it("takes no typing meanwhile, which that save would drop", async () => {
      let answer: ((response: Response) => void) | undefined;
      await open(
        "?page=agents",
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      await type("Public address", "not an address");
      const rows = screen
        .getByLabelText("Public address")
        .closest(".settings-rows");
      expect(rows).not.toHaveAttribute("inert");
      click("Save");
      await waitFor(() => expect(answer).toBeDefined());
      expect(rows).toHaveAttribute("inert");
      answer!(refusedAddress());
      await waitFor(() => expect(rows).not.toHaveAttribute("inert"));
    });
  });

  it("keeps Tab over the page's own confirmation, and gives it back on Stay (#973)", async () => {
    const { router } = await open("?page=notes", refusedAddress);
    click("Meaning search in demoted layers");
    click("Save");
    await findDialog("Before this is saved");
    const cancel = screen.getByRole("button", { name: "Cancel" });
    await waitFor(() => expect(cancel).toHaveFocus());
    void router.navigate("/");
    await question();
    const tab = (shiftKey = false) =>
      fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey });
    const stay = screen.getByRole("button", { name: "Stay" });
    // React moves the focus a moment after it has drawn the question.
    await waitFor(() => expect(stay).toHaveFocus());
    tab();
    const first = screen.getByRole("button", { name: "Save and leave" });
    expect(first).toHaveFocus();
    tab();
    // Between two buttons the browser moves the focus itself.
    expect(first).toHaveFocus();
    tab(true);
    expect(stay).toHaveFocus();

    click("Stay");
    await questionGone();
    await waitFor(() => expect(cancel).toHaveFocus());
    expect(at(router)).toBe("/settings?page=notes");
  });

  describe("after the page's own confirmation", () => {
    const openConfirmed = async (
      answer: () => Response | Promise<Response>,
    ) => {
      const page = await open("?page=agents", answer);
      await type("Public address", "not an address");
      click(/Notes handling/);
      click("Meaning search in demoted layers");
      click(/Layout/);
      const row = screen.getByRole("button", { name: /Layout/ });
      row.focus();
      await saveAndLeave(page.router);
      await findDialog("Before this is saved");
      return { ...page, row };
    };

    it("opens the section once Go ahead is refused", async () => {
      const { router, sent } = await openConfirmed(refusedAddress);
      expect(at(router)).toBe("/settings?page=layout");
      click("Go ahead");

      expect(await screen.findByText(ADDRESS_WRONG)).toBeVisible();
      expect(at(router)).toBe("/settings?page=agents");
      expect(sent).toHaveLength(1);
    });

    it("gives the focus back on Cancel", async () => {
      const { row } = await openConfirmed(refusedAddress);
      click("Cancel");
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(row).toHaveFocus();
    });

    it("does not pull back a reader who has gone elsewhere", async () => {
      let answer: ((response: Response) => void) | undefined;
      const { router } = await openConfirmed(
        () => new Promise<Response>((resolve) => (answer = resolve)),
      );
      click("Go ahead");
      await waitFor(() => expect(answer).toBeDefined());
      click(/Updates/);
      await waitFor(() => expect(at(router)).toBe("/settings?page=updates"));
      answer!(refusedAddress());

      expect(await screen.findByRole("alert")).toHaveTextContent(HIGHLIGHTED);
      expect(at(router)).toBe("/settings?page=updates");
    });
  });
});

describe("asks before a Vault's page is left with unsaved fields (#854)", () => {
  const FIELD = "00000000-0000-4000-8000-000000000001";
  const ARCHIVE = "00000000-0000-4000-8000-000000000002";
  const FIELD_PAGE = `?vault=${FIELD}`;

  /** The page on the Field notes Vault, its requests answered by `answers`
   * (keyed "METHOD path-start") and everything else as usual. */
  async function openVault(
    answers: Record<string, () => Response | Promise<Response>> = {},
    onPatch?: (updates: Record<string, string>) => void,
  ) {
    mockPage([vault("Field notes"), vault("Archive", false)], onPatch);
    const usual = mockedApiFetch.getMockImplementation()!;
    const sent: { call: string; body: Record<string, unknown> | null }[] = [];
    mockedApiFetch.mockImplementation(async (input, init) => {
      const call = `${init?.method ?? "GET"} ${String(input)}`;
      const match = Object.keys(answers).find((key) => call.startsWith(key));
      if (!match) return usual(input, init);
      sent.push({
        call,
        body: init?.body
          ? (JSON.parse(String(init.body)) as Record<string, unknown>)
          : null,
      });
      return answers[match]();
    });
    const router = createMemoryRouter(
      [
        {
          path: "/settings",
          element: (
            <LeaveGuardProvider>
              <SettingsPage />
            </LeaveGuardProvider>
          ),
        },
        { path: "/", element: <p>Home</p> },
      ],
      { initialEntries: ["/", `/settings${FIELD_PAGE}`], initialIndex: 1 },
    );
    render(<RouterProvider router={router} />);
    await screen.findByLabelText("Vault name");
    return { router, sent };
  }

  const rename = (value = "Renamed") =>
    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value },
    });
  const click = (name: string | RegExp) =>
    fireEvent.click(screen.getByRole("button", { name }));

  /** Confirms the save and waits until it runs and the router knows of it. The
   * router is told in an effect, and `act` ends once React has run those. */
  const goAhead = (running: () => Promise<void>) =>
    act(async () => {
      click("Go ahead");
      await running();
    });

  const saved = (changes: Record<string, unknown>, revision = 4) =>
    json({
      vault: { ...vault("Field notes"), ...changes },
      registry_revision: revision,
      collection_revision: revision,
    });
  const refused = () =>
    new Response(JSON.stringify({ message: "That name is taken." }), {
      status: 409,
      headers: { "content-type": "application/json" },
    });

  type Router = ReturnType<typeof createMemoryRouter>;
  it.each([
    ["another page of the app", (router: Router) => router.navigate("/"), "/"],
    ["the browser's Back", (router: Router) => router.navigate(-1), "/"],
    ["another section", () => click(/Uploads/), "/settings?page=uploads"],
    [
      "another Vault's page",
      () => click(/^Archive/),
      `/settings?vault=${ARCHIVE}`,
    ],
  ])("on the way to %s, for each answer", async (_name, leave, destination) => {
    const { router, sent } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: () => saved({ name: "Renamed" }),
    });
    const at = () =>
      `${router.state.location.pathname}${router.state.location.search}`;

    // Nothing edited: nothing asked. Then back again.
    void leave(router);
    await waitFor(() => expect(at()).toBe(destination));
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(() => router.navigate(`/settings${FIELD_PAGE}`));
    await screen.findByRole("heading", { name: "Field notes" });
    // `Back` leads home from here only if this entry sits on top of it.
    await act(() => router.navigate("/"));
    await act(() => router.navigate(`/settings${FIELD_PAGE}`));
    await screen.findByLabelText("Vault name");

    rename();
    void leave(router);
    expect(await question()).toHaveTextContent(
      "Your changes to Field notes are not saved yet.",
    );
    click("Stay");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(at()).toBe(`/settings${FIELD_PAGE}`);
    expect(screen.getByLabelText("Vault name")).toHaveValue("Renamed");

    void leave(router);
    await question();
    click("Leave without saving");
    await waitFor(() => expect(at()).toBe(destination));
    expect(sent).toHaveLength(0);

    await act(() => router.navigate("/"));
    await act(() => router.navigate(`/settings${FIELD_PAGE}`));
    expect(await screen.findByLabelText("Vault name")).toHaveValue(
      "Field notes",
    );
    rename();
    void leave(router);
    await question();
    click("Save and leave");
    await waitFor(() => expect(at()).toBe(destination));
    expect(sent).toHaveLength(1);
    expect(sent[0].body?.name).toBe("Renamed");
  });

  it("asks nothing about the same Vault's own row, or after a save", async () => {
    const { router } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: () => saved({ name: "Renamed" }),
    });
    rename();
    click(/^Field notes/);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByLabelText("Vault name")).toHaveValue("Renamed");

    click("Save Vault");
    await screen.findByText("Saved.");
    void router.navigate("/");
    expect(await screen.findByText("Home")).toBeInTheDocument();
  });

  it("stays with the reason and the fields when the save is refused", async () => {
    const { router } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: refused,
    });
    rename("Taken");
    click(/Uploads/);
    await question();
    click("Save and leave");

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "That name is taken.",
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.search).toBe(FIELD_PAGE);
    expect(screen.getByLabelText("Vault name")).toHaveValue("Taken");
  });

  it("shows the save's own confirmation first: Cancel stays, Go ahead leaves", async () => {
    const gitSource = {
      type: "existing_git",
      repository_path: "/notes",
      mode: "local_history",
      poll_interval_secs: 86_400,
    };
    const { router, sent } = await openVault({
      [`POST /api/v1/vaults/${FIELD}/disable`]: () =>
        saved({ enabled: false }, 4),
      [`PATCH /api/v1/vaults/${FIELD}`]: () =>
        saved({ enabled: false, source: gitSource }, 5),
      [`POST /api/v1/vaults/${FIELD}/enable`]: () =>
        saved({ source: gitSource }, 6),
    });
    click("Local history");
    click(/Uploads/);
    await question();
    click("Save and leave");

    // One question at a time.
    await findDialog("Before this is saved");
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    click("Cancel");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.search).toBe(FIELD_PAGE);
    expect(sent).toHaveLength(0);
    expect(
      screen.getByRole("button", { name: "Local history" }),
    ).toHaveAttribute("aria-pressed", "true");

    click(/Uploads/);
    await question();
    click("Save and leave");
    await findDialog("Before this is saved");
    click("Go ahead");
    await waitFor(() =>
      expect(router.state.location.search).toBe("?page=uploads"),
    );
    expect(sent.map((item) => item.call.split(" ")[0])).toEqual([
      "POST",
      "PATCH",
      "POST",
    ]);
  });

  it("covers another section's unsaved setting on the way out of Settings only", async () => {
    const patched: Record<string, string>[] = [];
    const { router, sent } = await openVault(
      { [`PATCH /api/v1/vaults/${FIELD}`]: () => saved({ name: "Renamed" }) },
      (updates) => patched.push(updates),
    );
    click(/Uploads/);
    fireEvent.change(
      await screen.findByLabelText("Largest file from this app"),
      { target: { value: "20" } },
    );
    click(/^Field notes/);
    await screen.findByLabelText("Vault name");
    rename();

    click(/Layout/);
    expect(await question()).toHaveTextContent(
      "Your changes to Field notes are not saved yet.",
    );
    click("Stay");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    void router.navigate("/");
    expect(await question()).toHaveTextContent(
      "Your changes to Field notes and one other setting are not saved yet.",
    );
    click("Save and leave");
    expect(await screen.findByText("Home")).toBeInTheDocument();
    expect(sent).toHaveLength(1);
    expect(patched).toHaveLength(1);
  });

  it("asks for another section's setting from an unedited Vault page", async () => {
    const { router } = await openVault();
    click(/Uploads/);
    fireEvent.change(
      await screen.findByLabelText("Largest file from this app"),
      { target: { value: "20" } },
    );
    click(/^Field notes/);
    await screen.findByLabelText("Vault name");

    void router.navigate("/");
    expect(await question()).toHaveTextContent(
      "One setting you changed is not saved yet.",
    );
  });

  it("stays with the reason when a save already running is refused", async () => {
    let answer: ((response: Response) => void) | undefined;
    const { router } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: () =>
        new Promise<Response>((resolve) => (answer = resolve)),
    });
    rename("Taken");
    click("Save Vault");
    await waitFor(() => expect(answer).toBeDefined());
    void router.navigate("/");
    await question();
    answer!(refused());

    expect(await screen.findByText("That name is taken.")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.search).toBe(FIELD_PAGE);
    expect(screen.getByLabelText("Vault name")).toHaveValue("Taken");
  });

  it("says that another section's setting was not saved", async () => {
    const { router } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: () => saved({ name: "Renamed" }),
      "PATCH /api/settings": () =>
        new Response(JSON.stringify({ error: "Nothing was saved." }), {
          status: 422,
        }),
    });
    click(/Uploads/);
    fireEvent.change(
      await screen.findByLabelText("Largest file from this app"),
      { target: { value: "-5" } },
    );
    click(/^Field notes/);
    await screen.findByLabelText("Vault name");
    rename();
    void router.navigate("/");
    await question();
    click("Save and leave");

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "What you changed in another section is not saved yet.",
    );
    expect(router.state.location.search).toBe(FIELD_PAGE);
  });

  it("asks nothing after a disconnect made on the page", async () => {
    const { router } = await openVault({
      [`DELETE /api/v1/vaults/${FIELD}`]: () =>
        json({ registry_revision: 4, collection_revision: 4 }),
    });
    rename();
    click("Disconnect Vault");
    await waitFor(() => expect(router.state.location.search).toBe(""));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("goes along with a save already running, without a question", async () => {
    let answer: ((response: Response) => void) | undefined;
    const { router, sent } = await openVault({
      [`PATCH /api/v1/vaults/${FIELD}`]: () =>
        new Promise<Response>((resolve) => (answer = resolve)),
    });
    rename();
    click("Save Vault");
    await waitFor(() => expect(answer).toBeDefined());
    void router.navigate("/");
    expect(await question()).toHaveTextContent(
      "Your changes to Field notes are still being saved.",
    );
    // Nothing to answer: "Leave without saving" could not take it back.
    for (const name of ["Saving...", "Leave without saving", "Stay"])
      expect(screen.getByRole("button", { name })).toBeDisabled();
    answer!(saved({ name: "Renamed" }));
    expect(await screen.findByText("Home")).toBeInTheDocument();
    expect(sent).toHaveLength(1);
  });

  it.each([
    ["is refused", refused, "That name is taken."],
    ["goes through", () => saved({ name: "Renamed" }), "Home"],
  ])(
    "saves once when a save already running %s as the question opens (#886)",
    async (_name, reply, outcome) => {
      let answer: ((response: Response) => void) | undefined;
      const { router, sent } = await openVault({
        [`PATCH /api/v1/vaults/${FIELD}`]: () =>
          new Promise<Response>((resolve) => (answer = resolve)),
      });
      rename();
      click("Save Vault");
      await waitFor(() => expect(answer).toBeDefined());
      // An observer hears of the drawn question before React runs the effects
      // that follow it, which is the instant this is about.
      const observer = new MutationObserver(() => {
        if (!document.querySelector("[role=dialog]")) return;
        observer.disconnect();
        answer!(reply());
      });
      observer.observe(document.body, { childList: true, subtree: true });
      void router.navigate("/");

      expect(await screen.findByText(outcome)).toBeVisible();
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(sent).toHaveLength(1);
    },
  );

  it("stays when a save that ends as the reader leaves could not turn the Vault back on (#886)", async () => {
    const gitSource = {
      type: "existing_git",
      repository_path: "/notes",
      mode: "local_history",
      poll_interval_secs: 86_400,
    };
    let answer: ((response: Response) => void) | undefined;
    const { router } = await openVault({
      [`POST /api/v1/vaults/${FIELD}/disable`]: () =>
        saved({ enabled: false }, 4),
      [`PATCH /api/v1/vaults/${FIELD}`]: () =>
        saved({ enabled: false, source: gitSource }, 5),
      [`POST /api/v1/vaults/${FIELD}/enable`]: () =>
        new Promise<Response>((resolve) => (answer = resolve)),
    });
    click("Local history");
    click("Save Vault");
    await screen.findByText("Before this is saved");
    await goAhead(() => waitFor(() => expect(answer).toBeDefined()));
    // Held while the save runs, and first drawn once it has ended.
    await act(async () => {
      void router.navigate("/");
      answer!(new Response("{}", { status: 500 }));
      await new Promise((resolve) => setTimeout(resolve, 50));
    });

    expect(
      screen.getByText(/Hatchdoor could not turn it back on/),
    ).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.search).toBe(FIELD_PAGE);
  });

  describe("with another section's setting unsaved, while the Vault's save runs (#973)", () => {
    const gitSource = {
      type: "existing_git",
      repository_path: "/notes",
      mode: "local_history",
      poll_interval_secs: 86_400,
    };

    async function openBoth(
      path: string,
      answers: Record<string, () => Response> = {},
    ) {
      let answer: ((response: Response) => void) | undefined;
      const patched: Record<string, string>[] = [];
      const { router, sent } = await openVault(
        {
          ...answers,
          [path]: () => new Promise<Response>((resolve) => (answer = resolve)),
        },
        (updates) => patched.push(updates),
      );
      click(/Uploads/);
      fireEvent.change(
        await screen.findByLabelText("Largest file from this app"),
        { target: { value: "20" } },
      );
      click(/^Field notes/);
      await screen.findByLabelText("Vault name");
      const running = () => waitFor(() => expect(answer).toBeDefined());
      return {
        router,
        sent,
        patched,
        running,
        answer: (reply: Response) => answer!(reply),
      };
    }

    it.each(["Leave without saving", "Stay", "Save and leave"])(
      "sends that setting only on Save and leave: %s",
      async (choice) => {
        const page = await openBoth(`PATCH /api/v1/vaults/${FIELD}`);
        rename();
        click("Save Vault");
        await page.running();
        void page.router.navigate("/");
        await question();
        page.answer(saved({ name: "Renamed" }));
        await waitFor(() =>
          expect(screen.getByRole("button", { name: "Stay" })).toBeEnabled(),
        );
        expect(screen.getByRole("dialog")).toHaveTextContent(
          "One setting you changed is not saved yet.",
        );
        expect(page.patched).toHaveLength(0);

        click(choice);
        if (choice === "Stay") {
          await questionGone();
          expect(page.router.state.location.search).toBe(FIELD_PAGE);
          expect(
            screen.getByRole("button", { name: /Uploads/ }),
          ).toContainElement(screen.getByLabelText("unsaved"));
        } else expect(await screen.findByText("Home")).toBeInTheDocument();
        expect(page.patched).toHaveLength(choice === "Save and leave" ? 1 : 0);
        expect(page.sent).toHaveLength(1);
      },
    );

    it("goes to another section with no question once the save goes through", async () => {
      const page = await openBoth(`PATCH /api/v1/vaults/${FIELD}`);
      rename();
      click("Save Vault");
      await page.running();
      click(/Layout/);
      await question();
      page.answer(saved({ name: "Renamed" }));
      await waitFor(() =>
        expect(page.router.state.location.search).toBe("?page=layout"),
      );
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(page.patched).toHaveLength(0);
    });

    it("stays with the reason when the Vault could not be turned back on", async () => {
      const page = await openBoth(`POST /api/v1/vaults/${FIELD}/enable`, {
        [`POST /api/v1/vaults/${FIELD}/disable`]: () =>
          saved({ enabled: false }, 4),
        [`PATCH /api/v1/vaults/${FIELD}`]: () =>
          saved({ enabled: false, source: gitSource }, 5),
      });
      click("Local history");
      click("Save Vault");
      await screen.findByText("Before this is saved");
      await goAhead(page.running);
      await act(async () => {
        void page.router.navigate("/");
        page.answer(new Response("{}", { status: 500 }));
        await new Promise((resolve) => setTimeout(resolve, 50));
      });

      expect(
        screen.getByText(/Hatchdoor could not turn it back on/),
      ).toBeVisible();
      await questionGone();
      expect(page.router.state.location.search).toBe(FIELD_PAGE);
      expect(page.patched).toHaveLength(0);
    });
  });

  it("keeps the fields when Try again reads the settings anew", async () => {
    let away = true;
    mockPage([vault("Field notes")]);
    const usual = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) => {
      if (String(input) === "/api/settings" && away)
        throw new TypeError("Failed to fetch");
      return usual(input, init);
    });
    renderSettingsPage({ path: `/settings${FIELD_PAGE}` });
    await screen.findByLabelText("Vault name");
    rename();
    away = false;
    click("Try again");
    await screen.findByText(/editable here/);
    expect(screen.getByLabelText("Vault name")).toHaveValue("Renamed");
  });
});

it("still says what a change did when the settings take their time (#1047)", async () => {
  mockPage();
  const usual = mockedApiFetch.getMockImplementation()!;
  let answerNow = () => {};
  mockedApiFetch.mockImplementation(async (input, init) => {
    if (String(input) === "/api/settings") {
      await new Promise<void>((resolve) => (answerNow = resolve));
    }
    return usual(input, init);
  });
  render(
    <MemoryRouter
      initialEntries={[
        {
          pathname: "/settings",
          search: "?page=you&open=sign-in",
          state: { left: "Pocket ID is connected." },
        },
      ]}
    >
      <SettingsPage />
    </MemoryRouter>,
  );
  expect(screen.getByText("Loading settings…")).toBeVisible();
  await act(async () => answerNow());
  expect(await screen.findByText("Pocket ID is connected.")).toBeVisible();
});

describe("Settings that did not load (#845)", () => {
  const AWAY =
    "These settings could not be loaded because the server can't be reached.";

  /** The page over `readSettings`, everything else answering as usual. */
  function mockSettingsRead(readSettings: () => Response) {
    mockPage();
    const usual = mockedApiFetch.getMockImplementation()!;
    mockedApiFetch.mockImplementation(async (input, init) =>
      String(input) === "/api/settings" ? readSettings() : usual(input, init),
    );
  }

  it("says why, with no counts and no .env sentence, and loads on Try again", async () => {
    let away = true;
    mockSettingsRead(() => {
      if (away) throw new TypeError("Failed to fetch");
      return json({ settings, last_agent: null });
    });
    const { container } = renderSettingsPage();

    expect(await screen.findAllByText(AWAY)).toHaveLength(1);
    expect(container.textContent).not.toMatch(/\d+\/\d+/);
    expect(container.textContent).not.toContain(".env");
    expect(container.textContent).not.toContain("editable here");

    away = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/editable here/)).toBeVisible();
    expect(screen.queryByText(AWAY)).not.toBeInTheDocument();
  });

  it("says why beside a Vault's own page, and loads on Try again", async () => {
    let away = true;
    mockSettingsRead(() => {
      if (away) throw new TypeError("Failed to fetch");
      return json({ settings, last_agent: null });
    });
    renderSettingsPage({ path: "/settings?vault=some-vault" });

    expect(await screen.findAllByText(AWAY)).toHaveLength(1);
    away = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/editable here/)).toBeVisible();
    expect(screen.queryByText(AWAY)).not.toBeInTheDocument();
  });

  it("says once that the server is away when the Vault list failed too", async () => {
    mockedApiFetch.mockRejectedValue(new TypeError("Failed to fetch"));
    renderSettingsPage();

    expect(await screen.findAllByText(AWAY)).toHaveLength(1);
    expect(
      screen.queryByText(/Could not reach the Hatchdoor server/),
    ).not.toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Try again" })).toHaveLength(
      1,
    );
  });

  it("brings the reason into view on a phone, where the index stacks above it", async () => {
    const scrollIntoView = vi.fn();
    // Where the page is drawn says it, not the window's width (#1095).
    const drawn = vi
      .spyOn(Element.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: Element) {
        return new DOMRect(0, this.matches(".settings-main") ? 932 : 0, 0, 900);
      });
    const requestFrame = vi.fn((run: () => void) => {
      run();
      return 0;
    });
    vi.stubGlobal("requestAnimationFrame", requestFrame);
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scrollIntoView;
    try {
      mockSettingsRead(() => {
        throw new TypeError("Failed to fetch");
      });
      renderSettingsPage();
      // The page scrolls just after it draws the reason, so wait for the
      // scroll: on a busy machine the reason alone can come first (#876).
      await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
      // The first of the page's two scrolls, not the late one alone.
      expect(requestFrame).toHaveBeenCalled();
      expect(scrollIntoView.mock.contexts[0]).toContainElement(
        screen.getByText(AWAY),
      );
    } finally {
      Element.prototype.scrollIntoView = original;
      drawn.mockRestore();
      vi.unstubAllGlobals();
    }
  });

  it("does not say that no agent has connected when it could not ask", async () => {
    mockSettingsRead(() => {
      throw new TypeError("Failed to fetch");
    });
    renderSettingsPage();
    fireEvent.click(
      await screen.findByRole("button", { name: /Agent access/ }),
    );

    expect(screen.getByText(AWAY)).toBeVisible();
    expect(
      screen.queryByText("No agent has connected yet"),
    ).not.toBeInTheDocument();
  });

  it("does not call a Vault's commit identity unset when it could not ask", async () => {
    mockSettingsRead(() => {
      throw new TypeError("Failed to fetch");
    });
    renderSettingsPage();
    fireEvent.click(await screen.findByRole("button", { name: /Field notes/ }));

    const label = await screen.findByText("Commit identity");
    expect(label.nextElementSibling).toHaveTextContent(/^–$/);
  });

  it("does not blame the connection for a refusal", async () => {
    mockSettingsRead(() => new Response("nope", { status: 500 }));
    renderSettingsPage();

    expect(
      await screen.findByText("Settings could not be loaded."),
    ).toBeVisible();
    expect(screen.queryByText(AWAY)).not.toBeInTheDocument();
  });

  it("still says so when every setting really is set in .env", async () => {
    mockSettingsRead(() =>
      json({
        settings: settings.map((item) => ({
          ...item,
          source: "environment",
          locked: "environment",
        })),
        last_agent: null,
      }),
    );
    const { container } = renderSettingsPage();

    await screen.findByText(/Nothing on this page can be changed from here/);
    expect(container.querySelector(".settings-index-foot")).toHaveTextContent(
      "Every setting is set in .env. Nothing on this page can be changed from here.",
    );
  });
});
