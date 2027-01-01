import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { act } from "react";
import { EditorView } from "@codemirror/view";
import {
  createMemoryRouter,
  Link,
  MemoryRouter,
  Route,
  RouterProvider,
  Routes,
  useLocation,
} from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { LeaveGuardProvider } from "../app/LeaveGuard";
import { isAppReloadHeld, resetAppReloadHolds } from "../lib/reloadGuard";
import {
  listHeldDrafts,
  loadNoteDraft,
  saveNoteDraft,
} from "../lib/writeDrafts";
import {
  conflictVault,
  discoveryResponse,
  healthyVault,
  staleVault,
  syncStoppedVault,
  unavailableVault,
} from "../test/fixtures/vaults";
import type { VaultSummary } from "../types";
import { useVaultCollection } from "../vaults";
import { resetNoteSaves } from "../hooks/useNoteAutosave";
import { runEffects, withoutTimer } from "../test/timing";
import { NotePage } from "./NotePage";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function renderNote(
  vaultId: string,
  overrides: Partial<Parameters<typeof NotePage>[0]> = {},
) {
  const props = {
    onActiveNoteChange: vi.fn(),
    onTagSelect: vi.fn(),
    propertiesCollapsedStorageKey: NOTE_PROPERTIES_COLLAPSED_KEY,
    vaultRevision: null,
    writeEnabled: true,
    editRequestId: 0,
    vaults: [],
    ...overrides,
  };

  return render(
    <MemoryRouter initialEntries={[`/v/${vaultId}/n/home`]}>
      <Routes>
        <Route path="/v/:vaultId/n/:slug" element={<NotePage {...props} />} />
      </Routes>
    </MemoryRouter>,
  );
}

/** Like `renderNote`, under a router that can hold a move away. */
function renderGuardedNote(vault: VaultSummary) {
  const router = createMemoryRouter(
    [
      {
        path: "/v/:vaultId/n/:slug",
        element: (
          <LeaveGuardProvider>
            <NotePage
              onActiveNoteChange={vi.fn()}
              onTagSelect={vi.fn()}
              propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
              vaultRevision={null}
              writeEnabled={true}
              editRequestId={0}
              vaults={[vault]}
            />
          </LeaveGuardProvider>
        ),
      },
      { path: "/elsewhere", element: <p>Elsewhere</p> },
    ],
    { initialEntries: [`/v/${vault.vault_id}/n/home`] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

/** Like `renderNote`, with the Vault revision under the test's control. */
function renderNoteAtRevision(
  vaultId: string,
  vaults: Parameters<typeof NotePage>[0]["vaults"],
  revision: number,
) {
  const tree = (vaultRevision: number) => (
    <MemoryRouter initialEntries={[`/v/${vaultId}/n/home`]}>
      <Routes>
        <Route
          path="/v/:vaultId/n/:slug"
          element={
            <NotePage
              onActiveNoteChange={vi.fn()}
              onTagSelect={vi.fn()}
              propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
              vaultRevision={vaultRevision}
              writeEnabled={true}
              editRequestId={0}
              vaults={vaults}
            />
          }
        />
      </Routes>
    </MemoryRouter>
  );
  const view = render(tree(revision));
  return {
    view,
    setRevision: (next: number) => view.rerender(tree(next)),
  };
}

afterEach(() => {
  cleanup();
  resetNoteSaves();
  vi.restoreAllMocks();
  window.localStorage.clear();
  resetAppReloadHolds();
});

describe("NotePage saves through every Vault condition (#372)", () => {
  /** Serves the note and records every save, which the server accepts. */
  function serveWritable(vaultId: string): string[] {
    const saved: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "PUT") {
          saved.push(String(init.body));
          return jsonResponse({
            vault_id: vaultId,
            ok: true,
            slug: "home",
            relative_path: "Home.md",
            content_hash: "hash-2",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
    return saved;
  }

  async function saveFromSourceMode(saved: string[]): Promise<void> {
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const textarea = await screen.findByRole("textbox");
    fireEvent.change(textarea, { target: { value: "Body, edited." } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toContain("Body, edited.");
  }

  it("saves a note in a Vault whose sync stopped on a conflict, and warns on the note the conflict lists", async () => {
    const vault = conflictVault("Beta", ["Home.md"]);
    const saved = serveWritable(vault.vault_id);

    renderNote(vault.vault_id, { vaults: [vault] });

    expect(
      await screen.findByText(/This note is part of a sync conflict/),
    ).toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(screen.queryByText(/Edits aren.t saving/)).not.toBeInTheDocument();
    await saveFromSourceMode(saved);
  });

  it("asks in its own dialog when Source is cancelled with unsaved text (#844)", async () => {
    const vault = syncStoppedVault("Beta");
    const saved = serveWritable(vault.vault_id);
    const confirmSpy = vi.spyOn(window, "confirm");

    renderNote(vault.vault_id, { vaults: [vault] });

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByRole("textbox"), {
      target: { value: "Body, edited." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    const dialog = await screen.findByRole("dialog", {
      name: "Unsaved changes",
    });
    expect(confirmSpy).not.toHaveBeenCalled();
    // Stay keeps Source open with the text in it.
    fireEvent.click(within(dialog).getByRole("button", { name: "Stay" }));
    expect(screen.getByRole("textbox")).toHaveValue("Body, edited.");

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Leave without saving" }),
    );
    await waitFor(() =>
      expect(document.querySelector(".note-editor-textarea")).toBeNull(),
    );
    expect(saved).toHaveLength(0);
    confirmSpy.mockRestore();
  });

  it("gives the focus back when Source's Cancel ends in staying (#881)", async () => {
    const vault = syncStoppedVault("Beta");
    serveWritable(vault.vault_id);
    const usual = vi.mocked(globalThis.fetch).getMockImplementation()!;
    vi.mocked(globalThis.fetch).mockImplementation(async (input, init) =>
      init?.method === "PUT"
        ? jsonResponse({ message: "The disk is full." }, 500)
        : usual(input, init),
    );
    renderNote(vault.vault_id, { vaults: [vault] });
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByRole("textbox"), {
      target: { value: "Body, edited." },
    });

    const cancel = screen.getByRole("button", { name: "Cancel" });
    for (const stay of ["Stay", "Escape", "Save and leave"]) {
      cancel.focus();
      fireEvent.click(cancel);
      await screen.findByRole("dialog", { name: "Unsaved changes" });
      expect(cancel).not.toHaveFocus();
      if (stay === "Escape") fireEvent.keyDown(document, { key: "Escape" });
      else fireEvent.click(screen.getByRole("button", { name: stay }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      await waitFor(() => expect(cancel).toBeEnabled());
      // React gives the focus back a moment after the dialog has gone.
      await waitFor(() => expect(cancel).toHaveFocus());
    }
    expect(await screen.findByText("The disk is full.")).toBeInTheDocument();
  });

  it.each(["Save", "Save and leave"])(
    "goes with %s already running in Source, and saves once (#973)",
    async (save) => {
      const vault = syncStoppedVault("Beta");
      const saved = serveWritable(vault.vault_id);
      const usual = vi.mocked(globalThis.fetch).getMockImplementation()!;
      let finish: (() => void) | undefined;
      vi.mocked(globalThis.fetch).mockImplementation(async (input, init) => {
        if (init?.method === "PUT")
          await new Promise<void>((resolve) => (finish = resolve));
        return usual(input, init);
      });
      const router = renderGuardedNote(vault);
      fireEvent.click(await screen.findByRole("button", { name: "Source" }));
      fireEvent.change(await screen.findByRole("textbox"), {
        target: { value: "Body, edited." },
      });
      // Source's Cancel asks the same question, and its save is the same one.
      if (save === "Save and leave") {
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await screen.findByRole("dialog");
      }
      fireEvent.click(screen.getByRole("button", { name: save }));
      await waitFor(() => expect(finish).toBeDefined());
      void router.navigate("/elsewhere");
      await waitFor(() =>
        expect(screen.getAllByRole("dialog")).toHaveLength(
          save === "Save" ? 1 : 2,
        ),
      );
      for (const stay of screen.getAllByRole("button", { name: "Stay" }))
        expect(stay).toBeDisabled();
      // React moves the focus a moment after it has drawn the dialog.
      await waitFor(() =>
        expect(screen.getAllByRole("dialog").at(-1)).toHaveFocus(),
      );
      finish!();

      expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(saved).toHaveLength(1);
    },
  );

  /** Source with changed text, Cancel's question open and a move's over it. */
  async function askTwice(refuse = false) {
    const vault = syncStoppedVault("Beta");
    serveWritable(vault.vault_id);
    const usual = vi.mocked(globalThis.fetch).getMockImplementation()!;
    let finish: (() => void) | undefined;
    vi.mocked(globalThis.fetch).mockImplementation(async (input, init) => {
      if (init?.method === "PUT" && refuse) {
        await new Promise<void>((resolve) => (finish = resolve));
        return jsonResponse({ message: "The disk is full." }, 500);
      }
      // Any other note of the Vault reads like this one.
      return usual(String(input).replace("/notes/other", "/notes/home"), init);
    });
    const router = renderGuardedNote(vault);
    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByRole("textbox"), {
      target: { value: "Body, edited." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await screen.findByRole("dialog");
    void router.navigate(`/v/${vault.vault_id}/n/other`);
    await waitFor(() => expect(screen.getAllByRole("dialog")).toHaveLength(2));
    const pick = (name: string) =>
      fireEvent.click(screen.getAllByRole("button", { name }).at(-1)!);
    return {
      router,
      pick,
      finish: async () => {
        await waitFor(() => expect(finish).toBeDefined());
        finish!();
      },
    };
  }

  it("takes Cancel's question along to no other note (#973)", async () => {
    const { router, pick } = await askTwice();
    pick("Leave without saving");
    await waitFor(() =>
      expect(router.state.location.pathname).toMatch(/other$/),
    );
    // Drawn, and not still loading, when nothing could show.
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Editing" })).toHaveAttribute(
        "aria-pressed",
        "true",
      ),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("leaves no question over the reason a save was refused (#973)", async () => {
    const { router, pick, finish } = await askTwice(true);
    pick("Save and leave");
    // The focus stays in the question in front while both wait.
    expect(screen.getAllByRole("dialog").at(-1)).toHaveFocus();
    await finish();
    expect(await screen.findByText("The disk is full.")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.pathname).toMatch(/home$/);
  });

  it("saves a note in a Vault whose sync stopped on files changed by hand, with no notice", async () => {
    const vault = syncStoppedVault("Beta");
    const saved = serveWritable(vault.vault_id);

    renderNote(vault.vault_id, { vaults: [vault] });

    await screen.findByRole("button", { name: "Source" });
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(screen.queryByText(/Edits aren.t saving/)).not.toBeInTheDocument();
    expect(
      screen.queryByText(/unsupported local work/),
    ).not.toBeInTheDocument();
    await saveFromSourceMode(saved);
  });

  it("raises nothing beyond the sidebar slot for a stale Vault", async () => {
    const vault = staleVault("Gamma");
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vault.vault_id,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vault.vault_id, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    renderNote(vault.vault_id, { vaults: [vault] });

    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "Source" }),
      ).toBeInTheDocument();
    });
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(
      screen.queryByText(/The last index build for this Vault failed\./),
    ).not.toBeInTheDocument();
  });
});

describe("NotePage sync conflict notice (ADR-30)", () => {
  function conflictedVault(paths: string[]) {
    return {
      ...staleVault("Conflicted"),
      search: "ready" as const,
      search_error: undefined,
      git: "unavailable" as const,
      git_error: {
        code: "managed_git_conflict",
        message: "managed checkout merge conflict",
        retryable: false,
        detail: {
          kind: "affected_paths" as const,
          paths,
          total: paths.length,
        },
      },
    };
  }

  function serveHome(vaultId: string) {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
  }

  it("warns on a note the conflict lists, and leaves it editable", async () => {
    const vault = conflictedVault(["Home.md"]);
    serveHome(vault.vault_id);
    renderNote(vault.vault_id, { vaults: [vault] });
    expect(
      await screen.findByText(/This note is part of a sync conflict/),
    ).toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Source" })).toBeInTheDocument();
  });

  it("says nothing on a note the conflict does not list", async () => {
    const vault = conflictedVault(["Other.md"]);
    serveHome(vault.vault_id);
    renderNote(vault.vault_id, { vaults: [vault] });
    await screen.findByRole("button", { name: "Source" });
    expect(
      screen.queryByText(/This note is part of a sync conflict/),
    ).not.toBeInTheDocument();
  });
});

describe("NotePage tag taps hand over this note's own Vault (#144)", () => {
  it("calls onTagSelect with the tag and the open note's Vault", async () => {
    const vaultId = "vault-work";
    const onTagSelect = vi.fn();
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "---\ntitle: Home\ntags:\n  - orchard\n---\n# Body\n",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    // The properties grid starts collapsed; expand it so the tag chip is
    // actually reachable.
    window.localStorage.setItem(NOTE_PROPERTIES_COLLAPSED_KEY, "0");
    // writeEnabled: false so the tag chip selects rather than entering
    // frontmatter edit mode (sections.tsx routes a tag click to onTagSelect
    // only when the property grid is not itself editable).
    renderNote(vaultId, { onTagSelect, vaults: [], writeEnabled: false });

    const tagChip = await screen.findByRole("button", { name: "#orchard" });
    tagChip.click();

    expect(onTagSelect).toHaveBeenCalledExactlyOnceWith("orchard", vaultId);
  });
});

describe("NotePage read escalation (#141)", () => {
  it("renders the documented (red) error block when a note cannot be read", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ code: "vault_unavailable", message: "boom" }, 503),
    );

    const { container } = renderNote("vault-1", { vaults: [] });

    await waitFor(() => {
      expect(screen.getByText("Note Unavailable")).toBeInTheDocument();
    });
    expect(container.querySelector(".state-block.error")).not.toBeNull();
  });

  it("offers no retry for a note that is not valid UTF-8 (#845)", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      jsonResponse(
        {
          code: "note_unreadable",
          message: "note 'home' is not valid UTF-8",
          retryable: false,
        },
        503,
      ),
    );

    renderNote("vault-1");

    expect(
      await screen.findByText(
        "Hatchdoor can't read this file as text. Open it in another program and save it as UTF-8.",
      ),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /retry|try again/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Go to notes" }),
    ).toBeInTheDocument();
  });

  it("asks again on Try again once the server is back (#845)", async () => {
    let away = true;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (away) throw new TypeError("Failed to fetch");
      return jsonResponse({ code: "x", message: "answered now" }, 503);
    });

    renderNote("vault-1");

    expect(
      await screen.findByText(/^Could not reach the Hatchdoor server\./),
    ).toBeInTheDocument();
    away = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    // Not yet answered is not "gone".
    expect(
      screen.queryByText("This note no longer exists."),
    ).not.toBeInTheDocument();
    expect(await screen.findByText("answered now")).toBeInTheDocument();
  });

  it("says a missing folder in the words of the Vault's own condition (#845)", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      jsonResponse(
        {
          code: "vault_read_unavailable",
          message:
            "Vault is unavailable: Vault path '/srv/notes' is unavailable: (os error 2)",
          retryable: true,
        },
        503,
      ),
    );
    const missing = {
      ...unavailableVault("Gone"),
      source: { type: "local" as const, path: "/srv/notes" },
      activation_error: {
        code: "vault_path_unavailable",
        message: "Vault path '/srv/notes' is unavailable: (os error 2)",
        retryable: true,
      },
    };

    renderNote(missing.vault_id, { vaults: [missing] });

    expect(
      await screen.findByText(
        /^Hatchdoor can't find this Vault's folder: \/srv\/notes\./,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/os error/)).not.toBeInTheDocument();
  });
});

