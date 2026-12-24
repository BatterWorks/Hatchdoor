import { act, cleanup, renderHook } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";

import { apiFetch } from "../api/api";
import { resolveNoteTargets } from "../components/note-page/wikilinks";
import { healthyVault } from "../test/fixtures/vaults";
import { useNoteActions } from "./useNoteActions";
import { useWriteMode } from "./useWriteMode";

vi.mock("../api/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/api")>()),
  apiFetch: vi.fn(),
}));

const mockedApiFetch = vi.mocked(apiFetch);

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function wrapper({ children }: { children: ReactNode }) {
  return <MemoryRouter>{children}</MemoryRouter>;
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function demoReadOnlyResponse(): Response {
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

describe("useNoteActions — demo_read_only refusal (#152)", () => {
  it("closes the dialog and defers to onDemoRefusal instead of setting an inline error", async () => {
    mockedApiFetch.mockResolvedValueOnce(demoReadOnlyResponse());
    const onDemoRefusal = vi.fn().mockReturnValue(true);
    const vaults = [healthyVault("Alpha")];

    const { result } = renderHook(
      () =>
        useNoteActions({
          activeNote: null,
          vaults,
          refreshVault: vi.fn().mockResolvedValue(undefined),
          setWriteNotice: vi.fn(),
          onDemoRefusal,
        }),
      { wrapper },
    );

    act(() => result.current.openCreateDialog(""));
    expect(result.current.noteActionDialog).toBe("create");

    await act(async () => {
      await result.current.handleCreateNote("Home.md", "# Home");
    });

    expect(onDemoRefusal).toHaveBeenCalledTimes(1);
    expect(result.current.noteActionDialog).toBeNull();
    expect(result.current.noteActionError).toBeNull();
  });

  it("falls back to the ordinary inline error when onDemoRefusal declines the error", async () => {
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse(
        { code: "internal_error", message: "boom", retryable: false },
        500,
      ),
    );
    const onDemoRefusal = vi.fn().mockReturnValue(false);
    const vaults = [healthyVault("Alpha")];

    const { result } = renderHook(
      () =>
        useNoteActions({
          activeNote: null,
          vaults,
          refreshVault: vi.fn().mockResolvedValue(undefined),
          setWriteNotice: vi.fn(),
          onDemoRefusal,
        }),
      { wrapper },
    );

    act(() => result.current.openCreateDialog(""));

    await act(async () => {
      await result.current.handleCreateNote("Home.md", "# Home");
    });

    expect(onDemoRefusal).toHaveBeenCalledTimes(1);
    expect(result.current.noteActionDialog).toBe("create");
    expect(result.current.noteActionError).toBe("boom");
  });
});

describe("useNoteActions: a note created from a missing link (#851)", () => {
  it("asks again what the Vault's links resolve to, and forgets the name on close", async () => {
    const answers = (slug: string | null) =>
      jsonResponse({
        vault_id: "vault-1",
        results: [{ target: "Later", slug, archived: false }],
        asset_results: [],
      });
    const later = async () =>
      (await resolveNoteTargets("vault-1", "z/Home", ["Later"])).get("Later");
    mockedApiFetch.mockResolvedValueOnce(answers(null));
    expect(await later()).toBeNull();

    const { result } = renderHook(
      () =>
        useNoteActions({
          activeNote: null,
          vaults: [healthyVault("Alpha")],
          refreshVault: vi.fn().mockResolvedValue(undefined),
          setWriteNotice: vi.fn(),
        }),
      { wrapper },
    );
    act(() => result.current.openCreateDialog("z", "vault-1", "Later"));
    expect(result.current.noteActionInitialName).toBe("Later");

    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse({
        vault_id: "vault-1",
        ok: true,
        slug: "later",
        relative_path: "z/Later",
        content_hash: "h1",
        quality_warnings: [],
        rewritten_notes: 0,
        moved_assets: 0,
        trashed_path: null,
        layer: null,
      }),
    );
    await act(() => result.current.handleCreateNote("vault-1", "z/Later"));

    mockedApiFetch.mockResolvedValueOnce(answers("later"));
    expect((await later())?.slug).toBe("later");

    act(() => result.current.openCreateDialog(""));
    expect(result.current.noteActionInitialName).toBeUndefined();
  });
});

