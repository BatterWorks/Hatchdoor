import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  collectionEnvelope,
  discoveryResponse,
  EIGHT_VAULTS,
  ONE_VAULT,
  participantFor,
  THREE_VAULTS,
} from "../test/fixtures/vaults";
import { resetVaultCollection } from "../vaults/vaultCollectionStore";
import { useVaultTree } from "./useVaultTree";

function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

function mockFetch(recentEnvelope: unknown, treeData: unknown[] = []) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/tree")) {
        return jsonResponse(collectionEnvelope("all", treeData, []));
      }
      if (url.includes("/recent")) {
        return jsonResponse(recentEnvelope);
      }
      return jsonResponse({ error: "not found" });
    });
}

afterEach(() => {
  cleanup();
  resetVaultCollection();
  vi.restoreAllMocks();
});

describe("useVaultTree — Changed on disk partiality (#141)", () => {
  it("captures partial: false and no missing Vaults for a fully fresh read at three Vaults", async () => {
    mockFetch(
      collectionEnvelope(
        "all",
        [],
        THREE_VAULTS.map((vault) => participantFor(vault, "fresh")),
      ),
    );

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.modifiedNotesPartial).toBe(false);
    expect(result.current.modifiedNotesMissingVaults).toEqual([]);
  });

  it("names only the Vaults that did not answer, at three Vaults", async () => {
    const participants = [
      participantFor(THREE_VAULTS[0], "fresh"),
      participantFor(THREE_VAULTS[1], "fresh"),
      participantFor(THREE_VAULTS[2], "unavailable"),
    ];
    mockFetch(collectionEnvelope("all", [], participants));

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.modifiedNotesPartial).toBe(true);
    expect(result.current.modifiedNotesMissingVaults).toEqual([
      THREE_VAULTS[2].name,
    ]);
  });

  it("names every Vault that did not answer, at eight Vaults", async () => {
    const participants = EIGHT_VAULTS.map((vault, index) =>
      participantFor(vault, index < 6 ? "fresh" : "unavailable"),
    );
    mockFetch(collectionEnvelope("all", [], participants));

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.modifiedNotesPartial).toBe(true);
    expect(result.current.modifiedNotesMissingVaults).toEqual([
      EIGHT_VAULTS[6].name,
      EIGHT_VAULTS[7].name,
    ]);
  });
});

describe("useVaultTree — per-Vault trees (#142)", () => {
  it("exposes each participating Vault's own tree, ungrouped", async () => {
    const treeData = THREE_VAULTS.map((vault) => ({
      vault_id: vault.vault_id,
      vault_name: vault.name,
      tree: { name: vault.name, note_count: 0, folders: [], notes: [] },
    }));
    mockFetch(collectionEnvelope("all", [], []), treeData);

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.vaultTrees).toEqual(
      THREE_VAULTS.map((vault) => ({
        vault_id: vault.vault_id,
        vault_name: vault.name,
        tree: { name: vault.name, folders: [], notes: [] },
      })),
    );
  });

  it("stamps each Vault's ID onto the notes its tree sends without one (#192)", async () => {
    const treeData = THREE_VAULTS.map((vault, index) => ({
      vault_id: vault.vault_id,
      vault_name: vault.name,
      tree: {
        name: vault.name,
        note_count: 1,
        folders: [
          {
            name: "Nested",
            note_count: 1,
            folders: [],
            notes: [{ title: `${vault.name} nested`, slug: `nested-${index}` }],
          },
        ],
        notes: [{ title: `${vault.name} home`, slug: `home-${index}` }],
      },
    }));
    mockFetch(collectionEnvelope("all", [], []), treeData);

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    for (const [index, vault] of THREE_VAULTS.entries()) {
      const tree = result.current.vaultTrees[index].tree;
      expect(tree.notes[0].vault_id).toBe(vault.vault_id);
      expect(tree.folders[0].notes[0].vault_id).toBe(vault.vault_id);
    }
    // The autocomplete pool is flattened across Vaults, losing the grouping,
    // so every candidate must already know which Vault it came from.
    expect(
      [
        ...new Set(result.current.noteCandidates.map((note) => note.vault_id)),
      ].sort(),
    ).toEqual(THREE_VAULTS.map((vault) => vault.vault_id).sort());
    expect(result.current.noteCandidates).toHaveLength(6);
  });
});

