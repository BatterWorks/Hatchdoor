import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VaultApp as App } from "./App";
import {
  CHANGES_COLLAPSED_KEY,
  SCOPE_ZONE_COLLAPSED_KEY,
} from "./app/constants";
import {
  collectionEnvelope,
  discoveryResponse,
  participantFor,
  THREE_VAULTS,
} from "./test/fixtures/vaults";
import { readSession } from "./features/signing-in";
import { resetVaultCollection } from "./vaults/vaultCollectionStore";

const [ALPHA, BETA] = THREE_VAULTS;
const TOTAL = 40;
let freshInstall = false;

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function mockServer() {
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = new URL(String(input), "http://x");
    const path = url.pathname;
    if (path === "/api/v1/vaults") return json(discoveryResponse(THREE_VAULTS));
    const participants = THREE_VAULTS.map((vault) =>
      participantFor(vault, "fresh"),
    );
    if (path === "/api/v1/session") {
      return json({
        state: "signed_in",
        person: { id: "id-nora", sign_in_name: "nora", admin: true },
      });
    }
    if (path === "/api/v1/whats-new") {
      return json({ fresh_install: freshInstall });
    }
    if (path.endsWith("/tree")) {
      return json(collectionEnvelope("all", [], participants));
    }
    if (path.endsWith("/recent")) {
      const limit = Number(url.searchParams.get("limit"));
      const vault = path.includes(BETA.vault_id) ? BETA : ALPHA;
      return json({
        ...collectionEnvelope(
          "all",
          Array.from({ length: Math.min(limit, TOTAL) }, (_, n) => ({
            vault_id: vault.vault_id,
            title: `${vault.name} ${n}`,
            slug: `note-${n}`,
            relative_path: `note-${n}`,
            mtime_ns: (Date.now() - n * 60_000) * 1_000_000,
          })),
          participants,
        ),
        total: TOTAL,
      });
    }
    return json({ error: "not found" }, 404);
  });
}

function renderAt(path: string, state?: unknown) {
  const router = createMemoryRouter(
    [
      {
        path: "*",
        element: (
          <App
            startupStatus={{ state: "ready" }}
            onRetryModelSetup={() => {}}
          />
        ),
      },
    ],
    { initialEntries: [{ pathname: path, state }] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

// Plain selectors: a role query over forty rows and the whole shell takes
// jsdom long enough to run a busy machine into the time limit.
const homeList = () =>
  document.querySelector<HTMLElement>(
    '.home-list[aria-label="Changed on disk"]',
  );
const homeRows = () => homeList()?.querySelectorAll("li").length;
const waitForRows = (count: number) =>
  waitFor(() => expect(homeRows()).toBe(count));
const press = (text: string) => fireEvent.click(screen.getByText(text));

beforeEach(() => {
  window.localStorage.setItem(SCOPE_ZONE_COLLAPSED_KEY, "0");
  window.localStorage.setItem(CHANGES_COLLAPSED_KEY, "0");
});

afterEach(() => {
  cleanup();
  freshInstall = false;
  resetVaultCollection();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Home's Changed on disk list grows (#850)", () => {
  it("adds a step at a time until every note is listed", async () => {
    mockServer();
    renderAt("/");
    await screen.findByText("The 6 most recent of 40.");

    press("Show more");
    await waitForRows(31);
    expect(screen.getByText("The 31 most recent of 40.")).toBeInTheDocument();

    press("Show more");
    await waitForRows(40);
    expect(screen.queryByText("Show more")).not.toBeInTheDocument();
  });

  it("comes back at its length with Back, and starts at six on a new visit", async () => {
    mockServer();
    const router = renderAt("/");
    await screen.findByText("The 6 most recent of 40.");
    press("Show more");
    await waitForRows(31);

    fireEvent.click(homeList()!.querySelectorAll("li a")[20]);
    await waitFor(() => expect(homeList()).toBeNull());
    await act(() => router.navigate(-1));
    await waitForRows(31);

    await act(() => router.navigate("/stats"));
    await waitFor(() => expect(homeList()).toBeNull());
    await act(() => router.navigate("/"));
    await waitForRows(6);
  });

  it("opens grown and focused from the sidebar, and never shorter than it was", async () => {
    mockServer();
    renderAt("/stats");
    await screen.findByText("and 25 more");
    press("and 25 more");
    await waitForRows(31);
    await waitFor(() => expect(homeList()).toHaveFocus());

    press("Show more");
    await waitForRows(40);
    press("and 25 more");
    await waitFor(() => expect(homeList()).toHaveFocus());
    expect(homeRows()).toBe(40);
  });

  it("starts at six again when the scope changes, and stays there on return", async () => {
    mockServer();
    renderAt("/stats");
    await screen.findByText("and 25 more");
    press("and 25 more");
    await waitForRows(31);

    fireEvent.click(screen.getByRole("radio", { name: /^Beta/ }));
    await waitFor(() => expect(homeList()).toHaveTextContent("Beta 0"));
    expect(homeRows()).toBe(6);

    fireEvent.click(screen.getByRole("radio", { name: /^All Vaults/ }));
    await waitFor(() => expect(homeList()).toHaveTextContent("Alpha 0"));
    expect(homeRows()).toBe(6);
  });

  it("goes Back to six rows after the scope changed on another page", async () => {
    mockServer();
    const router = renderAt("/stats");
    await screen.findByText("and 25 more");
    press("and 25 more");
    await waitForRows(31);
    await act(() => router.navigate("/stats"));
    await waitFor(() => expect(homeList()).toBeNull());

    fireEvent.click(screen.getByRole("radio", { name: /^Beta/ }));
    await act(() => router.navigate(-1));
    await waitFor(() => expect(homeList()).toHaveTextContent("Beta 0"));
    expect(homeRows()).toBe(6);
  });

  it("starts at six after a reload, whatever the browser's history holds", async () => {
    mockServer();
    const router = renderAt("/stats");
    await screen.findByText("and 25 more");
    press("and 25 more");
    await waitForRows(31);
    const { state } = router.state.location;
    cleanup();
    resetVaultCollection();

    // A later load of the app, which has also seen no change of scope yet.
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 60_000);
    renderAt("/", state);
    await waitForRows(6);
    fireEvent.click(screen.getByRole("radio", { name: /^Beta/ }));
    await waitFor(() => expect(homeList()).toHaveTextContent("Beta 0"));
    expect(homeRows()).toBe(6);
  });

  it("opens the list even while the setup checklist holds Home's place", async () => {
    freshInstall = true;
    mockServer();
    // The checklist is an admin's, which the app around this one asks.
    await readSession();
    const router = renderAt("/");
    await screen.findByText("and 25 more");
    await waitFor(() => expect(homeList()).toBeNull());
    press("and 25 more");
    await waitForRows(31);

    await act(() => router.navigate("/stats"));
    await act(() => router.navigate("/"));
    await waitFor(() => expect(homeList()).toBeNull());
  });
});
