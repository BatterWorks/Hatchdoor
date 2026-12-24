import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { VaultApp as App } from "./App";
import { discoveryResponse, healthyVault } from "./test/fixtures/vaults";

const VAULT = healthyVault("Vault");
const VAULT_ID = VAULT.vault_id;

// The limit for a wait on a freshly drawn app or note. The app sends several
// rounds of requests before it draws a note, and on a busy machine they take
// longer than the default second (#882). A wait still ends as soon as it can.
const FIRST_DRAW_WAIT = { timeout: 5_000 };

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function collectionEnvelope(data: unknown): Response {
  return jsonResponse({
    scope: "all",
    collection_revision: 1,
    partial: false,
    participants: [
      { vault_id: VAULT_ID, vault_name: VAULT.name, state: "fresh" },
    ],
    data,
  });
}

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("App enhancements", () => {
  it("persists expanded folders in localStorage", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [{ name: "Projects", folders: [], notes: [] }],
                notes: [],
              },
            },
          ]);
        }
        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }
        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: false,
            warnings: [],
          });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={["/"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    fireEvent.click(await screen.findByText("Projects", {}, FIRST_DRAW_WAIT));

    await waitFor(() => {
      const stored = window.localStorage.getItem("hatchdoor.expandedFolders");
      expect(stored).toContain('"Projects":true');
    });
  });

  it("renders links panel and table of contents for a note", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [],
                notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
              },
            },
          ]);
        }
        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }

        if (url.includes("/notes/home/links")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            outgoing: [
              {
                vault_id: VAULT_ID,
                link: {
                  title: "Plan",
                  slug: "plan",
                  relative_path: "Plan",
                  layer: null,
                },
              },
            ],
            backlinks: [
              {
                vault_id: VAULT_ID,
                link: {
                  title: "Overview",
                  slug: "overview",
                  relative_path: "Overview",
                  layer: null,
                },
              },
            ],
          });
        }

        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "# Intro\n\n## Section",
              content_hash: "hash",
              layer: null,
            },
          });
        }

        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }

        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: false,
            warnings: [],
          });
        }

        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    const linksPanel = await screen.findByLabelText(
      "Note links",
      {},
      FIRST_DRAW_WAIT,
    );
    expect(linksPanel).not.toHaveAttribute("open");
    fireEvent.click(screen.getByText("Links"));
    expect(await screen.findByText("Outgoing")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Plan" })).toBeInTheDocument();
    expect((await screen.findAllByText("On this page")).length).toBeGreaterThan(
      0,
    );
    expect(screen.getByRole("button", { name: "Section" })).toBeInTheDocument();
  });

  it("restores the last opened note when landing on root", async () => {
    window.localStorage.setItem(
      "hatchdoor.lastNote",
      JSON.stringify({ vaultId: VAULT_ID, slug: "home" }),
    );

    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [],
                notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
              },
            },
          ]);
        }
        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }

        if (url.includes("/notes/home/links")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            outgoing: [],
            backlinks: [],
          });
        }

        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "# Home\n\nThe restored note's own text.",
              content_hash: "hash",
              layer: null,
            },
          });
        }

        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }

        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: false,
            warnings: [],
          });
        }

        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={["/"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    // Wait on the note's text, then look the heading up by role once (#882). A
    // role query over the freshly drawn app is slow under load and holds up the
    // requests it waits for.
    await screen.findByText(
      "The restored note's own text.",
      {},
      FIRST_DRAW_WAIT,
    );
    expect(
      screen.getByRole("heading", { level: 2, name: "Home" }),
    ).toBeInTheDocument();
  });

  it("forgets a last opened note whose Vault has left the collection", async () => {
    // Restoring it would pin the reader to "Vault definition was not found" on
    // every visit to root, with no way back but editing the URL by hand.
    window.localStorage.setItem(
      "hatchdoor.lastNote",
      JSON.stringify({ vaultId: "departed-vault", slug: "gone" }),
    );

    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [],
                notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
              },
            },
          ]);
        }
        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={["/"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await waitFor(
      () =>
        expect(window.localStorage.getItem("hatchdoor.lastNote")).toBeNull(),
      FIRST_DRAW_WAIT,
    );
  });

  it("highlights in-note matches after opening a search result", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [],
                notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
              },
            },
          ]);
        }

        if (url.includes("/search")) {
          return collectionEnvelope({
            mode: "semantic",
            results: [
              {
                vault_id: VAULT_ID,
                chunk_id: 1,
                note_slug: "home",
                note_title: "Home",
                note_path: "Home",
                heading_path: null,
                content: "token found here",
                score: 0.9,
                outbound_links: [],
              },
            ],
          });
        }

        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }

        if (url.includes("/notes/home/links")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            outgoing: [],
            backlinks: [],
          });
        }

        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "This line has token and another token.",
              content_hash: "hash",
              layer: null,
            },
          });
        }

        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }

        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: false,
            warnings: [],
          });
        }

        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={["/"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    // The top bar is there from the first draw. The home page adds a second
    // Search button a moment later, so look inside the bar (#882).
    const topbar = within(screen.getByRole("banner"));
    fireEvent.click(topbar.getByRole("button", { name: "Search" }));
    const input = await screen.findByPlaceholderText(
      "Search notes…",
      {},
      FIRST_DRAW_WAIT,
    );
    fireEvent.change(input, { target: { value: "token" } });

    await screen.findByText(/found here/, {}, FIRST_DRAW_WAIT);
    fireEvent.click(screen.getByRole("button", { name: /Home/ }));

    expect(
      await screen.findByText(/Match 1 of 2/, {}, FIRST_DRAW_WAIT),
    ).toBeInTheDocument();
    expect(document.querySelectorAll("mark.search-hit")).toHaveLength(2);
  });

  it("keeps searched note renders stable while wikilinks resolve", async () => {
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [],
                notes: [
                  { vault_id: VAULT_ID, title: "Home", slug: "home" },
                  { vault_id: VAULT_ID, title: "Plan", slug: "plan" },
                ],
              },
            },
          ]);
        }
        if (url.includes("/recent")) {
          return collectionEnvelope([]);
        }

        if (url.includes("/notes/home/links")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            outgoing: [],
            backlinks: [],
          });
        }

        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Read the token in [[Plan]].",
              content_hash: "hash",
              layer: null,
            },
          });
        }

        if (url.includes("/resolve-batch")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            results: [{ target: "Plan", slug: "plan", archived: false }],
          });
        }

        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: false,
            warnings: [],
          });
        }

        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home?q=token`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    expect(
      await screen.findByText(/Match 1 of 1/, {}, FIRST_DRAW_WAIT),
    ).toBeInTheDocument();
    const noteBody = document.querySelector(".note-body");
    expect(noteBody).not.toBeNull();
    await waitFor(() => {
      expect(
        within(noteBody as HTMLElement).getByRole("link", { name: "Plan" }),
      ).toHaveAttribute("href", `/v/${VAULT_ID}/n/plan`);
    }, FIRST_DRAW_WAIT);
    expect(document.querySelectorAll("mark.search-hit")).toHaveLength(1);
    expect(consoleError).not.toHaveBeenCalled();
  });
});
