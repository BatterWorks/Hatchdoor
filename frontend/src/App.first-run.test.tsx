import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App as RootApp } from "./App";
import { RECENT_NOTES_KEY } from "./app/constants";
import { resetFirstRunForTests } from "./features/first-run/firstRun";
import { browsableVault, pausedVault } from "./test/fixtures/vaults";
import type { VaultSummary } from "./types";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function emptyEnvelope(): Response {
  return jsonResponse({
    scope: "all",
    collection_revision: 0,
    partial: false,
    participants: [],
    data: [],
  });
}

function mockServer({
  freshInstall,
  demoMode = false,
  isAdmin = true,
  vaults = [],
  unreadable = [],
}: {
  freshInstall: boolean;
  demoMode?: boolean;
  /** Asked at each request, for somebody whose role changes. */
  isAdmin?: boolean | (() => boolean);
  vaults?: VaultSummary[];
  unreadable?: VaultSummary[];
}) {
  const adminNow = () => (typeof isAdmin === "function" ? isAdmin() : isAdmin);
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse({
          registry_revision: 0,
          collection_revision: 0,
          vaults,
          ...(adminNow() && !demoMode ? { unreadable_vaults: unreadable } : {}),
          demo_mode: demoMode,
        });
      }
      if (url.endsWith("/api/v1/whats-new")) {
        return jsonResponse({
          version: "2.8.0",
          previous_version: freshInstall ? null : "2.7.0",
          fresh_install: freshInstall,
          releases: [],
        });
      }
      if (url.endsWith("/api/v1/session")) {
        return jsonResponse({
          state: "signed_in",
          person: { id: "id-nora", sign_in_name: "nora", admin: adminNow() },
        });
      }
      if (url.endsWith("/api/settings")) {
        return jsonResponse({ settings: [], last_agent: null });
      }
      if (url.includes("/tree") || url.includes("/recent")) {
        return emptyEnvelope();
      }
      if (url.includes("/docs/")) {
        return new Response("# Hatchdoor documentation", { status: 200 });
      }
      return jsonResponse({}, 404);
    });
}