describe("NotePage and a folder the server has to look at again (#867)", () => {
  const RAW = "Could not read Vault 1: its folder can't be read";
  const SENTENCE = /^Hatchdoor can't find this Vault's folder: \/srv\/notes\./;
  const active = healthyVault("Gone", {
    source: { type: "local", path: "/srv/notes" },
  });
  const missing: VaultSummary = {
    ...unavailableVault("Gone"),
    vault_id: active.vault_id,
    source: active.source,
    activation_error: {
      code: "vault_path_unavailable",
      message: "Vault path '/srv/notes' is unavailable: (os error 2)",
      retryable: true,
    },
  };

  /** The page fed by the real Vault collection, as the app does it. */
  function Page() {
    const { vaults, demoMode, revision } = useVaultCollection();
    return (
      <NotePage
        onActiveNoteChange={vi.fn()}
        onTagSelect={vi.fn()}
        propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
        vaultRevision={revision}
        writeEnabled={!demoMode}
        editRequestId={0}
        vaults={vaults}
        demoMode={demoMode}
      />
    );
  }

  function renderPage() {
    return render(
      <MemoryRouter initialEntries={[`/v/${active.vault_id}/n/home`]}>
        <Routes>
          <Route path="/v/:vaultId/n/:slug" element={<Page />} />
        </Routes>
      </MemoryRouter>,
    );
  }

  /** `present` is what is on disk; the server lists what it saw when it last
   * looked, which is `noticed`. Asked to look, it updates that, unless it
   * `finds` the folder readable while the note still is not. */
  function mockServer({
    present,
    noticed = present,
    finds = false,
    demoMode = false,
  }: {
    present: boolean;
    noticed?: boolean;
    finds?: boolean;
    demoMode?: boolean;
  }) {
    const server = { present, noticed, posts: [] as string[] };
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "POST" && url.includes("/api/v1/vaults/")) {
          if (url.includes("/resolve-batch")) {
            return jsonResponse({ vault_id: active.vault_id, results: [] });
          }
          server.posts.push(url);
          server.noticed = finds || server.present;
          return jsonResponse({}, server.noticed ? 202 : 409);
        }
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(
            discoveryResponse([server.noticed ? active : missing], demoMode),
          );
        }
        if (url.endsWith("/notes/home")) {
          return server.present && server.noticed
            ? jsonResponse({
                vault_id: active.vault_id,
                note: {
                  title: "Home",
                  slug: "home",
                  relative_path: "Home",
                  content: "Back again",
                  content_hash: "hash",
                  layer: null,
                },
              })
            : jsonResponse(
                {
                  code: "vault_read_unavailable",
                  message: RAW,
                  retryable: true,
                },
                503,
              );
        }
        return jsonResponse({ data: [], partial: false, participants: [] });
      },
    );
    return server;
  }

  it("has the server look at the folder before reading again on Try again", async () => {
    const server = mockServer({ present: false });
    renderPage();
    expect(await screen.findByText(SENTENCE)).toBeInTheDocument();
    expect(server.posts).toEqual([]);

    server.present = true;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));

    expect(await screen.findByText("Back again")).toBeInTheDocument();
    expect(server.posts).toEqual([expect.stringMatching(/\/refresh$/)]);
  });

  it("says a folder that has just vanished is missing, never the raw message", async () => {
    const server = mockServer({ present: false, noticed: true });
    const { container } = renderPage();
    const seen: string[] = [];
    const observer = new MutationObserver(() =>
      seen.push(container.textContent ?? ""),
    );
    observer.observe(container, { subtree: true, childList: true });

    expect(await screen.findByText(SENTENCE)).toBeInTheDocument();
    observer.disconnect();
    expect(seen.join()).not.toMatch(/os error|no longer exists/);
    expect(server.posts).toHaveLength(1);
  });

  it("shows the server's message once the folder turns out to be there", async () => {
    const server = mockServer({
      present: false,
      noticed: true,
      finds: true,
    });
    renderPage();

    expect(await screen.findByText(RAW)).toBeInTheDocument();
    // Looked at once: the look moves the revision, which reads the note
    // again, and that read must not ask once more.
    const reads = () =>
      vi
        .mocked(globalThis.fetch)
        .mock.calls.filter(([url]) => String(url).endsWith("/notes/home"))
        .length;
    const before = reads();
    await act(async () => {
      for (const source of window.__hatchdoorEventSources) {
        source.emit(
          "vault-collection-revision",
          JSON.stringify({ collection_revision: 99 }),
        );
      }
    });
    await waitFor(() => expect(reads()).toBeGreaterThan(before));
    // The answer lands, and anything it would set off is sent.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(await screen.findByText(RAW)).toBeInTheDocument();
    expect(server.posts).toHaveLength(1);
  });

  it("asks nothing of the next note's Vault over the last note's failure", async () => {
    const other = healthyVault("Other", {
      source: {
        type: "managed_git",
        repository_url: "https://git.example/other.git",
        mode: "two_way",
        poll_interval_secs: 300,
      },
    });
    const posts: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === "POST") posts.push(String(input));
        return jsonResponse(
          { code: "vault_read_unavailable", message: RAW, retryable: true },
          503,
        );
      },
    );
    render(
      <MemoryRouter initialEntries={[`/v/${active.vault_id}/n/home`]}>
        <Link to={`/v/${other.vault_id}/n/home`}>next</Link>
        <Routes>
          <Route
            path="/v/:vaultId/n/:slug"
            element={
              <NotePage
                onActiveNoteChange={vi.fn()}
                onTagSelect={vi.fn()}
                propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
                vaultRevision={null}
                writeEnabled={true}
                editRequestId={0}
                vaults={[active, other]}
              />
            }
          />
        </Routes>
      </MemoryRouter>,
    );
    expect(await screen.findByText(RAW)).toBeInTheDocument();
    expect(posts).toHaveLength(1);

    fireEvent.click(screen.getByText("next"));
    expect(await screen.findByText(RAW)).toBeInTheDocument();
    expect(posts.filter((url) => url.includes(other.vault_id))).toEqual([]);
  });

  it("does not blame the subfolder for one note that cannot be read", async () => {
    const message = "failed to read note 'home': Permission denied";
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      jsonResponse(
        { code: "vault_read_unavailable", message, retryable: true },
        503,
      ),
    );
    const refused = healthyVault("Refused", {
      source: {
        type: "managed_git",
        repository_url: "https://git.example/notes.git",
        vault_subdirectory: "notes",
        mode: "pull_only",
        poll_interval_secs: 300,
      },
      git: "unavailable",
      git_error: {
        code: "managed_git_validation_failed",
        message: "managed checkout validation failed",
        retryable: false,
      },
    });
    renderNote(refused.vault_id, { vaults: [refused] });
    expect(await screen.findByText(message)).toBeInTheDocument();
  });

  it("says a sync found the subfolder gone, and asks for another on Try again", async () => {
    // Git alone reports it: the Vault still says it is active.
    const synced = healthyVault("Gone", {
      vault_id: active.vault_id,
      source: {
        type: "managed_git",
        repository_url: "https://git.example/notes.git",
        vault_subdirectory: "notes",
        mode: "pull_only",
        poll_interval_secs: 300,
      },
      git: "unavailable",
      git_error: {
        code: "managed_git_validation_failed",
        message: "managed checkout validation failed",
        retryable: false,
      },
    });
    const posts: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === "POST") posts.push(String(input));
        return jsonResponse(
          { code: "vault_read_unavailable", message: RAW, retryable: true },
          503,
        );
      },
    );
    renderNote(synced.vault_id, { vaults: [synced] });

    const sentence =
      "This Vault's folder is not in the downloaded Git repository. Check the subfolder in this Vault's settings.";
    expect(await screen.findByText(sentence)).toBeInTheDocument();
    expect(posts).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(sentence)).toBeInTheDocument();
    expect(posts).toEqual([expect.stringMatching(/\/retry$/)]);
  });

  it("asks nothing of a demo, whose reader may not", async () => {
    const server = mockServer({
      present: false,
      noticed: true,
      demoMode: true,
    });
    renderPage();
    expect(await screen.findByText(RAW)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(RAW)).toBeInTheDocument();
    expect(server.posts).toEqual([]);
  });

  it("keeps the failure up while a later revision reads the note again", async () => {
    let release: () => void = () => {};
    let held: Promise<void> | null = null;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (held) await held;
      return jsonResponse(
        { code: "vault_read_unavailable", message: RAW, retryable: true },
        503,
      );
    });
    const { setRevision } = renderNoteAtRevision(
      missing.vault_id,
      [missing],
      1,
    );
    expect(await screen.findByText(SENTENCE)).toBeInTheDocument();

    held = new Promise((resolve) => {
      release = resolve;
    });
    setRevision(2);
    expect(screen.queryByText(/no longer exists/)).not.toBeInTheDocument();
    expect(screen.getByText(SENTENCE)).toBeInTheDocument();
    await act(async () => release());
  });
});

