import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useSearch } from ".";
import {
  EIGHT_VAULTS,
  participantFor,
  THREE_VAULTS,
} from "../../test/fixtures/vaults";

describe("useSearch", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("debounces a search request and exposes its results", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          scope: "all",
          collection_revision: 1,
          partial: false,
          participants: [],
          data: {
            mode: "keyword",
            results: [
              {
                vault_id: "vault-1",
                chunk_id: 7,
                note_slug: "plan",
                note_title: "Plan",
                note_path: "Projects/Plan",
                heading_path: "Next",
                content: "Plan the next milestone",
                score: 1,
                outbound_links: [],
              },
            ],
          },
        }),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      ),
    );
    const { result } = renderHook(() => useSearch());

    act(() => {
      result.current.setSearchQuery("plan");
      result.current.setSearchIncludeContent(true);
      result.current.setSearchOpen(true);
    });

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        "/api/v1/vaults/all/search?q=plan&mode=keyword&limit=50&per_note_cap=2",
        expect.objectContaining({ signal: expect.any(AbortSignal) }),
      );
    });
    await waitFor(() => {
      expect(result.current.searchResults).toHaveLength(1);
    });
    expect(result.current.searchResults[0]?.note_slug).toBe("plan");
    expect(result.current.searchError).toBeNull();
  });

  it("asks every Vault, so a narrowed browsing scope cannot pin the search", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          scope: "all",
          collection_revision: 1,
          partial: false,
          participants: [],
          data: { mode: "semantic", results: [] },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    const { result } = renderHook(() => useSearch());

    act(() => {
      result.current.setSearchQuery("plan");
      result.current.setSearchOpen(true);
    });

    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    const [url] = fetchMock.mock.calls[0] as [string];
    expect(url.startsWith("/api/v1/vaults/all/search?")).toBe(true);
  });
});

describe("useSearch — tag-tap Vault preselection (#144)", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("opens with the query filled in and that Vault preselected", () => {
    const { result } = renderHook(() => useSearch());

    act(() => {
      result.current.openSearchForTag("orchard", "vault-work");
    });

    expect(result.current.searchOpen).toBe(true);
    expect(result.current.searchQuery).toBe("#orchard");
    expect(result.current.searchIncludeContent).toBe(true);
    expect(result.current.searchInitialVaultFilter).toBe("vault-work");
  });

  it("clears the preselection once the dialog closes, so a later plain open starts fresh", () => {
    const { result } = renderHook(() => useSearch());

    act(() => {
      result.current.openSearchForTag("orchard", "vault-work");
    });
    expect(result.current.searchInitialVaultFilter).toBe("vault-work");

    act(() => {
      result.current.setSearchOpen(false);
    });

    expect(result.current.searchInitialVaultFilter).toBeUndefined();
  });
});

describe("useSearch — partiality (#141)", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  async function search(participants: ReturnType<typeof participantFor>[]) {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          scope: "all",
          collection_revision: 1,
          partial: participants.some((p) => p.state !== "fresh"),
          participants,
          data: { mode: "keyword", results: [] },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    const { result } = renderHook(() => useSearch());
    act(() => {
      result.current.setSearchQuery("plan");
      result.current.setSearchOpen(true);
    });
    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    await waitFor(() => expect(result.current.searchLoading).toBe(false));
    return result;
  }

  it("names only the Vaults that did not answer, at three Vaults", async () => {
    const result = await search([
      participantFor(THREE_VAULTS[0], "fresh"),
      participantFor(THREE_VAULTS[1], "fresh"),
      participantFor(THREE_VAULTS[2], "unavailable"),
    ]);

    expect(result.current.searchPartial).toBe(true);
    expect(result.current.searchMissingVaultNames).toEqual([
      THREE_VAULTS[2].name,
    ]);
  });

  it("names every missing Vault, at eight Vaults", async () => {
    const result = await search(
      EIGHT_VAULTS.map((vault, index) =>
        participantFor(vault, index < 5 ? "fresh" : "unavailable"),
      ),
    );

    expect(result.current.searchPartial).toBe(true);
    expect(result.current.searchMissingVaultNames).toEqual([
      EIGHT_VAULTS[5].name,
      EIGHT_VAULTS[6].name,
      EIGHT_VAULTS[7].name,
    ]);
  });

  it("is not partial when every participant answered fresh", async () => {
    const result = await search(
      THREE_VAULTS.map((vault) => participantFor(vault, "fresh")),
    );

    expect(result.current.searchPartial).toBe(false);
    expect(result.current.searchMissingVaultNames).toEqual([]);
  });
});

describe("useSearch: whether anything is a close match (#846)", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("follows each answer, and is empty for one that was not compared", async () => {
    const vaultId = THREE_VAULTS[0].vault_id;
    const answer = (data: object) =>
      new Response(
        JSON.stringify({
          scope: "all",
          collection_revision: 1,
          partial: false,
          participants: [participantFor(THREE_VAULTS[0], "fresh")],
          data: { results: [], ...data },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        answer({ mode: "semantic", close_match: { [vaultId]: false } }),
      )
      .mockResolvedValueOnce(answer({ mode: "keyword" }));
    const { result } = renderHook(() => useSearch());

    act(() => {
      result.current.setSearchQuery("zxqv blorptang");
      result.current.setSearchOpen(true);
    });
    await waitFor(() =>
      expect(result.current.searchCloseMatch).toEqual({ [vaultId]: false }),
    );

    act(() => result.current.setSearchIncludeContent(true));
    await waitFor(() => expect(result.current.searchCloseMatch).toEqual({}));
  });

  it("forgets it on closing, so a reopened dialog can announce it again", async () => {
    const vaultId = THREE_VAULTS[0].vault_id;
    vi.spyOn(globalThis, "fetch").mockImplementation(() =>
      Promise.resolve(
        new Response(
          JSON.stringify({
            scope: "all",
            collection_revision: 1,
            partial: false,
            participants: [participantFor(THREE_VAULTS[0], "fresh")],
            data: {
              mode: "semantic",
              results: [],
              close_match: { [vaultId]: false },
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
      ),
    );
    const { result } = renderHook(() => useSearch());
    act(() => {
      result.current.setSearchQuery("zxqv blorptang");
      result.current.setSearchOpen(true);
    });
    await waitFor(() =>
      expect(result.current.searchCloseMatch).toEqual({ [vaultId]: false }),
    );

    act(() => result.current.setSearchOpen(false));
    act(() => result.current.setSearchOpen(true));
    expect(result.current.searchCloseMatch).toEqual({});
    await waitFor(() =>
      expect(result.current.searchCloseMatch).toEqual({ [vaultId]: false }),
    );
  });
});