describe("useNoteActions: Move names where it took the note (#627)", () => {
  it("leaves the old and new path in the router state of the note it opens", async () => {
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse({
        vault_id: "vault-1",
        ok: true,
        slug: "plan",
        relative_path: "b/Plan",
        content_hash: "h2",
        quality_warnings: [],
        rewritten_notes: 0,
        moved_assets: 0,
        trashed_path: null,
        layer: null,
      }),
    );
    let seenState: unknown = null;
    const Probe = () => {
      seenState = useLocation().state;
      return null;
    };
    const { result } = renderHook(
      () =>
        useNoteActions({
          activeNote: {
            vaultId: "vault-1",
            title: "Plan",
            slug: "plan",
            relativePath: "z/Plan",
            exportContent: "",
            contentHash: "h1",
          },
          vaults: [healthyVault("Alpha")],
          refreshVault: vi.fn().mockResolvedValue(undefined),
          setWriteNotice: vi.fn(),
        }),
      {
        wrapper: ({ children }: { children: ReactNode }) => (
          <MemoryRouter>
            <Probe />
            {children}
          </MemoryRouter>
        ),
      },
    );

    await act(async () => {
      await result.current.handleMoveNote("b");
    });

    expect(seenState).toEqual({ movedFrom: "z/Plan", movedTo: "b/Plan" });
  });
});

describe("useNoteActions: links after a note takes its files along (#874)", () => {
  type Actions = ReturnType<typeof useNoteActions>;
  it.each<[string, (actions: Actions) => Promise<void>]>([
    ["rename", (actions) => actions.handleRenameNote("New")],
    ["move", (actions) => actions.handleMoveNote("b")],
    ["archive", (actions) => actions.handleArchiveNote()],
  ])("asks again what links resolve to after a %s", async (kind, run) => {
    const target = `Linked ${kind}`;
    const answers = (slug: string) =>
      jsonResponse({
        vault_id: "vault-1",
        results: [{ target, slug, archived: false }],
      });
    const linked = async () =>
      (await resolveNoteTargets("vault-1", "Home", [target])).get(target)?.slug;
    mockedApiFetch.mockResolvedValueOnce(answers("before"));
    expect(await linked()).toBe("before");

    const { result } = renderHook(
      () =>
        useNoteActions({
          activeNote: {
            vaultId: "vault-1",
            title: "Plan",
            slug: "plan",
            relativePath: "a/Plan",
            exportContent: "",
            contentHash: "h1",
          },
          vaults: [healthyVault("Alpha")],
          refreshVault: vi.fn().mockResolvedValue(undefined),
          setWriteNotice: vi.fn(),
        }),
      { wrapper },
    );
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse({
        vault_id: "vault-1",
        ok: true,
        slug: "plan",
        relative_path: "b/Plan",
        content_hash: "h2",
        quality_warnings: [],
        rewritten_notes: 0,
        moved_assets: 1,
        trashed_path: null,
        layer: null,
      }),
    );
    await act(() => run(result.current));

    mockedApiFetch.mockResolvedValueOnce(answers("after"));
    expect(await linked()).toBe("after");
  });
});