describe("NotePage held-draft recovery (#151)", () => {
  it("shows a dismissible notice above the note body when a held draft exists", async () => {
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
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: "vault-1",
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: "vault-1", results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    renderNote("vault-1", { vaults: [] });

    const notice = await screen.findByText(/find them in Settings/i);
    expect(notice.closest("a")).toHaveAttribute("href", "/settings");

    fireEvent.click(screen.getByRole("button", { name: "Dismiss notice" }));
    expect(
      screen.queryByText(/find them in Settings/i),
    ).not.toBeInTheDocument();
  });

  it("never shows the held-drafts notice in demo mode, even with a held draft present (#152)", async () => {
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
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: "vault-1",
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: "vault-1", results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    renderNote("vault-1", { vaults: [], demoMode: true });

    await waitFor(() => {
      expect(screen.getByText("Body")).toBeInTheDocument();
    });
    expect(
      screen.queryByText(/find them in Settings/i),
    ).not.toBeInTheDocument();
  });

  it("opens the editor with a recovered draft on ?restoreEdit=1 and strips the marker", async () => {
    const vaultId = "vault-1";
    saveNoteDraft(vaultId, "Home", {
      vaultId,
      relativePath: "Home",
      content: "recovered draft text",
      baseContentHash: "hash",
      savedAt: Date.now(),
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "Body on disk",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );

    render(
      <MemoryRouter initialEntries={[`/v/${vaultId}/n/home?restoreEdit=1`]}>
        <Routes>
          <Route
            path="/v/:vaultId/n/:slug"
            element={
              <NotePage
                onActiveNoteChange={vi.fn()}
                onTagSelect={vi.fn()}
                propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
                vaultRevision={0}
                writeEnabled={true}
                editRequestId={0}
                vaults={[]}
              />
            }
          />
        </Routes>
      </MemoryRouter>,
    );

    expect(
      await screen.findByDisplayValue("recovered draft text"),
    ).toBeInTheDocument();
    expect(screen.queryByText("Body on disk")).not.toBeInTheDocument();
  });
});

describe("NotePage crash-safe inline editing (#330)", () => {
  type Sent = { url: string; init: RequestInit };

  /**
   * The note read, the wikilink resolve, and a recording PUT handler — the
   * three requests the note page makes while an edit is in flight.
   */
  function mockVault(
    content: string,
    hash = "hash",
    vaultId = "vault-1",
    {
      refuseWrites = false,
      refusalStatus = 503,
    }: { refuseWrites?: boolean; refusalStatus?: number } = {},
  ): Sent[] {
    const sent: Sent[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "PUT") {
          sent.push({ url, init });
          if (refuseWrites) {
            return jsonResponse(
              { code: "vault_unavailable", message: "Vault is unavailable" },
              refusalStatus,
            );
          }
          return jsonResponse({
            vault_id: vaultId,
            ok: true,
            slug: "home",
            relative_path: "Home.md",
            content_hash: "hash-2",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home.md",
              content,
              content_hash: hash,
              layer: null,
            },
          });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
    return sent;
  }

  /** The open block is a CodeMirror editor, so its text lives in editor state
   * rather than in a DOM value. */
  function typeInOpenBlock(text: string): void {
    const view = EditorView.findFromDOM(screen.getByRole("textbox"));
    if (!view) {
      throw new Error("no CodeMirror view is mounted on the active block");
    }
    act(() => {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
      });
    });
  }

  it("keeps typing and its original hash when a delayed revision read lands", async () => {
    let reads = 0;
    let finishRead!: () => void;
    let disk = "Body on disk.\n";
    let diskHash = "hash";
    const writes: Array<{ content: string; expected_content_hash: string }> =
      [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      if (init?.method === "PUT") {
        const body = JSON.parse(String(init.body));
        writes.push(body);
        if (body.expected_content_hash !== diskHash) {
          return jsonResponse({ message: "changed on disk" }, 409);
        }
        disk = body.content;
        return jsonResponse({
          content_hash: "saved",
          relative_path: "Home.md",
        });
      }
      if (url.endsWith("/notes/home")) {
        reads += 1;
        if (reads === 2)
          await new Promise<void>((resolve) => {
            finishRead = resolve;
          });
        return jsonResponse({
          vault_id: "vault-1",
          note: {
            title: "Home",
            slug: "home",
            relative_path: "Home.md",
            content: disk,
            content_hash: diskHash,
            layer: null,
          },
        });
      }
      if (url.includes("/resolve-batch")) return jsonResponse({ results: [] });
      return jsonResponse({}, 404);
    });
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);
    await screen.findByRole("textbox", { name: "Note body" });
    disk = "EXTERNAL CHANGE\n";
    diskHash = "external";
    setRevision(2);
    await waitFor(() => expect(reads).toBe(2));
    fireEvent.focus(screen.getByRole("textbox", { name: "Note body" }));
    typeInOpenBlock("Body on disk. TYPED\n");
    await act(async () => finishRead());
    expect(
      screen.getByRole("textbox", { name: "Note body" }),
    ).toHaveTextContent("TYPED");
    expect(
      screen.getByText(
        /This note changed on disk while your edit was waiting to save/,
      ),
    ).toBeInTheDocument();
    await act(async () => window.dispatchEvent(new Event("pagehide")));
    expect(writes[0].expected_content_hash).toBe("hash");
    expect(disk).toBe("EXTERNAL CHANGE\n");
    expect(loadNoteDraft("vault-1", "Home.md")?.content).toContain("TYPED");
  });

  it("idle-saves one character despite an unrelated revision while focused", async () => {
    const sent = mockVault("Body\n");
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);
    const editor = await screen.findByRole("textbox", { name: "Note body" });
    fireEvent.focus(editor);
    typeInOpenBlock("Bodyx\n");
    await new Promise((resolve) => setTimeout(resolve, 500));
    setRevision(2);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(JSON.parse(String(sent[0].init.body)).content).toBe("Bodyx\n");
  });

  it("holds a refused edit across reload and a different idle save", async () => {
    const first = mockVault("Body\n", "hash", "vault-1", {
      refuseWrites: true,
      refusalStatus: 409,
    });
    const view = renderNote("vault-1", { vaults: [] });
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Refused edit\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(first).toHaveLength(1));
    await screen.findByText(/This note changed somewhere else/);
    view.unmount();
    vi.restoreAllMocks();
    const second = mockVault("Another writer's text\n", "external");
    renderNote("vault-1", { vaults: [] });
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Unrelated edit after reload\n");
    await waitFor(() => expect(second).toHaveLength(1));
    expect(listHeldDrafts().map((draft) => draft.content)).toContain(
      "Refused edit\n",
    );
    expect(
      screen.getByRole("link", { name: /find them in Settings/i }),
    ).toBeInTheDocument();
  });

  it("sends a failed inline edit again from Try again (#844)", async () => {
    mockVault("Body\n", "hash", "vault-1", { refuseWrites: true });
    renderNote("vault-1", { vaults: [] });
    await screen.findByRole("textbox", { name: "Note body" });
    const sendsAgain = withoutTimer(5_000);
    typeInOpenBlock("Kept edit\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await screen.findByText(/Your text is kept in this browser/);
    runEffects();
    expect(sendsAgain).toHaveBeenCalled();
    vi.restoreAllMocks();
    const sent = mockVault("Body\n");
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    await waitFor(() =>
      expect(
        screen.queryByText(/Hatchdoor could not reach the vault/),
      ).not.toBeInTheDocument(),
    );
  });

  it("stops warning about a refused inline edit after a successful Source save", async () => {
    mockVault("Body\n", "hash", "vault-1", { refuseWrites: true });
    renderNote("vault-1", { vaults: [] });
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Refused edit\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await screen.findByText(/Hatchdoor could not reach the vault/);
    vi.restoreAllMocks();
    const sent = mockVault("Body\n");
    fireEvent.click(screen.getByRole("button", { name: "Review" }));
    await screen.findByRole("button", { name: "Save" });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    await screen.findByRole("button", { name: "Source" });
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });

  it("does not archive ordinary typing that continues across its own save", async () => {
    mockVault("Body\n");
    const serve = vi.mocked(fetch).getMockImplementation()!;
    let finish!: () => void;
    let first = true;
    vi.mocked(fetch).mockImplementation((input, init) => {
      if (init?.method === "PUT" && first) {
        first = false;
        return new Promise<Response>((resolve) => {
          finish = () => resolve(serve(input, init));
        });
      }
      return serve(input, init);
    });
    renderNote("vault-1", { vaults: [] });
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("First edit\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    typeInOpenBlock("Second edit\n");
    await waitFor(() =>
      expect(loadNoteDraft("vault-1", "Home.md")?.content).toBe(
        "Second edit\n",
      ),
    );
    typeInOpenBlock("Third edit\n");
    await act(async () => finish());
    await waitFor(() =>
      expect(loadNoteDraft("vault-1", "Home.md")?.content).toBe("Third edit\n"),
    );
    expect(listHeldDrafts()).toEqual([]);
  });

  it("restores an unsaved inline edit from its draft after a reload", async () => {
    saveNoteDraft("vault-1", "Home.md", {
      vaultId: "vault-1",
      relativePath: "Home.md",
      content: "Body with the sentence that never saved.",
      baseContentHash: "hash",
      savedAt: Date.now(),
    });
    const sent = mockVault("Body on disk.\n");

    renderNote("vault-1", { vaults: [] });

    expect(
      await screen.findByText("Body with the sentence that never saved."),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Restored an edit that had not reached the vault yet/),
    ).toBeInTheDocument();
    // The interrupted write is finished rather than left sitting in the draft.
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(JSON.parse(String(sent[0].init.body)).content).toBe(
      "Body with the sentence that never saved.",
    );
  });

  it("leaves the body alone and points at source mode when the note moved under the draft", async () => {
    saveNoteDraft("vault-1", "Home.md", {
      vaultId: "vault-1",
      relativePath: "Home.md",
      content: "An edit based on an older version.",
      baseContentHash: "older-hash",
      savedAt: Date.now(),
    });
    const sent = mockVault("Body on disk.\n");

    renderNote("vault-1", { vaults: [] });

    expect(await screen.findByText("Body on disk.")).toBeInTheDocument();
    expect(
      screen.getByText(/the note has changed since. Use Source to review it/),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("An edit based on an older version."),
    ).not.toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("persists text typed into an open block and delivers it with keepalive when the tab closes", async () => {
    const sent = mockVault("First paragraph.\n");

    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, still being typed.");

    // Inside the idle-flush window: nothing has gone out yet, which is the
    // window a closing tab falls into.
    expect(sent).toHaveLength(0);

    const draftAtPageHide = (() => {
      let seen: string | null = null;
      act(() => {
        window.dispatchEvent(new Event("pagehide"));
        seen = loadNoteDraft("vault-1", "Home.md")?.content ?? null;
      });
      return seen as string | null;
    })();

    // Written synchronously inside the handler, before the send goes out:
    // nothing the send reports can reach a page that is already gone.
    expect(draftAtPageHide).toContain("First paragraph, still being typed.");

    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0].init.keepalive).toBe(true);
    expect(JSON.parse(String(sent[0].init.body)).content).toContain(
      "First paragraph, still being typed.",
    );
    // This page happens to survive its own pagehide, and the send is booked
    // like any other save, so the draft it no longer needs is cleared.
    await waitFor(() => expect(loadNoteDraft("vault-1", "Home.md")).toBeNull());
  });

  it("does not write a draft per keystroke, and flushes the pending one on the way out", async () => {
    mockVault("Body on disk.\n");

    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const textarea = await screen.findByRole("textbox");
    fireEvent.change(textarea, { target: { value: "Body being typed." } });

    // The write is debounced off the typing path rather than running a
    // JSON.stringify plus a synchronous setItem on every keystroke.
    expect(loadNoteDraft("vault-1", "Home.md")).toBeNull();

    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });

    expect(loadNoteDraft("vault-1", "Home.md")?.content).toBe(
      "Body being typed.",
    );
  });

  it("says so when the browser refuses to store the draft", async () => {
    mockVault("Body on disk.\n");

    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const textarea = await screen.findByRole("textbox");
    fireEvent.change(textarea, { target: { value: "Body being typed." } });

    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("quota exceeded", "QuotaExceededError");
    });
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });

    expect(
      await screen.findByText(
        /Your browser isn’t storing drafts, so saving is the only way to keep this edit\./,
      ),
    ).toBeInTheDocument();
  });

  // Undo is the third way the document changes, and it was the one that did
  // not write a draft. On a Vault that refuses the commit, the draft left on
  // disk held the pre-undo text, so the page going away restored the edit the
  // user had just taken back.
  it("autosaves an inline edit in a Vault whose sync stopped (#372)", async () => {
    const vault = syncStoppedVault("Beta");
    const sent = mockVault("First paragraph.\n", "hash", vault.vault_id);

    renderNote(vault.vault_id, { vaults: [vault] });

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, edited.");
    fireEvent.blur(screen.getByRole("textbox"));

    await waitFor(() => expect(sent).toHaveLength(1));
    expect(String(sent[0].init.body)).toContain("First paragraph, edited.");
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
  });

  it("does not put the draft back after the save that cleared it", async () => {
    const sent = mockVault("First paragraph.\n");

    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, edited.");
    fireEvent.blur(screen.getByRole("textbox"));

    await waitFor(() => expect(sent).toHaveLength(1));
    await waitFor(() => expect(loadNoteDraft("vault-1", "Home.md")).toBeNull());

    // The debounced write scheduled by that edit fires after the save landed.
    // Recreating the draft there leaves text the vault already holds sitting
    // under a hash that has moved on, and the next visit reports a held edit
    // that was in fact saved.
    await new Promise((resolve) => setTimeout(resolve, 900));
    expect(loadNoteDraft("vault-1", "Home.md")).toBeNull();
  });

  it("notices the note changed on disk even while a refused save holds the edit", async () => {
    mockVault("First paragraph.\n", "hash", "vault-1", { refuseWrites: true });
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, edited.");
    fireEvent.blur(screen.getByRole("textbox"));
    await screen.findByText("First paragraph, edited.");
    await screen.findByText(/Hatchdoor could not reach the vault/);

    // `inlineDirty` never clears on a Vault that refuses the write, so without
    // this the page would ignore every later revision for the rest of the
    // session. The edit itself is not written over: the change is flagged.
    mockVault("Rewritten elsewhere.\n", "hash-elsewhere", "vault-1", {
      refuseWrites: true,
    });
    setRevision(2);

    expect(
      await screen.findByText(
        /This note changed on disk while your edit was waiting to save/,
      ),
    ).toBeInTheDocument();
    expect(screen.getByText("First paragraph, edited.")).toBeInTheDocument();
  });

  it("does not call a held edit's note changed when another note moved the revision (#844)", async () => {
    mockVault("First paragraph.\n", "hash", "vault-1", { refuseWrites: true });
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, edited.");
    fireEvent.blur(screen.getByRole("textbox"));
    await screen.findByText(/Hatchdoor could not reach the vault/);

    // The revision moves for any note, and when the stream reconnects after
    // the very drop that failed the save. This note is as it was on disk.
    setRevision(2);
    await new Promise((resolve) => setTimeout(resolve, 100));

    expect(
      screen.queryByText(
        /This note changed on disk while your edit was waiting to save/,
      ),
    ).not.toBeInTheDocument();
    expect(screen.getByText("First paragraph, edited.")).toBeInTheDocument();
  });

  it("says Unsaved beside Save once the Source text differs from the note (#844)", async () => {
    mockVault("First paragraph.\n");
    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const source = await screen.findByRole("textbox");
    expect(screen.queryByText("Unsaved")).not.toBeInTheDocument();

    fireEvent.change(source, { target: { value: "First paragraph, more.\n" } });
    expect(await screen.findByText("Unsaved")).toBeInTheDocument();
  });

  it("does not warn in Source when another note moved the revision (#844)", async () => {
    mockVault("First paragraph.\n");
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    await screen.findByRole("textbox");

    // The revision counts every change in the collection. This note still
    // holds what the editor opened on, so there is nothing to warn about.
    setRevision(2);
    await new Promise((resolve) => setTimeout(resolve, 100));

    expect(
      screen.queryByText(/This note changed on disk while you were editing/),
    ).not.toBeInTheDocument();
  });

  it("warns in Source when the open note itself changed on disk", async () => {
    mockVault("First paragraph.\n");
    const { setRevision } = renderNoteAtRevision("vault-1", [], 1);

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    await screen.findByRole("textbox");

    mockVault("Rewritten elsewhere.\n", "hash-elsewhere");
    setRevision(2);

    expect(
      await screen.findByText(
        /This note changed on disk while you were editing/,
      ),
    ).toBeInTheDocument();
  });

  it("holds off the service-worker reload until the edit is saved", async () => {
    const sent = mockVault("First paragraph.\n");

    renderNote("vault-1", { vaults: [] });

    await screen.findByText("First paragraph.");
    expect(isAppReloadHeld()).toBe(false);

    fireEvent.click(screen.getByText("First paragraph."));
    typeInOpenBlock("First paragraph, edited.");
    expect(isAppReloadHeld()).toBe(true);

    fireEvent.blur(screen.getByRole("textbox"));
    await waitFor(() => expect(sent).toHaveLength(1));
    await waitFor(() => expect(isAppReloadHeld()).toBe(false));
  });

  it("puts the edited body back under the frontmatter in the file's own line ending", async () => {
    const sent = mockVault("---\r\ntags: [a]\r\n---\r\nBody line.\r\n");

    renderNote("vault-1", { vaults: [] });

    await screen.findByText("Body line.");
    typeInOpenBlock("Body line, edited.\nSecond line.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    const body = JSON.parse(String(sent[0].init?.body)) as { content: string };
    expect(body.content).toBe(
      "---\r\ntags: [a]\r\n---\r\nBody line, edited.\r\nSecond line.\r\n",
    );
  });

  // The full source editor keeps its text in a debounced draft, so a reload
  // between a keystroke and that write loses it just as surely (#332).
  it("holds off the service-worker reload while the source editor is open", async () => {
    const sent = mockVault("Body on disk.\n");

    renderNote("vault-1", { vaults: [] });

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const textarea = await screen.findByRole("textbox");
    fireEvent.change(textarea, { target: { value: "Body being typed." } });
    expect(isAppReloadHeld()).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    await waitFor(() => expect(isAppReloadHeld()).toBe(false));
  });
});