describe("useVaultTree — one load per collection revision", () => {
  /** Answers discovery, the tree and the recent list, counting the two reads
   * the explorer makes, with the collection revision under the test's control
   * on both the discovery response and the projection envelopes. */
  function mockAtRevision(revision: number) {
    const counts = { tree: 0, recent: 0 };
    const envelope = (data: unknown[]) => ({
      ...collectionEnvelope("all", data, []),
      collection_revision: revision,
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse({
            ...discoveryResponse(ONE_VAULT),
            collection_revision: revision,
          });
        }
        if (url.endsWith("/api/v1/vaults/all/stats")) {
          return jsonResponse(collectionEnvelope("all", [], []));
        }
        if (url.includes("/tree")) {
          counts.tree += 1;
          return jsonResponse(envelope([]));
        }
        if (url.includes("/recent")) {
          counts.recent += 1;
          return jsonResponse(envelope([]));
        }
        return jsonResponse({ error: "not found" });
      },
    );
    return counts;
  }

  it("reads the tree and the recent list once for a plain load", async () => {
    const counts = mockAtRevision(7);

    const { result } = renderHook(() => useVaultTree("all"));
    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    // Discovery publishing the revision it answered at is what used to look
    // like a change and fetch everything a second time.
    await waitFor(() => expect(result.current.vaultRevision).toBe(7));

    expect(counts.tree).toBe(1);
    expect(counts.recent).toBe(1);
  });

  it("reads again when the revision moves past the one it loaded at", async () => {
    const counts = mockAtRevision(7);

    const { result } = renderHook(() => useVaultTree("all"));
    await waitFor(() => expect(result.current.vaultRevision).toBe(7));
    expect(counts.tree).toBe(1);

    act(() => {
      for (const source of window.__hatchdoorEventSources) {
        if (source.url.includes("/api/v1/vaults/events")) {
          source.emit(
            "vault-collection-revision",
            JSON.stringify({ collection_revision: 8 }),
          );
        }
      }
    });

    await waitFor(() => expect(counts.tree).toBe(2));
    expect(counts.recent).toBe(2);
  });
});

