import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { apiFetch } from "../api/api";
import { LINK_CHECK_FAILED, useCreateFromLink } from "./useCreateFromLink";

vi.mock("../api/api", async (original) => ({
  ...(await original<typeof import("../api/api")>()),
  apiFetch: vi.fn(),
}));

const mockedApiFetch = vi.mocked(apiFetch);
const LINK = { form: "markdown", target: "Projects/New.md" } as const;

function treeOf(vaultId: string, folder: string) {
  const empty = { folders: [], notes: [], files: [] };
  return new Response(
    JSON.stringify({
      data: [
        {
          vault_id: vaultId,
          tree: { name: "", ...empty, folders: [{ name: folder, ...empty }] },
        },
      ],
      partial: false,
      participants: [],
      collection_revision: 1,
    }),
    { status: 200 },
  );
}

function setup(folderPathsByVault: Record<string, string[]>) {
  const openCreateDialog = vi.fn();
  const setWriteNotice = vi.fn();
  const hook = renderHook(
    ({ dialogOpen }) =>
      useCreateFromLink({
        folderPathsByVault,
        dialogOpen,
        openCreateDialog,
        setWriteNotice,
      }),
    { initialProps: { dialogOpen: false } },
  );
  return { ...hook, openCreateDialog, setWriteNotice };
}

beforeEach(() => {
  mockedApiFetch.mockReset();
  window.history.pushState(null, "", "/v/a/n/today");
});

describe("useCreateFromLink (#851)", () => {
  it("reads the link against the folders the sidebar already holds", async () => {
    const { result, openCreateDialog } = setup({ a: ["Projects"] });

    await act(() => result.current.createNoteFromLink("a", LINK, "Day/Today"));

    expect(openCreateDialog).toHaveBeenCalledWith("Projects", "a", "New");
    expect(mockedApiFetch).not.toHaveBeenCalled();
  });

  it("fetches the folders of a Vault outside the sidebar's scope", async () => {
    mockedApiFetch.mockResolvedValueOnce(treeOf("a", "Projects"));
    const { result, openCreateDialog } = setup({ b: [] });

    await act(() => result.current.createNoteFromLink("a", LINK, "Day/Today"));

    expect(openCreateDialog).toHaveBeenCalledWith("Projects", "a", "New");
    expect(result.current.foldersByVault).toEqual({ a: ["Projects"], b: [] });
  });

  it("says so when they cannot be fetched", async () => {
    mockedApiFetch.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    const { result, openCreateDialog, setWriteNotice } = setup({});

    await act(() => result.current.createNoteFromLink("a", LINK, "Day/Today"));

    expect(setWriteNotice).toHaveBeenCalledWith(LINK_CHECK_FAILED);
    expect(openCreateDialog).not.toHaveBeenCalled();
  });

  it.each([
    ["a dialog opened", () => ({ dialogOpen: true })],
    [
      "the person left the page",
      () => {
        window.history.pushState(null, "", "/stats");
        return { dialogOpen: false };
      },
    ],
  ])("gives way when %s while it waited", async (_what, meanwhile) => {
    let answer: (response: Response) => void = () => {};
    mockedApiFetch.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    const { result, rerender, openCreateDialog } = setup({});
    let running: Promise<void> = Promise.resolve();
    act(() => {
      running = result.current.createNoteFromLink("a", LINK, "Day/Today");
    });
    rerender(meanwhile());
    await act(async () => {
      answer(treeOf("a", "Projects"));
      await running;
    });

    expect(openCreateDialog).not.toHaveBeenCalled();
  });
});