describe("NotePage conflict review and editing correctness (#331)", () => {
  type Sent = { url: string; init: RequestInit };
  type DiskNote = { content: string; hash: string };

  /**
   * A Vault holding `home` and `other`. Reads return whatever `disk` holds at
   * the time, so a test can move a note on disk mid-edit; a PUT answers 409
   * whenever its expected hash is not the one on disk.
   */
  function mockTwoNotes(disk: Record<string, DiskNote>): Sent[] {
    const sent: Sent[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: "vault-1", results: [] });
        }
        if (url.includes("/attachments") && init?.method === "POST") {
          sent.push({ url, init });
          return jsonResponse({
            vault_id: "vault-1",
            attachment: { relative_path: "Attachments/scan.pdf" },
          });
        }
        const slug = Object.keys(disk).find((name) =>
          url.includes(`/notes/${name}`),
        );
        if (!slug) {
          return jsonResponse({ error: "not found" }, 404);
        }
        if (url.endsWith("/links")) {
          return jsonResponse({
            vault_id: "vault-1",
            outgoing: [],
            backlinks: [],
          });
        }
        if (init?.method === "PUT") {
          sent.push({ url, init });
          const body = JSON.parse(String(init.body)) as {
            content: string;
            expected_content_hash?: string;
          };
          if (
            body.expected_content_hash &&
            body.expected_content_hash !== disk[slug].hash
          ) {
            return jsonResponse({ error: "changed on disk" }, 409);
          }
          disk[slug] = { content: body.content, hash: `${slug}-saved` };
          return jsonResponse({
            vault_id: "vault-1",
            ok: true,
            slug,
            relative_path: `${slug}.md`,
            content_hash: disk[slug].hash,
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }
        return jsonResponse({
          vault_id: "vault-1",
          note: {
            title: slug,
            slug,
            relative_path: `${slug}.md`,
            content: disk[slug].content,
            content_hash: disk[slug].hash,
            layer: null,
          },
        });
      },
    );
    return sent;
  }

  function renderWithNav(extra?: React.ReactNode) {
    return render(
      <MemoryRouter initialEntries={["/v/vault-1/n/home"]}>
        <Link to="/v/vault-1/n/other">Go to other</Link>
        {extra}
        <Routes>
          <Route
            path="/v/:vaultId/n/:slug"
            element={
              <NotePage
                onActiveNoteChange={vi.fn()}
                onTagSelect={vi.fn()}
                propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
                vaultRevision={null}
                writeEnabled={true}
                editRequestId={0}
                vaults={[]}
              />
            }
          />
        </Routes>
      </MemoryRouter>,
    );
  }

  function openBlock(): HTMLElement {
    const block = document.querySelector<HTMLElement>(
      ".live-editor .cm-content",
    );
    if (!block) {
      throw new Error("no live editor is mounted");
    }
    return block;
  }

  function typeInOpenBlock(text: string): void {
    const view = EditorView.findFromDOM(openBlock());
    if (!view) {
      throw new Error("no CodeMirror view is mounted on the active block");
    }
    act(() => {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
      });
    });
  }

  it("saves the next note against its own hash after the previous save was refused", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    renderWithNav();
    await screen.findByRole("textbox", { name: "Note body" });
    disk.home = { content: "External change\n", hash: "home-2" };
    typeInOpenBlock("Refused home edit\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await screen.findByText(/This note changed somewhere else/);
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
    typeInOpenBlock("Other body, edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(JSON.parse(String(sent[1].init.body)).expected_content_hash).toBe(
      "other-1",
    );
    await waitFor(() =>
      expect(disk.other.content).toBe("Other body, edited.\n"),
    );
    expect(loadNoteDraft("vault-1", "home.md")?.content).toBe(
      "Refused home edit\n",
    );
  });

  /** Holds home's next autosave until the test releases it, answering it
   * from the disk as it stands then (`refuse` makes it a 409). */
  function holdHomeSave(
    disk: Record<string, { content: string; hash: string }>,
  ) {
    const fetchMock = vi.mocked(globalThis.fetch);
    const realImpl = fetchMock.getMockImplementation()!;
    const held: { release: (refuse: boolean) => void; sent: boolean } = {
      release: () => {},
      sent: false,
    };
    fetchMock.mockImplementation(async (input, init) => {
      if (
        init?.method === "PUT" &&
        String(input).includes("/notes/home") &&
        !held.sent
      ) {
        held.sent = true;
        const refuse = await new Promise<boolean>((resolve) => {
          held.release = resolve;
        });
        if (refuse) disk.home = { content: "Elsewhere\n", hash: "home-2" };
      }
      return realImpl(input, init);
    });
    return held;
  }

  async function leaveHomeMidSave(
    disk: Record<string, { content: string; hash: string }>,
  ) {
    const held = holdHomeSave(disk);
    renderWithNav();
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    return held;
  }

  for (const refuse of [false, true]) {
    it(`saves the next note normally after a late ${refuse ? "refused" : "successful"} save of the one just left (#658)`, async () => {
      const disk = {
        home: { content: "Home body.\n", hash: "home-1" },
        other: { content: "Other body.\n", hash: "other-1" },
      };
      const sent = mockTwoNotes(disk);
      const held = await leaveHomeMidSave(disk);
      await act(async () => held.release(refuse));

      typeInOpenBlock("Other edited.\n");
      fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
      await waitFor(() =>
        expect(
          sent.filter((entry) => entry.url.includes("/notes/other")),
        ).toHaveLength(1),
      );
      const otherPut = sent.find((entry) =>
        entry.url.includes("/notes/other"),
      )!;
      expect(JSON.parse(String(otherPut.init.body)).expected_content_hash).toBe(
        "other-1",
      );
      await waitFor(() => expect(disk.other.content).toBe("Other edited.\n"));
      expect(
        screen.queryByText(/This note changed somewhere else/),
      ).not.toBeInTheDocument();
      expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
      // The late reply is still booked for the note it was for.
      expect(loadNoteDraft("vault-1", "home.md")?.content).toBe(
        refuse ? "Home edited.\n" : undefined,
      );
      expect(disk.home.content).toBe(refuse ? "Elsewhere\n" : "Home edited.\n");
    });
  }

  it("does not book a late refusal from an earlier visit against a return to the same note (#658)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const held = holdHomeSave(disk);
    renderWithNav(<Link to="/v/vault-1/n/home">Back home</Link>);
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText("Home edited.");

    await act(async () => held.release(true));

    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
  });

  /** Like `holdHomeSave`, but every later save of home waits for the held
   * one, as a server applies writes in the order they arrive (#803). */
  function holdHomeSaveInOrder(
    disk: Record<string, { content: string; hash: string }>,
  ) {
    const fetchMock = vi.mocked(globalThis.fetch);
    const realImpl = fetchMock.getMockImplementation()!;
    const held: { release: () => void; sent: boolean } = {
      release: () => {},
      sent: false,
    };
    let first: Promise<unknown> = Promise.resolve();
    let homeSaves = 0;
    fetchMock.mockImplementation(async (input, init) => {
      if (init?.method === "PUT" && String(input).includes("/notes/home")) {
        homeSaves += 1;
        if (!held.sent) {
          held.sent = true;
          const answered = new Promise<void>((resolve) => {
            held.release = resolve;
          }).then(() => realImpl(input, init));
          first = answered;
          return answered;
        }
        await first;
        // Each write moves the hash, as a real Vault's does.
        const response = await realImpl(input, init);
        if (response.ok) disk.home.hash = `home-saved-${homeSaves}`;
        return response;
      }
      return realImpl(input, init);
    });
    return held;
  }

  function homePutBodies(sent: Sent[]) {
    return sent
      .filter((entry) => entry.url.includes("/notes/home"))
      .map((entry) => JSON.parse(String(entry.init.body)));
  }

  async function returnHomeMidSave(
    disk: Record<string, { content: string; hash: string }>,
  ) {
    const held = holdHomeSaveInOrder(disk);
    renderWithNav(<Link to="/v/vault-1/n/home">Back home</Link>);
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText("Home edited.");
    return held;
  }

  it("takes over a save still out when returning to the same note (#803)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    const held = await returnHomeMidSave(disk);

    await act(async () => held.release());
    await waitFor(() =>
      expect(screen.queryByText("Saving")).not.toBeInTheDocument(),
    );
    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(disk.home.content).toBe("Home edited.\n");

    // Saving is still on, against the hash the first save produced.
    typeInOpenBlock("Home edited again.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(disk.home.content).toBe("Home edited again.\n"));
    const homePuts = homePutBodies(sent);
    expect(homePuts.map((body) => body.content)).toEqual([
      "Home edited.\n",
      "Home edited again.\n",
    ]);
    expect(homePuts[1].expected_content_hash).toBe("home-saved");
    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
  });

  it("writes a newer edit made on the return after the save still out (#803)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    const held = await returnHomeMidSave(disk);
    typeInOpenBlock("Home edited on return.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));

    await act(async () => held.release());
    await waitFor(() =>
      expect(disk.home.content).toBe("Home edited on return.\n"),
    );
    const homePuts = homePutBodies(sent);
    expect(homePuts).toHaveLength(2);
    expect(homePuts[1]).toMatchObject({
      content: "Home edited on return.\n",
      expected_content_hash: "home-saved",
    });
    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
  });

  it("keeps the save still out when the return could not restore its edit (#803)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    // Site data blocked: no draft is written, so the return shows the note as
    // read, without the edit its first save carries.
    const setItem = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key: string,
      value: string,
    ) {
      if (key.startsWith("hatchdoor:draft:")) {
        throw new DOMException("blocked", "SecurityError");
      }
      setItem.call(this, key, value);
    });
    const held = holdHomeSaveInOrder(disk);
    renderWithNav(<Link to="/v/vault-1/n/home">Back home</Link>);
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText("Home body.");

    typeInOpenBlock("Home typed afresh.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await act(async () => held.release());

    // The first save's edit is not written over: the return is told instead.
    await screen.findByText(/This note changed somewhere else/);
    expect(disk.home.content).toBe("Home edited.\n");
  });

  it("takes over a save still out when returning from a page that is not a note (#807)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    const held = holdHomeSaveInOrder(disk);
    // No route matches Settings here, so going there unmounts the page, as
    // the app's own Settings route does.
    renderWithNav(
      <>
        <Link to="/settings">Settings</Link>
        <Link to="/v/vault-1/n/home">Back home</Link>
      </>,
    );
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Settings" }));
    await waitFor(() =>
      expect(
        screen.queryByRole("textbox", { name: "Note body" }),
      ).not.toBeInTheDocument(),
    );
    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText("Home edited.");

    await act(async () => held.release());
    await waitFor(() =>
      expect(screen.queryByText("Saving")).not.toBeInTheDocument(),
    );
    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("Not saving")).not.toBeInTheDocument();
    expect(disk.home.content).toBe("Home edited.\n");

    typeInOpenBlock("Home edited again.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(disk.home.content).toBe("Home edited again.\n"));
    const homePuts = homePutBodies(sent);
    expect(homePuts.map((body) => body.content)).toEqual([
      "Home edited.\n",
      "Home edited again.\n",
    ]);
    expect(homePuts[1].expected_content_hash).toBe("home-saved");
  });

  it("keeps a replacement draft when a save answers in Settings (#940)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const held = holdHomeSave(disk);
    renderWithNav(<Link to="/settings">Settings</Link>);
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    fireEvent.click(screen.getByRole("link", { name: "Settings" }));
    const replacement = {
      ...loadNoteDraft("vault-1", "home.md")!,
      writer: { tab: "another", visit: 2 },
      baseContentHash: "home-0",
    };
    saveNoteDraft("vault-1", "home.md", replacement);
    await act(async () => held.release(false));
    expect(disk.home.content).toBe("Home edited.\n");
    expect(loadNoteDraft("vault-1", "home.md")).toEqual(replacement);
  });

  /** Home's first save goes out and is held; more typing queues behind it;
   * then the page moves to other before that save comes back (#695). */
  async function leaveHomeWithNewerEdit(
    disk: Record<string, { content: string; hash: string }>,
  ) {
    const held = holdHomeSave(disk);
    renderWithNav(<Link to="/v/vault-1/n/home">Back home</Link>);
    await screen.findByRole("textbox", { name: "Note body" });
    typeInOpenBlock("Home edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(held.sent).toBe(true));
    typeInOpenBlock("Home edited twice.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    await screen.findByText("Other body.");
    return held;
  }

  it("finishes the queued edit after a late save of the note just left (#695)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const held = await leaveHomeWithNewerEdit(disk);
    expect(loadNoteDraft("vault-1", "home.md")?.baseContentHash).toBe("home-1");

    await act(async () => held.release(false));
    await waitFor(() => expect(disk.home.content).toBe("Home edited twice.\n"));
    expect(loadNoteDraft("vault-1", "home.md")).toBeNull();

    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText("Home edited twice.");
    expect(screen.queryByText(/has changed since/)).not.toBeInTheDocument();
  });

  it("leaves a held edit of the note just left on its own base when it is not the one the late save was sent against (#695)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const held = await leaveHomeWithNewerEdit(disk);
    // Another tab held an edit of home made against an older version.
    saveNoteDraft("vault-1", "home.md", {
      vaultId: "vault-1",
      relativePath: "home.md",
      content: "Edit from another tab.\n",
      baseContentHash: "home-0",
      writer: { tab: "another", visit: 1 },
      savedAt: Date.now(),
    });

    expect(listHeldDrafts().map((draft) => draft.content)).toContain(
      "Home edited twice.\n",
    );
    await act(async () => held.release(false));
    await waitFor(() => expect(disk.home.content).toBe("Home edited twice.\n"));
    expect(loadNoteDraft("vault-1", "home.md")?.baseContentHash).toBe("home-0");
    expect(listHeldDrafts().map((draft) => draft.content)).not.toContain(
      "Home edited twice.\n",
    );

    fireEvent.click(screen.getByRole("link", { name: "Back home" }));
    await screen.findByText(/has changed since/);
  });

  it("does not move this visit's own held edit of the note just left when its base is not the hash the late save replaced (#695)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const held = await leaveHomeWithNewerEdit(disk);
    // The very copy this visit wrote, text and time unchanged, but on a base
    // the held save was not sent against.
    const own = loadNoteDraft("vault-1", "home.md")!;
    saveNoteDraft("vault-1", "home.md", { ...own, baseContentHash: "home-0" });

    await act(async () => held.release(false));
    await waitFor(() => expect(disk.home.content).toBe("Home edited twice.\n"));
    expect(loadNoteDraft("vault-1", "home.md")).toMatchObject({
      content: "Home edited twice.\n",
      baseContentHash: "home-0",
    });
  });

  it("never sends an edit made in the next note through the save of the one just left (#658)", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    const held = await leaveHomeMidSave(disk);

    // Typed and committed in other while home's save is still out.
    typeInOpenBlock("Other edited.\n");
    fireEvent.blur(screen.getByRole("textbox", { name: "Note body" }));
    await waitFor(() => expect(disk.other.content).toBe("Other edited.\n"));
    await act(async () => held.release(false));

    await waitFor(() => expect(disk.home.content).toBe("Home edited.\n"));
    const homeBodies = sent
      .filter((entry) => entry.url.includes("/notes/home"))
      .map((entry) => JSON.parse(String(entry.init.body)).content);
    expect(homeBodies).toEqual(["Home edited.\n"]);
    const otherPut = sent.find((entry) => entry.url.includes("/notes/other"))!;
    expect(JSON.parse(String(otherPut.init.body)).expected_content_hash).toBe(
      "other-1",
    );
    expect(
      screen.queryByText(/This note changed somewhere else/),
    ).not.toBeInTheDocument();
  });

  it("drops the conflict review when the user navigates to another note", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    renderWithNav();

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByRole("textbox"), {
      target: { value: "Home body, edited here.\n" },
    });
    // Someone else writes the note while the editor is open.
    disk.home = { content: "Home body, edited elsewhere.\n", hash: "home-2" };
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByRole("region", { name: "Conflict review" }),
    ).toBeInTheDocument();

    // Leave without resolving it. The editor for the other note must not
    // inherit a review of home's disk version against other's text.
    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    expect(await screen.findByText("Other body.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByRole("textbox");
    expect(
      screen.queryByRole("region", { name: "Conflict review" }),
    ).not.toBeInTheDocument();

    // And nothing ever wrote home's slug with other's text.
    const puts = sent.filter((entry) => entry.init.method === "PUT");
    expect(puts).toHaveLength(1);
    expect(disk.home.content).toBe("Home body, edited elsewhere.\n");
  });

  it("drops a conflict fetch that lands after the user has left the note", async () => {
    const disk = {
      home: { content: "Home body.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    mockTwoNotes(disk);
    const fetchMock = vi.mocked(globalThis.fetch);
    const realImpl = fetchMock.getMockImplementation()!;
    let releaseConflictRead: () => void = () => {};
    let putSeen = false;
    fetchMock.mockImplementation(async (input, init) => {
      const url = String(input);
      if (init?.method === "PUT") {
        putSeen = true;
      } else if (putSeen && url.endsWith("/notes/home")) {
        // Hold the disk read that follows the 409 until the user has moved on.
        putSeen = false;
        await new Promise<void>((resolve) => {
          releaseConflictRead = resolve;
        });
      }
      return realImpl(input, init);
    });
    renderWithNav();

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByRole("textbox"), {
      target: { value: "Home body, edited here.\n" },
    });
    disk.home = { content: "Home body, edited elsewhere.\n", hash: "home-2" };
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(putSeen).toBe(false));

    fireEvent.click(screen.getByRole("link", { name: "Go to other" }));
    expect(await screen.findByText("Other body.")).toBeInTheDocument();
    await act(async () => {
      releaseConflictRead();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByRole("textbox");
    expect(
      screen.queryByRole("region", { name: "Conflict review" }),
    ).not.toBeInTheDocument();
  });

  it("keeps an older refused draft available after an unrelated inline save", async () => {
    // A source-mode draft left behind against a version that has since moved.
    saveNoteDraft("vault-1", "home.md", {
      vaultId: "vault-1",
      relativePath: "home.md",
      content: "An old source-mode draft.",
      baseContentHash: "home-0",
      savedAt: Date.now() - 60_000,
    });
    const disk = {
      home: { content: "First paragraph.\n", hash: "home-1" },
      other: { content: "Other body.\n", hash: "other-1" },
    };
    const sent = mockTwoNotes(disk);
    renderWithNav();

    fireEvent.click(await screen.findByText("First paragraph."));
    typeInOpenBlock("First paragraph, saved inline.");
    fireEvent.blur(screen.getByRole("textbox"));
    await waitFor(() => expect(sent).toHaveLength(1));
    await waitFor(() =>
      expect(disk.home.content).toBe("First paragraph, saved inline."),
    );
    // The page hears of the save a moment after the server has it.
    await screen.findByText(/^Saved /);

    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    const textarea = (await screen.findByRole(
      "textbox",
    )) as HTMLTextAreaElement;
    expect(textarea.value).toBe("An old source-mode draft.");
    expect(screen.getByText(/Restored an earlier draft/)).toBeInTheDocument();
  });

  // Found in the live pass for #331: the history for the note just opened was
  // seeded while the page still held the previous note, so undoing the first
  // edit there wrote the previous note's whole text over this one.
});