function renderApp() {
  return render(
    <MemoryRouter initialEntries={["/"]}>
      <RootApp />
    </MemoryRouter>,
  );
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
  window.localStorage.clear();
  resetFirstRunForTests();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("the first-run checklist in the app (#419)", () => {
  it("opens a fresh install on the checklist instead of No Vaults Yet, and keeps its Help link", async () => {
    mockServer({ freshInstall: true });
    renderApp();

    expect(
      await screen.findByRole("heading", { name: "Set up Hatchdoor" }),
    ).toBeVisible();
    expect(screen.queryByText("No Vaults Yet")).not.toBeInTheDocument();
    // The update-check block arrives with the settings response and brings a
    // second help link, so wait for it before picking out the intro's.
    await screen.findByText("Optional: tell me when there is a new version");
    expect(introHelpLink()).toBeVisible();
  });

  it("leaves someone who is no admin without it, and with a Vault of their own to add", async () => {
    mockServer({ freshInstall: true, isAdmin: false });
    renderApp();

    expect(
      await screen.findByText(
        "No Vault is shared with you yet. Add one of your own, or ask whoever added you to this server to share one.",
      ),
    ).toBeVisible();
    expect(
      screen.queryByRole("heading", { name: "Set up Hatchdoor" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Add a Vault" })).toBeVisible();
    // The server refuses them its settings, so nothing asks for those once it
    // is known who they are, also when the tab comes back into view.
    vi.mocked(globalThis.fetch).mockClear();
    fireEvent(document, new Event("visibilitychange"));
    expect(
      vi
        .mocked(globalThis.fetch)
        .mock.calls.filter(([url]) => String(url).endsWith("/api/settings")),
    ).toEqual([]);
  });

  it("follows an admin role that somebody else takes away", async () => {
    let isAdmin = true;
    mockServer({ freshInstall: false, isAdmin: () => isAdmin });
    renderApp();
    const forAnAdmin = /^Add a Vault to start browsing/;
    expect(await screen.findByText(forAnAdmin)).toBeVisible();

    isAdmin = false;
    fireEvent(window, new Event("online"));
    expect(
      await screen.findByText(/^No Vault is shared with you yet/),
    ).toBeVisible();
    expect(screen.queryByText(forAnAdmin)).toBeNull();

    isAdmin = true;
    fireEvent(window, new Event("online"));
    expect(await screen.findByText(forAnAdmin)).toBeVisible();
  });

  it("lists no note of a Vault that is no longer theirs", async () => {
    window.localStorage.setItem(
      RECENT_NOTES_KEY,
      JSON.stringify([
        {
          vaultId: "gone",
          slug: "diary",
          title: "Diary",
          relativePath: "Diary",
          viewedAt: 1,
        },
      ]),
    );
    mockServer({ freshInstall: false, isAdmin: false });
    renderApp();
    await screen.findByText(/^No Vault is shared with you yet/);
    expect(screen.queryByText("Diary")).toBeNull();
  });

  it("tells someone whose only Vault is paused where to look", async () => {
    const paused = pausedVault();
    mockServer({ freshInstall: false, isAdmin: false, vaults: [paused] });
    renderApp();
    expect(
      await screen.findByText(
        "The Vaults you can open are paused. Settings shows which ones, and whose they are.",
      ),
    ).toBeVisible();
  });

  it("tells an admin about the Vaults they manage and cannot read", async () => {
    const others = [browsableVault()];
    mockServer({ freshInstall: false, unreadable: others });
    renderApp();
    expect(
      await screen.findByText(
        "None of the Vaults on this server is shared with you. Settings lists them, and lets you give yourself access.",
      ),
    ).toBeVisible();
  });

  it("still shows after a restart, until it is closed", async () => {
    mockServer({ freshInstall: true });
    const first = renderApp();
    await screen.findByRole("heading", { name: "Set up Hatchdoor" });
    first.unmount();
    resetFirstRunForTests();

    renderApp();
    await screen.findByRole("heading", { name: "Set up Hatchdoor" });
    fireEvent.click(
      screen.getByRole("button", { name: "Close the checklist" }),
    );
    expect(await screen.findByText("No Vaults Yet")).toBeVisible();
    cleanup();
    resetFirstRunForTests();

    renderApp();
    expect(await screen.findByText("No Vaults Yet")).toBeVisible();
    expect(
      screen.queryByRole("heading", { name: "Set up Hatchdoor" }),
    ).not.toBeInTheDocument();
  });

  it("never shows on its own to an upgraded install", async () => {
    const fetchMock = mockServer({ freshInstall: false });
    renderApp();
    expect(await screen.findByText("No Vaults Yet")).toBeVisible();
    await waitFor(() =>
      expect(fetchMock).toHaveBeenCalledWith(
        "/api/v1/whats-new",
        expect.anything(),
      ),
    );
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(
      screen.queryByRole("heading", { name: "Set up Hatchdoor" }),
    ).not.toBeInTheDocument();
  });

  it("never shows in demo mode", async () => {
    mockServer({ freshInstall: true, demoMode: true });
    renderApp();
    expect(
      await screen.findByText("There are no Vaults here right now."),
    ).toBeVisible();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(
      screen.queryByRole("heading", { name: "Set up Hatchdoor" }),
    ).not.toBeInTheDocument();
  });

  it("reopens from Help after it was closed", async () => {
    window.localStorage.setItem("hatchdoor_first_run_dismissed", "1");
    resetFirstRunForTests();
    mockServer({ freshInstall: true });
    renderApp();
    expect(await screen.findByText("No Vaults Yet")).toBeVisible();

    fireEvent.click(screen.getAllByRole("button", { name: "Help" })[0]);
    fireEvent.click(
      await screen.findByRole("button", { name: /Setup checklist/ }),
    );

    expect(
      await screen.findByRole("heading", { name: "Set up Hatchdoor" }),
    ).toBeVisible();
    expect(
      screen.queryByRole("complementary", { name: "Help" }),
    ).not.toBeInTheDocument();
  });

  it("offers no Setup checklist entry in demo mode Help", async () => {
    mockServer({ freshInstall: false, demoMode: true });
    renderApp();
    await screen.findByText("There are no Vaults here right now.");
    fireEvent.click(screen.getAllByRole("button", { name: "Help" })[0]);
    await screen.findByRole("complementary", { name: "Help" });
    expect(
      screen.queryByRole("button", { name: /Setup checklist/ }),
    ).not.toBeInTheDocument();
  });
});