describe("useNoteActions: undoing a delete (#848)", () => {
  const TRASHED = ".hatchdoor-trash/z/Plan";

  function outcome(over: Record<string, unknown> = {}) {
    return {
      vault_id: "vault-1",
      ok: true,
      slug: "plan",
      relative_path: "z/Plan",
      content_hash: null,
      quality_warnings: [],
      rewritten_notes: 0,
      moved_assets: 0,
      trashed_path: null,
      layer: null,
      ...over,
    };
  }

  /** The hook with the real notice state, after a delete that worked. */
  async function afterDelete(over: Record<string, unknown> = {}) {
    const refreshVault = vi.fn().mockResolvedValue(undefined);
    const onDemoRefusal = vi.fn().mockReturnValue(false);
    const { result, rerender } = renderHook(
      ({ refreshVault }: { refreshVault: () => Promise<void> }) => {
        const mode = useWriteMode(undefined);
        const actions = useNoteActions({
          activeNote: {
            vaultId: "vault-1",
            title: "Plan",
            slug: "plan",
            relativePath: "z/Plan",
            exportContent: "",
            contentHash: "h1",
          },
          vaults: [healthyVault("Alpha")],
          refreshVault,
          setWriteNotice: mode.setWriteNotice,
          onDemoRefusal,
        });
        const { pathname, state } = useLocation();
        return { mode, actions, path: pathname, state };
      },
      { wrapper, initialProps: { refreshVault } },
    );
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse(outcome({ trashed_path: TRASHED, ...over })),
    );
    await act(() => result.current.actions.handleDeleteNote());
    expect(result.current.path).toBe("/");
    refreshVault.mockClear();
    mockedApiFetch.mockClear();
    return { result, rerender, refreshVault, onDemoRefusal };
  }

  function pressUndo(result: {
    current: { mode: ReturnType<typeof useWriteMode> };
  }) {
    const action = result.current.mode.writeNotice?.action;
    expect(action?.label).toBe("Undo");
    return act(() => action!.run());
  }

  it("offers Undo on the delete's notice, and Undo brings the note back and opens it", async () => {
    const { result, refreshVault } = await afterDelete({
      rewritten_notes: 2,
      moved_assets: 1,
    });
    expect(result.current.mode.writeNotice?.message).toBe(
      "Updated 2 notes using its files. Moved 1 asset. Moved to trash: .hatchdoor-trash/z/Plan.",
    );
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse(
        outcome({
          moved_assets: 1,
          rewritten_notes: 1,
          quality_warnings: ["'Old' was left as it is: it is not text."],
        }),
      ),
    );

    await pressUndo(result);

    const [url, init] = mockedApiFetch.mock.calls[0] ?? [];
    expect(url).toBe("/api/v1/vaults/vault-1/undo-delete");
    expect(init?.method).toBe("POST");
    expect(JSON.parse(String(init?.body))).toEqual({ trashed_path: TRASHED });
    expect(refreshVault).toHaveBeenCalledTimes(1);
    expect(result.current.path).toBe("/v/vault-1/n/plan");
    expect(result.current.mode.writeNotice).toEqual({
      message:
        "Put back z/Plan with 1 file. 'Old' was left as it is: it is not text.",
      action: undefined,
    });
  });

  it("opens the note as restored, so a namesake on screen at its address makes way", async () => {
    const { result } = await afterDelete();
    mockedApiFetch.mockResolvedValueOnce(jsonResponse(outcome()));

    await pressUndo(result);

    expect(result.current.path).toBe("/v/vault-1/n/plan");
    expect(result.current.state).toEqual({ restored: true });
  });

  it("asks again what links resolve to, after the delete and after the Undo", async () => {
    const answers = (slug: string | null) =>
      jsonResponse({
        vault_id: "vault-1",
        results: [{ target: "Plan", slug, archived: false }],
      });
    const plan = async () =>
      (await resolveNoteTargets("vault-1", "Home.md", ["Plan"])).get("Plan");
    mockedApiFetch.mockResolvedValueOnce(answers("plan"));
    expect((await plan())?.slug).toBe("plan");

    const { result } = await afterDelete();
    mockedApiFetch.mockResolvedValueOnce(answers(null));
    expect(await plan()).toBeNull();

    mockedApiFetch.mockResolvedValueOnce(jsonResponse(outcome()));
    await pressUndo(result);
    mockedApiFetch.mockResolvedValueOnce(answers("plan"));
    expect((await plan())?.slug).toBe("plan");
  });

  it("reloads what is on screen when Undo is pressed, not what was at the delete", async () => {
    const { result, rerender, refreshVault } = await afterDelete();
    const inNewScope = vi.fn().mockResolvedValue(undefined);
    rerender({ refreshVault: inNewScope });
    mockedApiFetch.mockResolvedValueOnce(jsonResponse(outcome()));

    await pressUndo(result);

    expect(inNewScope).toHaveBeenCalledTimes(1);
    expect(refreshVault).not.toHaveBeenCalled();
  });

  it("leaves a newer delete's notice alone when an older Undo finishes after it", async () => {
    const { result } = await afterDelete();
    let answer: (response: Response) => void = () => {};
    mockedApiFetch.mockReturnValueOnce(
      new Promise<Response>((resolve) => {
        answer = resolve;
      }),
    );
    const first = result.current.mode.writeNotice!.action!;
    let running: Promise<void> = Promise.resolve();
    act(() => {
      running = first.run();
    });
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse(outcome({ trashed_path: ".hatchdoor-trash/z/Other" })),
    );
    await act(() => result.current.actions.handleDeleteNote());

    await act(async () => {
      answer(jsonResponse(outcome()));
      await running;
    });

    expect(result.current.mode.writeNotice?.message).toContain("z/Other");
    expect(result.current.mode.writeNotice?.action).not.toBe(first);
    expect(result.current.path).toBe("/");
  });

  it("keeps Undo when the old path is taken, and says what the server said", async () => {
    const { result, refreshVault } = await afterDelete();
    const said =
      "Nothing was changed: something else is at 'z/Plan.md' now. The deleted note is still in the trash at '.hatchdoor-trash/z/Plan.md'.";
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse({ code: "write_conflict", message: said }, 409),
    );

    await pressUndo(result);

    expect(result.current.mode.writeNotice?.message).toBe(said);
    expect(result.current.mode.writeNotice?.action?.label).toBe("Undo");
    expect(result.current.path).toBe("/");
    expect(refreshVault).not.toHaveBeenCalled();
  });

  it("drops Undo once the server can no longer do it", async () => {
    const { result } = await afterDelete();
    const said =
      "This delete can no longer be undone. Look in the trash at '.hatchdoor-trash/z/Plan.md'.";
    mockedApiFetch.mockResolvedValueOnce(
      jsonResponse({ code: "undo_unavailable", message: said }, 409),
    );

    await pressUndo(result);

    expect(result.current.mode.writeNotice).toEqual({
      message: said,
      action: undefined,
    });
  });

  it("leaves a demo refusal to the shell", async () => {
    const { result, onDemoRefusal } = await afterDelete();
    onDemoRefusal.mockReturnValue(true);
    mockedApiFetch.mockResolvedValueOnce(demoReadOnlyResponse());

    await pressUndo(result);

    expect(onDemoRefusal).toHaveBeenCalledTimes(1);
    expect(result.current.path).toBe("/");
  });

  it("holds Undo through a save with nothing to report, until another notice or the ×", async () => {
    const { result } = await afterDelete();

    act(() => result.current.mode.setWriteNotice(null));
    expect(result.current.mode.writeNotice?.action?.label).toBe("Undo");

    act(() => result.current.mode.setWriteNotice("Copied the note's text."));
    expect(result.current.mode.writeNotice).toEqual({
      message: "Copied the note's text.",
      action: undefined,
    });
    act(() => result.current.mode.setWriteNotice(null));
    expect(result.current.mode.writeNotice).toBeNull();

    act(() =>
      result.current.mode.setWriteNotice("Moved.", {
        label: "Undo",
        run: async () => {},
      }),
    );
    act(() => result.current.mode.dismissWriteNotice());
    expect(result.current.mode.writeNotice).toBeNull();
  });
});