describe("NotePage body before links (#361)", () => {
  function deferred<T>() {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((done) => {
      resolve = done;
    });
    return { promise, resolve };
  }

  function mockHeldLinks(links: Promise<Response>) {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/notes/home/links")) {
          return links;
        }
        if (url.endsWith("/notes/home")) {
          return jsonResponse({
            vault_id: "vault-1",
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content: "The body arrives first.",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: "vault-1", results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
  }

  it("renders the note body while its links read is still open, then fills in the links", async () => {
    const links = deferred<Response>();
    mockHeldLinks(links.promise);

    renderNote("vault-1");

    expect(
      await screen.findByText("The body arrives first."),
    ).toBeInTheDocument();
    expect(screen.queryByLabelText("Note links")).not.toBeInTheDocument();

    links.resolve(
      jsonResponse({
        vault_id: "vault-1",
        outgoing: [],
        backlinks: [
          {
            vault_id: "vault-1",
            link: {
              title: "Elsewhere",
              slug: "elsewhere",
              relative_path: "Elsewhere",
              layer: null,
            },
          },
        ],
      }),
    );

    expect(await screen.findByLabelText("Note links")).toBeInTheDocument();
    expect(screen.getByText("Elsewhere")).toBeInTheDocument();
  });

  it("keeps the body on screen when the links read fails", async () => {
    const links = deferred<Response>();
    mockHeldLinks(links.promise);

    renderNote("vault-1");
    expect(
      await screen.findByText("The body arrives first."),
    ).toBeInTheDocument();

    await act(async () => {
      links.resolve(jsonResponse({ error: "boom" }, 500));
      await links.promise;
    });

    expect(screen.getByText("The body arrives first.")).toBeInTheDocument();
    expect(screen.queryByLabelText("Note links")).not.toBeInTheDocument();
  });
});

describe("NotePage reading chrome (#530)", () => {
  async function atPhoneWidth(run: () => Promise<void>) {
    const original = window.matchMedia;
    window.matchMedia = ((query: string) => ({
      matches: query.includes("920"),
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    })) as unknown as typeof window.matchMedia;
    try {
      await run();
    } finally {
      window.matchMedia = original;
    }
  }

  function mockNote(
    vaultId: string,
    resolveBatch: () => Promise<Response>,
    extra = "",
  ) {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home/links")) {
          return jsonResponse({
            vault_id: vaultId,
            outgoing: [],
            backlinks: [],
          });
        }
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home",
              content:
                "---\ntags: [a]\n---\n\n# Home\n\nBody\n\n## Role\n" + extra,
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return resolveBatch();
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
  }

  it("never flashes the line-mapping notice while wikilinks are still resolving", async () => {
    const vaultId = "vault-1";
    mockNote(vaultId, () => new Promise(() => {}));
    renderNote(vaultId);
    await screen.findByRole("heading", { level: 2, name: "Home" });
    expect(
      screen.queryByText(/source and rendered lines don.t line up/),
    ).not.toBeInTheDocument();
  });

  it("tracks repeated headings in both directions and includes a short last section", async () => {
    mockNote(
      "vault-1",
      async () => jsonResponse({ vault_id: "vault-1", results: [] }),
      "\n### Role\n\n## Role 2\n\n## Root\n\n## End",
    );
    const { container: pane } = renderNote("vault-1", { writeEnabled: false });
    pane.className = "note-pane";
    pane.id = "root";
    Object.defineProperties(pane, {
      clientHeight: { value: 400 },
      scrollHeight: { value: 1000 },
    });
    const toc = await screen.findByRole("navigation", {
      name: "Table of contents",
    });
    const rows = toc.querySelectorAll("button");
    await screen.findByRole("heading", { name: "End" });
    vi.spyOn(
      HTMLHeadingElement.prototype,
      "getBoundingClientRect",
    ).mockImplementation(function (this: HTMLHeadingElement) {
      const index = [...pane.querySelectorAll(".note-body :is(h2,h3)")].indexOf(
        this,
      );
      return new DOMRect(
        0,
        [100, 300, 400, 500, 900][index] - pane.scrollTop,
        100,
        24,
      );
    });
    const check = async (top: number, index: number) => {
      fireEvent.scroll(pane, { target: { scrollTop: top } });
      await waitFor(() =>
        expect([...toc.querySelectorAll('[aria-current="location"]')]).toEqual(
          index < 0 ? [] : [rows[index]],
        ),
      );
    };
    vi.spyOn(toc, "getBoundingClientRect").mockReturnValue(
      new DOMRect(0, 0, 180, 100),
    );
    vi.spyOn(rows[1], "getBoundingClientRect").mockReturnValue(
      new DOMRect(0, 120, 180, 30),
    );
    await check(100, 0);
    await check(310, 1);
    expect(toc.scrollTop).toBe(50);
    toc.scrollTop = 0;
    fireEvent.scroll(toc);
    fireEvent.scroll(pane, { target: { scrollTop: 320 } });
    await new Promise(requestAnimationFrame);
    expect(toc.scrollTop).toBe(0);
    await check(400, 2);
    expect(
      pane.querySelector(".note-toc-mobile [aria-current]"),
    ).toHaveTextContent("Role 2");
    await check(500, 3);
    await check(600, 4);
    await check(200, 0);
    await check(0, -1);
    const first = screen.getByRole("heading", { name: "Role", level: 2 });
    first.style.scrollMarginTop = "80px";
    first.scrollIntoView = () => {
      fireEvent.scroll(pane, { target: { scrollTop: 20 } });
    };
    fireEvent.click(rows[0]);
    await waitFor(() =>
      expect(rows[0]).toHaveAttribute("aria-current", "location"),
    );
    expect(pane.scrollTop).toBe(20);
    await check(0, -1);
    await check(20, -1);
    await new Promise(requestAnimationFrame);
    expect(toc.querySelector("[aria-current]")).toBeNull();
    // At the landing position the browser has no distance to scroll.
    first.scrollIntoView = vi.fn();
    fireEvent.click(rows[0]);
    await waitFor(() =>
      expect(rows[0]).toHaveAttribute("aria-current", "location"),
    );
  });

  it("tracks editor lines away from the caret as headings change", async () => {
    mockNote("vault-1", async () =>
      jsonResponse({ vault_id: "vault-1", results: [] }),
    );
    const { container: pane } = renderNote("vault-1");
    pane.className = "note-pane";
    const view = EditorView.findFromDOM(await screen.findByRole("textbox"))!;
    const toc = screen.getByRole("navigation", { name: "Table of contents" });
    const lastLine = () => view.state.doc.line(view.state.doc.lines - 1);
    vi.spyOn(view, "lineBlockAtHeight").mockImplementation(() =>
      view.lineBlockAt(lastLine().from),
    );
    fireEvent.scroll(pane);
    const current = () =>
      toc.querySelector('[aria-current="location"]')?.textContent;
    await waitFor(() => expect(current()).toBe("Role"));
    function replace(text: string) {
      const { from, to } = lastLine();
      act(() => view.dispatch({ changes: { from, to, insert: text } }));
    }
    replace("## New");
    await waitFor(() => expect(current()).toBe("New"));
    replace("## New\n### Next");
    await waitFor(() => expect(current()).toBe("Next"));
    replace("Text");
    await waitFor(() => expect(current()).toBe("New"));
    expect(view.state.selection.main.head).toBe(0);
  });

  it("draws the title once and lists only the headings under it", async () => {
    const vaultId = "vault-1";
    mockNote(vaultId, async () =>
      jsonResponse({ vault_id: vaultId, results: [] }),
    );
    renderNote(vaultId);
    await screen.findByRole("heading", { level: 2, name: "Home" });
    // The rendered page is the reading view; the editor is the default.
    fireEvent.click(await screen.findByRole("button", { name: "Reading" }));
    await waitFor(() =>
      expect(
        screen.getByRole("heading", { level: 2, name: "Role" }),
      ).toBeVisible(),
    );
    const bodyTitle = document.querySelector(".note-body h1");
    expect(bodyTitle).toHaveAttribute("hidden");
    const toc = screen.getByRole("navigation", { name: "Table of contents" });
    expect(toc).toHaveTextContent("Role");
    expect(toc).not.toHaveTextContent("Home");
  });

  it("remembers the phone's Properties fold under its own key", async () => {
    const vaultId = "vault-1";
    await atPhoneWidth(async () => {
      mockNote(vaultId, async () =>
        jsonResponse({ vault_id: vaultId, results: [] }),
      );
      renderNote(vaultId);
      await screen.findByRole("heading", { level: 2, name: "Home" });
      fireEvent.click(screen.getByRole("button", { name: "Properties" }));
      expect(
        window.localStorage.getItem(`${NOTE_PROPERTIES_COLLAPSED_KEY}.mobile`),
      ).toBe("0");
      expect(
        window.localStorage.getItem(NOTE_PROPERTIES_COLLAPSED_KEY),
      ).toBeNull();
    });
  });

  it("shows the Source button's shortcut hint on desktop", async () => {
    const vaultId = "vault-1";
    mockNote(vaultId, async () =>
      jsonResponse({ vault_id: vaultId, results: [] }),
    );

    renderNote(vaultId);

    // Editable in place: a click puts the caret in the note and E types
    // there, so the hint would promise a key that does something else (#844).
    const edit = await screen.findByRole("button", { name: "Source" });
    expect(edit.querySelector(".shortcut-hint")).toBeNull();

    // The Reading view takes no typing, so the key always works there.
    fireEvent.click(screen.getByRole("button", { name: "Reading" }));
    await waitFor(() =>
      expect(
        screen
          .getByRole("button", { name: "Source" })
          .querySelector(".shortcut-hint"),
      ).toHaveTextContent("E"),
    );
  });

  it("says Read-only where the view switch would be, on a Vault that takes no writes (#844)", async () => {
    const vaultId = "vault-1";
    mockNote(vaultId, async () =>
      jsonResponse({ vault_id: vaultId, results: [] }),
    );

    renderNote(vaultId, { writeEnabled: false, readOnlyVault: true });

    expect(await screen.findByText("Read-only")).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "View" })).toBeNull();
  });

  it("names all three views in one switch and presses the one showing (#844)", async () => {
    const vaultId = "vault-1";
    mockNote(vaultId, async () =>
      jsonResponse({ vault_id: vaultId, results: [] }),
    );

    renderNote(vaultId);

    const group = await screen.findByRole("group", { name: "View" });
    expect(
      within(group)
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual(["Editing", "Reading", "Source"]);
    const editing = within(group).getByRole("button", { name: "Editing" });
    const reading = within(group).getByRole("button", { name: "Reading" });
    expect(editing).toHaveAttribute("aria-pressed", "true");
    expect(reading).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(reading);
    await waitFor(() =>
      expect(reading).toHaveAttribute("aria-pressed", "true"),
    );
    expect(editing).toHaveAttribute("aria-pressed", "false");

    // Pressing the view that is showing keeps it: it used to flip back.
    fireEvent.click(reading);
    expect(reading).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(editing);
    await waitFor(() =>
      expect(editing).toHaveAttribute("aria-pressed", "true"),
    );
  });

  it("leaves the shortcut hint off the Source button on a phone", async () => {
    const vaultId = "vault-1";
    await atPhoneWidth(async () => {
      mockNote(vaultId, async () =>
        jsonResponse({ vault_id: vaultId, results: [] }),
      );

      renderNote(vaultId);

      const edit = await screen.findByRole("button", { name: "Source" });
      expect(edit.querySelector(".shortcut-hint")).toBeNull();
      expect(edit).toHaveTextContent(/^Source$/);
    });
  });
});

