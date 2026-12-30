import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { VaultApp as App } from "./App";
import { noteDraftKey } from "./lib/writeDrafts";
import { discoveryResponse, healthyVault } from "./test/fixtures/vaults";
import { knowPerson } from "./test/knownPerson";

knowPerson();

const VAULT = healthyVault("Vault");
const VAULT_ID = VAULT.vault_id;
const NOTE_URL = `/api/v1/vaults/${VAULT_ID}/notes/home`;
const NOTES_URL = `/api/v1/vaults/${VAULT_ID}/notes`;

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

function mockReadAndWriteApi(swapWarning = false) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";

        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }

        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: true,
            atomic_compare_and_swap: !swapWarning,
            atomic_swap_warning_index: swapWarning ? 1 : null,
            warnings: swapWarning
              ? ["Unauthenticated writes", "File swap unavailable"]
              : [],
          });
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

        if (url.endsWith(NOTES_URL) && method === "POST") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "projects-new-note",
            relative_path: "Projects/New Note",
            content_hash: "hash-new",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }

        if (url.includes("/notes/home/rename") && method === "PATCH") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "renamed-note",
            relative_path: "Renamed Note",
            content_hash: "hash-renamed",
            quality_warnings: [],
            rewritten_notes: 1,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }

        if (url.includes("/notes/home/move") && method === "PATCH") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "archive-home",
            relative_path: "Archive/Home",
            content_hash: "hash-moved",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }

        if (url.includes("/notes/home/archive") && method === "PATCH") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "archive-home",
            relative_path: "90-archive/Home",
            content_hash: "hash-archived",
            quality_warnings: [],
            rewritten_notes: 1,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }

        if (url.endsWith("/notes/home") && method === "DELETE") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "home",
            relative_path: "Home",
            content_hash: "hash-1",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: "90-archive/Home.md",
            layer: null,
          });
        }

        if (url.endsWith("/undo-delete") && method === "POST") {
          return jsonResponse({
            vault_id: VAULT_ID,
            ok: true,
            slug: "home",
            relative_path: "Home",
            content_hash: "hash-1",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }

        if (url.includes("/notes/home") && method === "GET") {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "# Home\nOriginal",
              content_hash: "hash-1",
              layer: null,
            },
          });
        }

        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }

        return new Response("not found", { status: 404 });
      },
    );
}