describe("useVaultTree — superseded reads never land (#334)", () => {
  function treeFor(vault: (typeof THREE_VAULTS)[number]) {
    return {
      vault_id: vault.vault_id,
      vault_name: vault.name,
      tree: {
        name: vault.name,
        note_count: 1,
        folders: [],
        notes: [{ title: `${vault.name} home`, slug: "home" }],
      },
    };
  }

  it("drops the slow all-scope tree and recent answers once scope has narrowed", async () => {
    const narrowed = THREE_VAULTS[0];
    let releaseAll: () => void = () => {};
    const allGate = new Promise<void>((resolve) => {
      releaseAll = resolve;
    });
    const signals: AbortSignal[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const isAll = url.includes("/vaults/all/");
        if (isAll && init?.signal) {
          signals.push(init.signal);
        }
        if (isAll) {
          // Answers only after the narrowed read has, and ignores the abort,
          // as a response already in the body-read phase would.
          await allGate;
        }
        if (url.includes("/tree")) {
          return jsonResponse(
            collectionEnvelope(
              isAll ? "all" : narrowed.vault_id,
              isAll ? THREE_VAULTS.map(treeFor) : [treeFor(narrowed)],
              [],
            ),
          );
        }
        if (url.includes("/recent")) {
          return jsonResponse(
            collectionEnvelope(
              isAll ? "all" : narrowed.vault_id,
              isAll
                ? THREE_VAULTS.map((vault) => ({
                    vault_id: vault.vault_id,
                    title: `${vault.name} changed`,
                    slug: "changed",
                    relative_path: "changed",
                    mtime_ns: 1,
                  }))
                : [],
              [],
            ),
          );
        }
        return jsonResponse({ error: "not found" });
      },
    );

    const { result, rerender } = renderHook(
      ({ scope }) => useVaultTree(scope),
      { initialProps: { scope: "all" as string } },
    );
    rerender({ scope: narrowed.vault_id });

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.vaultTrees.map((tree) => tree.vault_id)).toEqual([
      narrowed.vault_id,
    ]);

    await act(async () => {
      releaseAll();
      await allGate;
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(result.current.vaultTrees.map((tree) => tree.vault_id)).toEqual([
      narrowed.vault_id,
    ]);
    expect(result.current.tree?.notes.map((note) => note.vault_id)).toEqual([
      narrowed.vault_id,
    ]);
    expect(result.current.modifiedNotes).toEqual([]);
    expect(result.current.loadingTree).toBe(false);
    // The outgoing read was cancelled, not just ignored.
    expect(signals.length).toBeGreaterThan(0);
    expect(signals[0].aborted).toBe(true);
  });

  it("drops the previous scope's tree when the new scope's read fails (#845)", async () => {
    const [first, second] = THREE_VAULTS;
    let away = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        if (away) throw new TypeError("Failed to fetch");
        return String(input).includes("/tree")
          ? jsonResponse(
              collectionEnvelope(first.vault_id, [treeFor(first)], []),
            )
          : jsonResponse(collectionEnvelope(first.vault_id, [], []));
      },
    );
    const { result, rerender } = renderHook(
      ({ scope }) => useVaultTree(scope),
      { initialProps: { scope: first.vault_id } },
    );
    await waitFor(() => expect(result.current.loadingTree).toBe(false));

    // The same scope read again keeps what it has: it is still that scope's.
    away = true;
    await act(() => result.current.loadTree());
    expect(result.current.treeError).not.toBeNull();
    expect(result.current.vaultTrees).toHaveLength(1);

    rerender({ scope: second.vault_id });
    await waitFor(() => expect(result.current.tree).toBeNull());
    expect(result.current.vaultTrees).toEqual([]);
    expect(result.current.treeError).toMatch(
      /^Could not reach the Hatchdoor server\./,
    );
  });

  it("records a failed recent read as an error, apart from an empty answer", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/tree")) {
          return jsonResponse(collectionEnvelope("all", [], []));
        }
        if (url.includes("/recent")) {
          return new Response(JSON.stringify({ code: "x", message: "boom" }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
        return jsonResponse({ error: "not found" });
      },
    );

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.modifiedNotesError).toBe("boom");
    expect(result.current.modifiedNotes).toEqual([]);
  });

  it("says the server could not be reached, never the browser's own words (#845)", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(
      new TypeError("Failed to fetch"),
    );

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.treeError).toBe(
      "Could not reach the Hatchdoor server. It may be restarting. Your notes are untouched.",
    );
    expect(result.current.modifiedNotesError).toBe(
      "Could not check for changed notes.",
    );
  });

  it("names the Vaults a partial tree read left out", async () => {
    const participants = [
      participantFor(THREE_VAULTS[0], "fresh"),
      participantFor(THREE_VAULTS[1], "unavailable"),
      participantFor(THREE_VAULTS[2], "fresh"),
    ];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/tree")) {
          return jsonResponse(
            collectionEnvelope(
              "all",
              [treeFor(THREE_VAULTS[0]), treeFor(THREE_VAULTS[2])],
              participants,
            ),
          );
        }
        return jsonResponse(collectionEnvelope("all", [], []));
      },
    );

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.treePartial).toBe(true);
    expect(result.current.treeMissingVaults).toEqual([THREE_VAULTS[1].name]);
  });
});