/** Shows the current history entry's router state. */
function RouterStateProbe() {
  return (
    <span data-testid="router-state">
      {JSON.stringify(useLocation().state ?? null)}
    </span>
  );
}

describe("NotePage keeps its note when the slug moves (#627)", () => {
  type Sent = { url: string; init: RequestInit };
  type Disk = { relativePath: string; content: string; hash: string };

  /** Serves whichever note currently holds slug `plan`, the way the server
   * does once a same-named note earlier in path order takes it over, and
   * refuses a write whose expected path no longer matches. `elsewhere` maps
   * every other note's path to its slug, for the page's lookup of where the
   * note it opened is now. */
  function mockSlug(
    holder: { current: Disk },
    elsewhere: Record<string, string> = { "z/Plan": "plan-2" },
  ): Sent[] {
    const sent: Sent[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/resolve-batch")) {
          const body = JSON.parse(String(init?.body)) as {
            note_link_targets?: string[];
          };
          return jsonResponse({
            vault_id: "vault-1",
            results: [],
            note_link_results: (body.note_link_targets ?? []).map((target) => {
              const path = decodeURIComponent(target.slice(1, -3));
              return {
                target,
                slug:
                  path === holder.current.relativePath
                    ? "plan"
                    : (elsewhere[path] ?? null),
                archived: false,
              };
            }),
          });
        }
        if (url.endsWith("/links")) {
          return jsonResponse({
            vault_id: "vault-1",
            outgoing: [],
            backlinks: [],
          });
        }
        if (init?.method === "PUT") {
          sent.push({ url, init });
          const body = JSON.parse(String(init.body)) as {
            content: string;
            expected_relative_path?: string;
          };
          if (body.expected_relative_path !== holder.current.relativePath) {
            return jsonResponse(
              { code: "note_moved", message: "moved", retryable: false },
              409,
            );
          }
          holder.current = { ...holder.current, content: body.content };
          return jsonResponse({
            vault_id: "vault-1",
            ok: true,
            slug: "plan",
            relative_path: holder.current.relativePath,
            content_hash: "saved",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }
        if (url.includes("/notes/plan")) {
          return jsonResponse({
            vault_id: "vault-1",
            note: {
              title: "Plan",
              slug: "plan",
              relative_path: holder.current.relativePath,
              content: holder.current.content,
              content_hash: holder.current.hash,
              layer: null,
            },
          });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
    return sent;
  }

  const zPlan = { vault_id: "vault-1", title: "Plan", slug: "plan-2" };
  const candidates = [{ ...zPlan, relativePath: "z/Plan.md" }];

  function renderPlan(
    revision: number,
    initialCandidates = candidates,
    routerState?: unknown,
  ) {
    const tree = (
      vaultRevision: number,
      noteCandidates = initialCandidates,
    ) => (
      <MemoryRouter
        initialEntries={[{ pathname: "/v/vault-1/n/plan", state: routerState }]}
      >
        <Routes>
          <Route
            path="/v/:vaultId/n/:slug"
            element={
              <NotePage
                onActiveNoteChange={vi.fn()}
                onTagSelect={vi.fn()}
                propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
                vaultRevision={vaultRevision}
                writeEnabled={true}
                editRequestId={0}
                vaults={[]}
                noteCandidates={noteCandidates as never}
              />
            }
          />
        </Routes>
        <Link
          to="/v/vault-1/n/plan"
          state={{ movedFrom: "z/Plan", movedTo: "b/Plan" }}
        >
          hand-off
        </Link>
        <RouterStateProbe />
      </MemoryRouter>
    );
    const view = render(tree(revision));
    return {
      setRevision: (next: number, nextCandidates = initialCandidates) =>
        view.rerender(tree(next, nextCandidates)),
    };
  }

  function typeInEditor(text: string): void {
    const view = EditorView.findFromDOM(screen.getByRole("textbox"));
    if (!view) {
      throw new Error("no CodeMirror view is mounted");
    }
    act(() => {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
      });
    });
  }

  it("refuses to save into the note that took the slug, with the same content", async () => {
    const holder = {
      current: { relativePath: "z/Plan", content: "body\n", hash: "same" },
    };
    const sent = mockSlug(holder);
    renderPlan(1);

    fireEvent.click(await screen.findByText("body"));
    // `a/Plan` appears with identical text and takes the slug over.
    holder.current = {
      relativePath: "a/Plan",
      content: "body\n",
      hash: "same",
    };
    typeInEditor("typed in z");
    fireEvent.blur(screen.getByRole("textbox"));

    await waitFor(() => expect(sent).toHaveLength(1));
    expect(JSON.parse(String(sent[0].init.body))).toMatchObject({
      expected_relative_path: "z/Plan",
    });
    expect(holder.current.content).toBe("body\n");
    expect(
      await screen.findByText(/This address now opens a different note/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/This note changed somewhere else/)).toBeNull();
    // The edit is kept for the note it was typed into, never for `a/Plan`.
    await waitFor(() =>
      expect(loadNoteDraft("vault-1", "z/Plan")?.content).toContain(
        "typed in z",
      ),
    );
    expect(loadNoteDraft("vault-1", "a/Plan")).toBeNull();
    expect(screen.getByRole("button", { name: "Open it" })).toBeInTheDocument();
  });

  it("does not swap in the other note's text when the slug moves while unfocused", async () => {
    const holder = {
      current: { relativePath: "z/Plan", content: "z body\n", hash: "z" },
    };
    mockSlug(holder);
    const { setRevision } = renderPlan(1);

    expect(await screen.findByText("z body")).toBeInTheDocument();
    holder.current = {
      relativePath: "a/Plan",
      content: "the OTHER note\n",
      hash: "a",
    };
    setRevision(2);

    expect(
      await screen.findByText(/This address now opens a different note/),
    ).toBeInTheDocument();
    expect(screen.getByText("z body")).toBeInTheDocument();
    expect(screen.queryByText("the OTHER note")).toBeNull();
  });

  it("never restores a draft typed into one note into the note that took its slug", async () => {
    saveNoteDraft("vault-1", "z/Plan", {
      vaultId: "vault-1",
      relativePath: "z/Plan",
      content: "typed in z",
      baseContentHash: "same",
      savedAt: Date.now(),
    });
    const holder = {
      current: { relativePath: "a/Plan", content: "body\n", hash: "same" },
    };
    const sent = mockSlug(holder);
    renderPlan(1);

    expect(await screen.findByText("body")).toBeInTheDocument();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByText("typed in z")).toBeNull();
    expect(sent).toHaveLength(0);
    expect(loadNoteDraft("vault-1", "z/Plan")?.content).toBe("typed in z");
  });

  // A move made outside this page that keeps the slug looks exactly like a
  // deleted note whose namesake inherited the slug, so the page asks.
  it("asks before opening what the address names once its file is gone", async () => {
    const holder = {
      current: { relativePath: "z/Plan", content: "z body\n", hash: "z" },
    };
    const sent = mockSlug(holder, {});
    const { setRevision } = renderPlan(1);

    expect(await screen.findByText("z body")).toBeInTheDocument();
    holder.current = {
      relativePath: "b/Plan",
      content: "b body\n",
      hash: "b",
    };
    setRevision(2);

    expect(
      await screen.findByText(/opens a different file than z\/Plan/),
    ).toBeInTheDocument();
    expect(screen.queryByText("b body")).toBeNull();
    expect(sent).toHaveLength(0);

    fireEvent.click(
      screen.getByRole("button", { name: "Open what is here now" }),
    );
    expect(await screen.findByText("b body")).toBeInTheDocument();
    expect(screen.queryByText(/opens a different file/)).toBeNull();
  });

  // Source mode holds the old note's text and its base hash. Opening the
  // address afresh must not save that into the file opened in its place,
  // even when both files hold the same text.
  it("never saves source mode's text into the file opened afresh", async () => {
    const holder = {
      current: { relativePath: "z/Plan", content: "same\n", hash: "same" },
    };
    const sent = mockSlug(holder, {});
    const { setRevision } = renderPlan(1);

    fireEvent.click(await screen.findByRole("button", { name: "Source" }));
    const textarea = await screen.findByRole("textbox");
    fireEvent.change(textarea, { target: { value: "typed into z" } });

    holder.current = {
      relativePath: "b/Plan",
      content: "same\n",
      hash: "same",
    };
    setRevision(2);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Open what is here now" }),
    );

    expect(await screen.findByText("same")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 2500));
    expect(holder.current.content).toBe("same\n");
    expect(
      sent.every(
        (call) =>
          JSON.parse(String(call.init.body)).expected_relative_path ===
          "z/Plan",
      ),
    ).toBe(true);
    // The edit is held in Settings rather than lost, and nothing is left
    // behind under the old path for a later visit to pick up.
    expect(listHeldDrafts().map((draft) => draft.content)).toEqual([
      "typed into z",
    ]);
    expect(loadNoteDraft("vault-1", "z/Plan")).toBeNull();
  });

  // This app's own Move names where it took the note, so the page follows
  // it without asking.
  it("follows its own note after this app's Move kept the slug", async () => {
    const holder = {
      current: { relativePath: "z/Plan", content: "z body\n", hash: "z" },
    };
    const sent = mockSlug(holder, {});
    const { setRevision } = renderPlan(1);

    expect(await screen.findByText("z body")).toBeInTheDocument();
    holder.current = { ...holder.current, relativePath: "b/Plan" };
    // The refresh lands first and flags the move; the Move's navigation,
    // carrying where it took the note, arrives after it.
    setRevision(2);
    expect(
      await screen.findByText(/opens a different file than z\/Plan/),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByText("hand-off"));
    await waitFor(() =>
      expect(screen.queryByText(/opens a different file/)).toBeNull(),
    );
    // Spent, so it leaves the history entry.
    await waitFor(() =>
      expect(screen.getByTestId("router-state").textContent).toBe("null"),
    );

    fireEvent.click(await screen.findByText("z body"));
    typeInEditor("edited after the move");
    fireEvent.blur(screen.getByRole("textbox"));

    await waitFor(() => expect(sent).toHaveLength(1));
    expect(JSON.parse(String(sent[0].init.body))).toMatchObject({
      expected_relative_path: "b/Plan",
    });
    expect(holder.current.content).toContain("edited after the move");
  });

  it("finishes the held edit in its own note after Open it", async () => {
    // Two files, two slugs: `a/Plan` took `plan`, `z/Plan` is now `plan-2`.
    const files: Record<string, Disk & { slug: string }> = {
      "a/Plan": {
        slug: "plan",
        relativePath: "a/Plan",
        content: "body\n",
        hash: "same",
      },
      "z/Plan": {
        slug: "plan-2",
        relativePath: "z/Plan",
        content: "body\n",
        hash: "same",
      },
    };
    let zOpenedAs = "plan";
    const bySlug = (slug: string) =>
      Object.values(files).find((file) => file.slug === slug) ?? null;
    const sent: Sent[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/resolve-batch")) {
          const body = JSON.parse(String(init?.body)) as {
            note_link_targets?: string[];
          };
          return jsonResponse({
            vault_id: "vault-1",
            results: [],
            note_link_results: (body.note_link_targets ?? []).map((target) => ({
              target,
              slug:
                files[decodeURIComponent(target.slice(1, -3))]?.slug ?? null,
              archived: false,
            })),
          });
        }
        if (url.endsWith("/links")) {
          return jsonResponse({
            vault_id: "vault-1",
            outgoing: [],
            backlinks: [],
          });
        }
        const slug = decodeURIComponent(url.split("/notes/")[1] ?? "");
        // Before the takeover, `plan` still named z/Plan.
        const file =
          slug === "plan" && zOpenedAs === "plan"
            ? files["z/Plan"]
            : bySlug(slug);
        if (!file) {
          return jsonResponse({ error: "not found" }, 404);
        }
        if (init?.method === "PUT") {
          sent.push({ url, init });
          const body = JSON.parse(String(init.body)) as {
            content: string;
            expected_relative_path?: string;
          };
          if (body.expected_relative_path !== file.relativePath) {
            return jsonResponse(
              { code: "note_moved", message: "moved", retryable: false },
              409,
            );
          }
          file.content = body.content;
          file.hash = "saved";
          return jsonResponse({
            vault_id: "vault-1",
            ok: true,
            slug: file.slug,
            relative_path: file.relativePath,
            content_hash: "saved",
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: null,
            layer: null,
          });
        }
        return jsonResponse({
          vault_id: "vault-1",
          note: {
            title: "Plan",
            slug: file.slug,
            relative_path: file.relativePath,
            content: file.content,
            content_hash: file.hash,
            layer: null,
          },
        });
      },
    );
    renderPlan(1);

    fireEvent.click(await screen.findByText("body"));
    zOpenedAs = "plan-2";
    typeInEditor("typed in z");
    fireEvent.blur(screen.getByRole("textbox"));

    fireEvent.click(await screen.findByRole("button", { name: "Open it" }));

    await waitFor(() =>
      expect(files["z/Plan"].content).toContain("typed in z"),
    );
    expect(files["a/Plan"].content).toBe("body\n");
    expect(String(sent.at(-1)?.url)).toContain("/notes/plan-2");
    await waitFor(() => expect(loadNoteDraft("vault-1", "z/Plan")).toBeNull());
    expect(screen.queryByText(/Edits aren.t saving/)).toBeNull();
  });
});