describe("App write mode", () => {
  it("remembers only the swap warning when the notice strip is dismissed", async () => {
    mockReadAndWriteApi(true);
    const workspace = () => (
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>
    );
    const first = render(workspace());
    expect(
      await screen.findByText("File swap unavailable"),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss notice" }));
    expect(screen.queryByText("File swap unavailable")).not.toBeInTheDocument();
    expect(
      screen.queryByText("Unauthenticated writes"),
    ).not.toBeInTheDocument();
    first.unmount();

    render(workspace());
    expect(
      await screen.findByText("Unauthenticated writes"),
    ).toBeInTheDocument();
    expect(screen.queryByText("File swap unavailable")).not.toBeInTheDocument();
  });

  it("does not flash another Vault's warning while the addressed note loads", async () => {
    const otherVault = healthyVault("Other Vault");
    const fetchMock = mockReadAndWriteApi(true);
    const defaultResponse = fetchMock.getMockImplementation()!;
    let finishNote!: (response: Response) => void;
    const pendingNote = new Promise<Response>((resolve) => {
      finishNote = resolve;
    });
    fetchMock.mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse([VAULT, otherVault]));
      }
      if (url.endsWith(`/vaults/${otherVault.vault_id}/write-capabilities`)) {
        return jsonResponse({
          vault_id: otherVault.vault_id,
          enabled: true,
          atomic_compare_and_swap: true,
          atomic_swap_warning_index: null,
          warnings: ["Other Vault warning"],
        });
      }
      if (url.endsWith(`/vaults/${otherVault.vault_id}/notes/home`)) {
        return pendingNote;
      }
      return defaultResponse(input, init);
    });
    render(
      <MemoryRouter initialEntries={[`/v/${otherVault.vault_id}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );
    await waitFor(() =>
      expect(fetchMock).toHaveBeenCalledWith(
        expect.stringContaining(`/vaults/${VAULT_ID}/write-capabilities`),
        expect.anything(),
      ),
    );
    await act(async () => {});
    expect(screen.queryByText("File swap unavailable")).not.toBeInTheDocument();
    await act(async () => {
      finishNote(
        jsonResponse({
          vault_id: otherVault.vault_id,
          note: {
            title: "Home",
            slug: "home",
            relative_path: "Home",
            content: "# Home\nOriginal",
            content_hash: "hash-1",
            layer: null,
          },
        }),
      );
    });
    expect(await screen.findByText("Other Vault warning")).toBeInTheDocument();
    expect(screen.queryByText("File swap unavailable")).not.toBeInTheDocument();
  });

  it("opens inline edit mode and saves the note with the current content hash", async () => {
    let noteCalls = 0;
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(
        async (input: RequestInfo | URL, init?: RequestInit) => {
          const url = String(input);

          if (url.endsWith("/api/v1/vaults")) {
            return jsonResponse(discoveryResponse([VAULT]));
          }

          if (url.includes("/write-capabilities")) {
            return jsonResponse({
              vault_id: VAULT_ID,
              enabled: true,
              warnings: [],
            });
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

          if (url.endsWith("/notes/home") && init?.method === "PUT") {
            return jsonResponse({
              vault_id: VAULT_ID,
              ok: true,
              slug: "home",
              relative_path: "Home",
              content_hash: "hash-2",
              quality_warnings: [],
              rewritten_notes: 0,
              moved_assets: 0,
              trashed_path: null,
              layer: null,
            });
          }

          if (url.includes("/notes/home")) {
            noteCalls += 1;
            return jsonResponse({
              vault_id: VAULT_ID,
              note: {
                title: "Home",
                slug: "home",
                relative_path: "Home",
                content:
                  noteCalls === 1 ? "# Home\nOriginal" : "# Home\nUpdated",
                content_hash: noteCalls === 1 ? "hash-1" : "hash-2",
                layer: null,
              },
            });
          }

          if (url.includes("/resolve-batch")) {
            return jsonResponse({ vault_id: VAULT_ID, results: [] });
          }

          return new Response("not found", { status: 404 });
        },
      );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    expect(
      await screen.findByRole("heading", { level: 2, name: "Home" }),
    ).toBeInTheDocument();

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    const textarea = await screen.findByRole("textbox", {
      name: "Markdown content",
    });
    fireEvent.change(textarea, { target: { value: "# Home\nUpdated" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        NOTE_URL,
        expect.objectContaining({
          method: "PUT",
          body: JSON.stringify({
            content: "# Home\nUpdated",
            expected_content_hash: "hash-1",
            expected_relative_path: "Home",
          }),
        }),
      );
    });

    expect(await screen.findByText("Updated")).toBeInTheDocument();
    await waitFor(() => {
      expect(
        screen.queryByRole("textbox", { name: "Markdown content" }),
      ).toBeNull();
    });
  });

  it("creates a new note from the actions menu", async () => {
    const fetchMock = mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "New note" }));
    // The picker lists folders that exist; this vault has none, so a note in
    // "Projects" is created through the New folder path.
    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "//new-folder" },
    });
    fireEvent.change(screen.getByLabelText("New folder name"), {
      target: { value: "Projects" },
    });
    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "New Note" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create and open" }));

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        NOTES_URL,
        expect.objectContaining({
          method: "POST",
          // Created empty: the note is written in place once it opens, so the
          // dialog collects a destination and nothing else.
          body: JSON.stringify({
            relative_path: "Projects/New Note",
            content: "",
          }),
        }),
      );
    });
  });

  it("opens the rename dialog from the actions menu", async () => {
    mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Rename note" }),
    );
    expect(screen.getByLabelText("New title")).toBeInTheDocument();
  });

  it("archives a note from the actions menu", async () => {
    const fetchMock = mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Archive note" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Archive" }));

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        `${NOTE_URL}/archive`,
        expect.objectContaining({
          method: "PATCH",
          body: JSON.stringify({ expected_content_hash: "hash-1" }),
        }),
      );
    });
  });

  it("deletes a note and brings it back with Undo from the notice (#848)", async () => {
    mockReadAndWriteApi();
    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );
    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Delete note" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));

    const undo = await screen.findByRole("button", { name: "Undo" });
    expect(screen.getByText(/Moved to trash/)).toBeInTheDocument();
    await waitFor(() =>
      expect(
        screen.queryByRole("textbox", { name: "Note body" }),
      ).not.toBeInTheDocument(),
    );
    fireEvent.click(undo);

    expect(await screen.findByText("Put back Home.")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Undo" }),
    ).not.toBeInTheDocument();
    expect(
      await screen.findByRole("textbox", { name: "Note body" }),
    ).toBeInTheDocument();
  });

  it("saves against the hash captured at edit start, ignoring disk changes mid-edit", async () => {
    let noteCalls = 0;
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(
        async (input: RequestInfo | URL, init?: RequestInit) => {
          const url = String(input);

          if (url.endsWith("/api/v1/vaults")) {
            return jsonResponse(discoveryResponse([VAULT]));
          }

          if (url.includes("/write-capabilities")) {
            return jsonResponse({
              vault_id: VAULT_ID,
              enabled: true,
              warnings: [],
            });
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
          if (url.endsWith("/notes/home") && init?.method === "PUT") {
            return jsonResponse({
              vault_id: VAULT_ID,
              ok: true,
              slug: "home",
              relative_path: "Home",
              content_hash: "hash-3",
              quality_warnings: [],
              rewritten_notes: 0,
              moved_assets: 0,
              trashed_path: null,
              layer: null,
            });
          }
          if (url.includes("/notes/home")) {
            noteCalls += 1;
            // A later disk version exists, but the editor must not pick it up.
            return jsonResponse({
              vault_id: VAULT_ID,
              note: {
                title: "Home",
                slug: "home",
                relative_path: "Home",
                content: "# Home\nOriginal",
                content_hash: noteCalls === 1 ? "hash-1" : "hash-2",
                layer: null,
              },
            });
          }
          if (url.includes("/resolve-batch")) {
            return jsonResponse({ vault_id: VAULT_ID, results: [] });
          }
          return new Response("not found", { status: 404 });
        },
      );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    const textarea = await screen.findByRole("textbox", {
      name: "Markdown content",
    });
    fireEvent.change(textarea, { target: { value: "# Home\nMine" } });

    // A vault revision arrives while the editor is open.
    act(() => {
      window.__hatchdoorEventSources[0].emit(
        "vault-collection-revision",
        // Past the revision discovery answered at, so this is a real change
        // arriving mid-edit rather than an echo of the state already loaded.
        JSON.stringify({ collection_revision: 2, vault_ids: [VAULT_ID] }),
      );
    });

    // The editor stays open and offers an explicit reload rather than silently
    // swapping the base version under the user.
    expect(
      await screen.findByRole("button", { name: "Reload latest" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("textbox", { name: "Markdown content" }),
    ).toHaveValue("# Home\nMine");

    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        NOTE_URL,
        expect.objectContaining({
          method: "PUT",
          body: JSON.stringify({
            content: "# Home\nMine",
            expected_content_hash: "hash-1",
            expected_relative_path: "Home",
          }),
        }),
      );
    });
  });

  it("warns and offers reload for a stale recovered draft", async () => {
    window.localStorage.setItem(
      noteDraftKey(VAULT_ID, "Home"),
      JSON.stringify({
        vaultId: VAULT_ID,
        relativePath: "Home",
        content: "# Home\nStale draft",
        baseContentHash: "old-hash",
        savedAt: Date.now(),
      }),
    );
    mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    expect(
      await screen.findByText(/earlier draft based on a previous version/i),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Reload latest" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("textbox", { name: "Markdown content" }),
    ).toHaveValue("# Home\nStale draft");
  });

  it("shows a disk-versus-draft diff when saving hits a conflict", async () => {
    let noteCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";

        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: true,
            warnings: [],
          });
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
        if (url.endsWith("/notes/home") && method === "PUT") {
          return jsonResponse(
            { code: "write_conflict", message: "Conflict", retryable: true },
            409,
          );
        }
        if (url.includes("/notes/home")) {
          noteCalls += 1;
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content:
                noteCalls === 1 ? "# Home\nOriginal" : "# Home\nDisk edit",
              content_hash: noteCalls === 1 ? "hash-1" : "hash-2",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    fireEvent.change(
      screen.getByRole("textbox", { name: "Markdown content" }),
      {
        target: { value: "# Home\nMy draft" },
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    expect(
      await screen.findByRole("region", { name: "Conflict review" }),
    ).toBeInTheDocument();
    expect(screen.getByText("Disk edit")).toBeInTheDocument();
    expect(screen.getByText("My draft")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Discard draft and use disk" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Keep draft on latest" }),
    ).toBeInTheDocument();
  });

  it("rejects path traversal before issuing a create request", async () => {
    const fetchMock = mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "New note" }));
    // The picker only offers folders that exist, so a traversal attempt has to
    // come through the free-text "New folder" path. Client validation must
    // still reject it, and the backend remains authoritative regardless.
    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "//new-folder" },
    });
    fireEvent.change(screen.getByLabelText("New folder name"), {
      target: { value: ".." },
    });
    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "escape" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create and open" }));

    expect(
      await screen.findByText(/must not contain "\.\."/),
    ).toBeInTheDocument();
    expect(fetchMock).not.toHaveBeenCalledWith(
      NOTES_URL,
      expect.objectContaining({ method: "POST" }),
    );
  });

  it("inserts a wikilink from autocomplete suggestions", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: true,
            warnings: [],
          });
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
                  {
                    vault_id: VAULT_ID,
                    title: "Project Plan",
                    slug: "project-plan",
                  },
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
              content: "# Home\nOriginal",
              content_hash: "hash-1",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    const textarea = (await screen.findByRole("textbox", {
      name: "Markdown content",
    })) as HTMLTextAreaElement;
    fireEvent.change(textarea, {
      target: { value: "link to [[Pro", selectionStart: 13, selectionEnd: 13 },
    });

    const option = await screen.findByRole("option", { name: "Project Plan" });
    fireEvent.mouseDown(option);

    expect(textarea).toHaveValue("link to [[Project Plan]]");
  });

  it("toggles a live preview of the draft in the editor", async () => {
    mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));

    const textarea = await screen.findByRole("textbox", {
      name: "Markdown content",
    });
    fireEvent.change(textarea, { target: { value: "# Heading\n\nBody text" } });
    fireEvent.click(screen.getByRole("tab", { name: "Preview" }));

    expect(
      await screen.findByRole("heading", { level: 1, name: "Heading" }),
    ).toBeInTheDocument();
    expect(screen.getByText("Body text")).toBeInTheDocument();
    expect(
      screen.queryByRole("textbox", { name: "Markdown content" }),
    ).toBeNull();
  });

  it("prefills the folder when creating from a folder row", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: true,
            warnings: [],
          });
        }
        if (url.includes("/tree")) {
          return collectionEnvelope([
            {
              vault_id: VAULT_ID,
              vault_name: VAULT.name,
              tree: {
                name: "Vault",
                folders: [{ name: "Projects", folders: [], notes: [] }],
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
              content: "# Home\nOriginal",
              content_hash: "hash-1",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    // Wait on the label, then look the button up by role once (#679). Each
    // role query over the note page costs up to 150 ms idle and several times
    // that under load, so `findByRole` fit too few attempts in its wait.
    await screen.findByLabelText("New note in Projects");
    fireEvent.click(
      screen.getByRole("button", { name: "New note in Projects" }),
    );

    expect(screen.getByLabelText("Folder")).toHaveValue("Projects");
  });

  it("surfaces write side effects after a rename", async () => {
    mockReadAndWriteApi();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Rename note" }),
    );
    fireEvent.change(screen.getByLabelText("New title"), {
      target: { value: "Renamed Note" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));

    expect(
      await screen.findByText("Updated 1 linking note."),
    ).toBeInTheDocument();
  });
});

describe("live editor autosave", () => {
  it("shows the app's own notice, not the generic autosave-error banner, when a live-editor autosave hits demo_read_only (#152)", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";

        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([VAULT]));
        }
        if (url.includes("/write-capabilities")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            enabled: true,
            warnings: [],
          });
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
        if (url.endsWith("/notes/home") && method === "PUT") {
          return jsonResponse(
            {
              code: "demo_read_only",
              message:
                "This is a public read-only demo instance; mutations and Vault-control operations are disabled.",
              retryable: false,
            },
            403,
          );
        }
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: VAULT_ID,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "# Home\nOriginal",
              content_hash: "hash-1",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: VAULT_ID, results: [] });
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("button", { name: "Source" });
    const input = await screen.findByRole("textbox", { name: "Note body" });
    const view = EditorView.findFromDOM(input as HTMLElement)!;
    act(() => {
      view.dispatch({
        changes: {
          from: 0,
          to: view.state.doc.length,
          insert: "Original edited",
        },
      });
    });
    await act(async () => {
      fireEvent.blur(input);
    });

    await screen.findByText(
      "This is a public read-only demo, so that change was not saved.",
    );
    expect(
      screen.queryByText(
        /Edits aren't saving\. Hatchdoor could not reach the vault\./,
      ),
    ).not.toBeInTheDocument();
  });
});