describe("useVaultTree: Changed on disk row budget (#341, #850)", () => {
  function limits(fetchMock: { mock: { calls: unknown[][] } }): string[] {
    return fetchMock.mock.calls
      .map(([input]) => String(input))
      .filter((url) => url.includes("/recent"))
      .map((url) => new URL(url, "http://x").searchParams.get("limit")!);
  }

  /** Serves the first `limit` of `held.count` notes, as the server does, and
   * refuses while `held.away`. */
  function mockGrowingFetch(held: { count: number; away: boolean }) {
    return vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async (input: RequestInfo | URL) => {
        const url = new URL(String(input), "http://x");
        if (!url.pathname.endsWith("/recent")) {
          return jsonResponse(collectionEnvelope("all", [], []));
        }
        if (held.away) throw new TypeError("Failed to fetch");
        const limit = Number(url.searchParams.get("limit"));
        return jsonResponse({
          ...collectionEnvelope(
            "all",
            Array.from({ length: Math.min(limit, held.count) }, (_, n) => ({
              vault_id: THREE_VAULTS[0].vault_id,
              title: `Note ${n}`,
              slug: `note-${n}`,
              relative_path: `note-${n}`,
              mtime_ns: 1_000 - n,
            })),
            [],
          ),
          total: held.count,
        });
      });
  }

  it("reads a longer list when Home wants one, and refreshes at that length", async () => {
    const held = { count: 162, away: false };
    const fetchMock = mockGrowingFetch(held);
    const { result, rerender } = renderHook(
      ({ rows, scope }) => useVaultTree(scope, rows),
      { initialProps: { rows: 6, scope: "all" as string } },
    );
    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    expect(result.current.modifiedNotes).toHaveLength(15);
    expect(result.current.modifiedNotesTotal).toBe(162);

    rerender({ rows: 31, scope: "all" });
    await waitFor(() => expect(result.current.modifiedNotes).toHaveLength(31));

    // On a note page Home wants no rows, and a refresh there must still leave
    // Back the list it is going to show.
    rerender({ rows: 6, scope: "all" });
    held.count = 163;
    await act(() => result.current.loadModifiedNotes());
    expect(result.current.modifiedNotes).toHaveLength(31);
    expect(result.current.modifiedNotesTotal).toBe(163);

    rerender({ rows: 6, scope: THREE_VAULTS[0].vault_id });
    await waitFor(() => expect(result.current.modifiedNotes).toHaveLength(15));
    expect(limits(fetchMock)).toEqual(["15", "31", "31", "15"]);
  });

  it("asks once for the grown length when it is wanted from the start", async () => {
    const fetchMock = mockGrowingFetch({ count: 162, away: false });
    const { result } = renderHook(() => useVaultTree("all", 31));
    await waitFor(() => expect(result.current.modifiedNotes).toHaveLength(31));
    expect(limits(fetchMock)).toEqual(["31"]);
  });

  it("keeps the rows when loading more fails, and tries again", async () => {
    const held = { count: 40, away: false };
    mockGrowingFetch(held);
    const { result, rerender } = renderHook(
      ({ rows }) => useVaultTree("all", rows),
      { initialProps: { rows: 6 } },
    );
    await waitFor(() => expect(result.current.loadingTree).toBe(false));

    held.away = true;
    rerender({ rows: 31 });
    await waitFor(() =>
      expect(result.current.moreModifiedNotesError).toBe(
        "Could not load more notes.",
      ),
    );
    expect(result.current.modifiedNotes).toHaveLength(15);
    expect(result.current.modifiedNotesError).toBeNull();

    held.away = false;
    await act(() => result.current.loadMoreModifiedNotes());
    expect(result.current.modifiedNotes).toHaveLength(31);
    expect(result.current.moreModifiedNotesError).toBeNull();
  });

  it("asks again when a later visit wants the length that failed", async () => {
    const held = { count: 40, away: false };
    const fetchMock = mockGrowingFetch(held);
    const { result, rerender } = renderHook(
      ({ rows, visit }) => useVaultTree("all", rows, visit),
      { initialProps: { rows: 6, visit: "a" } },
    );
    await waitFor(() => expect(result.current.loadingTree).toBe(false));
    held.away = true;
    rerender({ rows: 31, visit: "a" });
    await waitFor(() =>
      expect(result.current.moreModifiedNotesError).not.toBeNull(),
    );

    held.away = false;
    rerender({ rows: 31, visit: "b" });
    await waitFor(() => expect(result.current.modifiedNotes).toHaveLength(31));
    expect(result.current.moreModifiedNotesError).toBeNull();

    // Held now, so moving between visits reads nothing more.
    rerender({ rows: 6, visit: "c" });
    rerender({ rows: 31, visit: "d" });
    expect(limits(fetchMock)).toEqual(["15", "31", "31"]);
  });

  /** The first read answers; after that each is held until the test settles
   * it, so that two can overlap. */
  async function overlapping() {
    const pending: ((ok: boolean) => void)[] = [];
    let hold = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://x");
      if (!url.pathname.endsWith("/recent")) {
        return jsonResponse(collectionEnvelope("all", [], []));
      }
      const limit = Number(url.searchParams.get("limit"));
      const ok =
        !hold || (await new Promise<boolean>((done) => pending.push(done)));
      if (!ok) throw new TypeError("Failed to fetch");
      return jsonResponse({
        ...collectionEnvelope(
          "all",
          Array.from({ length: limit }, (_, n) => ({
            vault_id: THREE_VAULTS[0].vault_id,
            title: `Note ${n}`,
            slug: `note-${n}`,
            relative_path: `note-${n}`,
            mtime_ns: 1_000 - n,
          })),
          [],
        ),
        total: 40,
      });
    });
    const hook = renderHook(
      ({ rows, visit }) => useVaultTree("all", rows, visit),
      { initialProps: { rows: 6, visit: "home" } },
    );
    await waitFor(() => expect(hook.result.current.loadingTree).toBe(false));
    await waitFor(() =>
      expect(hook.result.current.modifiedNotes).toHaveLength(15),
    );
    hold = true;
    return { ...hook, pending };
  }

  it("reads again on the next visit when a failed longer read replaced a refresh", async () => {
    const { result, rerender, pending } = await overlapping();
    act(() => void result.current.loadModifiedNotes());
    rerender({ rows: 31, visit: "home" });
    await waitFor(() => expect(pending).toHaveLength(2));
    await act(async () => pending.forEach((settle) => settle(false)));
    expect(result.current.modifiedNotes).toHaveLength(15);
    expect(result.current.moreModifiedNotesError).not.toBeNull();

    rerender({ rows: 6, visit: "note" });
    await waitFor(() => expect(pending).toHaveLength(3));
    await act(async () => pending[2](true));
    rerender({ rows: 6, visit: "other note" });
    expect(pending).toHaveLength(3);
  });

  it("keeps the rows when a refresh that replaced a longer read fails", async () => {
    const { result, rerender, pending } = await overlapping();
    rerender({ rows: 31, visit: "home" });
    await waitFor(() => expect(pending).toHaveLength(1));
    act(() => void result.current.loadModifiedNotes());
    await waitFor(() => expect(pending).toHaveLength(2));
    await act(async () => pending.forEach((settle) => settle(false)));
    expect(result.current.modifiedNotes).toHaveLength(15);
    expect(result.current.modifiedNotesError).toBeNull();
    expect(result.current.moreModifiedNotesError).toBe(
      "Could not load more notes.",
    );
  });

  it("asks /recent for the sidebar's fifteen notes and keeps every one it gets", async () => {
    const notes = Array.from({ length: 15 }, (_, index) => ({
      vault_id: THREE_VAULTS[index % 3].vault_id,
      title: `Note ${index}`,
      slug: `note-${index}`,
      relative_path: `note-${index}`,
      mtime_ns: 1_000 - index,
    }));
    const fetchMock = mockFetch(
      collectionEnvelope(
        "all",
        notes,
        THREE_VAULTS.map((vault) => participantFor(vault, "fresh")),
      ),
    );

    const { result } = renderHook(() => useVaultTree("all"));

    await waitFor(() => expect(result.current.modifiedNotes).toHaveLength(15));
    expect(new Set(limits(fetchMock))).toEqual(new Set(["15"]));
    expect(result.current.modifiedNotes.map((note) => note.slug)).toEqual(
      notes.map((note) => note.slug),
    );
  });
});