describe("NotePage note width (#698)", () => {
  function serveNote(vaultId: string) {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/notes/home")) {
          return jsonResponse({
            vault_id: vaultId,
            note: {
              title: "Home",
              slug: "home",
              relative_path: "Home.md",
              content: "Body",
              content_hash: "hash",
              layer: null,
            },
          });
        }
        if (url.includes("/resolve-batch")) {
          return jsonResponse({ vault_id: vaultId, results: [] });
        }
        return jsonResponse({ error: "not found" }, 404);
      },
    );
  }

  const layout = () => document.querySelector(".note-page-layout");

  it("draws the default width unless told otherwise", async () => {
    serveNote("vault-1");
    renderNote("vault-1");
    await screen.findByRole("button", { name: "Source" });
    expect(layout()).toHaveAttribute("data-note-width", "default");
  });

  it.each(["default", "wide", "full"] as const)(
    "hands the %s width to the note layout, in reading and source alike",
    async (noteWidth) => {
      serveNote("vault-1");
      renderNote("vault-1", { noteWidth });
      fireEvent.click(await screen.findByRole("button", { name: "Reading" }));
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Reading" })).toHaveAttribute(
          "aria-pressed",
          "true",
        ),
      );
      expect(layout()).toHaveAttribute("data-note-width", noteWidth);
      fireEvent.click(screen.getByRole("button", { name: "Source" }));
      await screen.findByRole("textbox");
      expect(layout()).toHaveAttribute("data-note-width", noteWidth);
    },
  );
});
