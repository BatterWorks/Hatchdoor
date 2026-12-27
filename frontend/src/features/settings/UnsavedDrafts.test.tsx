import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  listHeldDrafts,
  loadNoteDraft,
  saveNoteDraft,
  type HeldDraft,
} from "../../lib/writeDrafts";
import type { VaultSummary } from "../../types";
import { UnsavedDrafts } from "./UnsavedDrafts";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function vault(id: string, name: string): VaultSummary {
  return {
    vault_id: id,
    name,
    enabled: true,
    exclude_patterns: [],
    credential_configured: false,
    activation: "active",
    local_content: "read_write",
    search: "ready",
    git: "disabled",
    watcher: "running",
    capabilities: { mutate: true } as VaultSummary["capabilities"],
  } as VaultSummary;
}

const noteDraft: HeldDraft = {
  id: "note:orphaned",
  kind: "note",
  slug: "orphaned",
  content: "some unsaved text",
  baseContentHash: "abc",
  savedAt: Date.now() - 60_000,
};

const createDraft: HeldDraft = {
  id: "create",
  kind: "create",
  folder: "10-topics",
  name: "In Progress",
  content: "half-written note",
  savedAt: Date.now() - 60_000,
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("UnsavedDrafts (#151)", () => {
  it("restores a note draft into the destination Vault and discards the held copy", async () => {
    const v = vault("vault-1", "Alpha");
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({
        vault_id: v.vault_id,
        note: {
          slug: "orphaned",
          relative_path: "Notes/Orphaned",
          content_hash: "fresh-hash",
        },
      }),
    );
    const onDiscard = vi.fn();

    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[v]}
          onDiscard={onDiscard}
        />
      </MemoryRouter>,
    );

    // A single Vault pre-fills the destination.
    expect(screen.getByLabelText("Destination Vault")).toHaveValue("vault-1");

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));

    await waitFor(() =>
      expect(onDiscard).toHaveBeenCalledWith("note:orphaned"),
    );
    const stored = window.localStorage.getItem(
      "hatchdoor:draft:note-path:vault-1:Notes/Orphaned",
    );
    expect(stored).toContain("some unsaved text");
    // The draft's own baseContentHash survives restore — never the
    // destination note's freshly fetched hash — so the existing stale-draft
    // comparison in NotePage still fires correctly (#151 spec review).
    expect(stored).toContain('"baseContentHash":"abc"');
  });

  it("moves the draft in its place to Settings, on the same version too (#1006)", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ note: { slug: "orphaned", relative_path: "Orphaned" } }),
    );
    saveNoteDraft("work", "Orphaned", {
      vaultId: "work",
      relativePath: "Orphaned",
      content: "typed in another tab",
      baseContentHash: "abc",
      savedAt: 1,
      writer: { tab: "another tab", visit: 1 },
    });
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[vault("work", "Work")]}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    await waitFor(() =>
      expect(loadNoteDraft("work", "Orphaned")?.content).toBe(
        "some unsaved text",
      ),
    );
    expect(listHeldDrafts()).toMatchObject([
      { content: "typed in another tab" },
    ]);
  });

  it("keeps the held draft when preserving a destination draft exhausts storage", async () => {
    const v = vault("vault-1", "Alpha");
    saveNoteDraft(v.vault_id, "Notes/Orphaned", {
      vaultId: v.vault_id,
      relativePath: "Notes/Orphaned",
      content: "destination edit",
      baseContentHash: "another-base",
      savedAt: 1,
    });
    const store = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (key.startsWith("hatchdoor:heldDraft:"))
        throw new DOMException("full", "QuotaExceededError");
      store.call(this, key, value);
    });
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({
        note: { slug: "orphaned", relative_path: "Notes/Orphaned" },
      }),
    );
    const onDiscard = vi.fn();
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[v]}
          onDiscard={onDiscard}
        />
      </MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Restore" }),
      ).not.toBeDisabled(),
    );
    expect(onDiscard).not.toHaveBeenCalled();
    expect(
      await screen.findByText(
        "This draft could not be written. It is still held here.",
      ),
    ).toBeInTheDocument();
    expect(loadNoteDraft(v.vault_id, "Notes/Orphaned")?.content).toBe(
      "destination edit",
    );
  });

  it("offers a different Vault or a new note when the destination has no such note", async () => {
    const v = vault("vault-1", "Alpha");
    vi.spyOn(globalThis, "fetch").mockResolvedValue(jsonResponse({}, 404));
    const onRestoreCreateDraft = vi.fn().mockResolvedValue(true);
    const onDiscard = vi.fn();

    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[v]}
          onRestoreCreateDraft={onRestoreCreateDraft}
          onDiscard={onDiscard}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));

    await screen.findByText(/has no note at/);
    fireEvent.click(
      screen.getByRole("button", { name: "restore it as a new note here" }),
    );

    expect(onRestoreCreateDraft).toHaveBeenCalledWith(
      "vault-1",
      "",
      "orphaned",
      "some unsaved text",
    );
    await waitFor(() =>
      expect(onDiscard).toHaveBeenCalledWith("note:orphaned"),
    );
  });

  it("restores a create draft directly without checking for an existing note", async () => {
    const v = vault("vault-1", "Alpha");
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const onRestoreCreateDraft = vi.fn().mockResolvedValue(true);
    const onDiscard = vi.fn();

    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[createDraft]}
          vaults={[v]}
          onRestoreCreateDraft={onRestoreCreateDraft}
          onDiscard={onDiscard}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));

    expect(fetchSpy).not.toHaveBeenCalled();
    await waitFor(() => expect(onDiscard).toHaveBeenCalledWith("create"));
    expect(onRestoreCreateDraft).toHaveBeenCalledWith(
      "vault-1",
      "10-topics",
      "In Progress",
      "half-written note",
    );
  });

  it("discards only after confirmation", () => {
    const v = vault("vault-1", "Alpha");
    const onDiscard = vi.fn();
    vi.spyOn(window, "confirm").mockReturnValueOnce(false);

    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[v]}
          onDiscard={onDiscard}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect(onDiscard).not.toHaveBeenCalled();

    vi.spyOn(window, "confirm").mockReturnValueOnce(true);
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect(onDiscard).toHaveBeenCalledWith("note:orphaned");
  });

  it("does not pre-fill the destination when more than one Vault is enabled", () => {
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[vault("vault-1", "Alpha"), vault("vault-2", "Beta")]}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );

    expect(screen.getByLabelText("Destination Vault")).toHaveValue("");
    expect(screen.getByRole("button", { name: "Restore" })).toBeDisabled();
  });

  it("offers only Vaults that can take the draft, naming why the others cannot (#338)", () => {
    const readOnly = {
      ...vault("vault-2", "Beta"),
      local_content: "read_only",
      capabilities: { mutate: false } as VaultSummary["capabilities"],
    } as VaultSummary;
    const down = {
      ...vault("vault-3", "Gamma"),
      activation: "unavailable",
      local_content: "unavailable",
      capabilities: { mutate: false } as VaultSummary["capabilities"],
    } as VaultSummary;
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[vault("vault-1", "Alpha"), readOnly, down]}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );

    // The one writable Vault is the only real choice, so it is pre-filled.
    expect(screen.getByLabelText("Destination Vault")).toHaveValue("vault-1");
    expect(screen.getByRole("option", { name: "Alpha" })).toBeEnabled();
    expect(
      screen.getByRole("option", { name: "Beta (read-only)" }),
    ).toBeDisabled();
    expect(
      screen.getByRole("option", { name: "Gamma (unavailable)" }),
    ).toBeDisabled();
  });

  it("says a Vault is not answering rather than asking for a retry that cannot work (#338)", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ code: "vault_unavailable" }, 503),
    );
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[vault("vault-1", "Alpha")]}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    expect(await screen.findByText(/not answering right now/)).toBeVisible();
  });

  it("says a note too large to open is too large, not worth a retry (#636)", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ code: "note_too_large" }, 413),
    );
    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[noteDraft]}
          vaults={[vault("vault-1", "Alpha")]}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    expect(await screen.findByText(/too large for Hatchdoor/)).toBeVisible();
  });

  // #627: a draft held by path names a file. A root note's path can equal a
  // namesake's slug, so restore asks who is at the path, never the slug.
  it("looks a path-held draft up by its path, not as a slug", async () => {
    const v = vault("vault-1", "Alpha");
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(
        async (input: RequestInfo | URL, init?: RequestInit) => {
          const url = String(input);
          if (url.includes("/resolve-batch")) {
            const body = JSON.parse(String(init?.body)) as {
              note_link_targets: string[];
            };
            return jsonResponse({
              vault_id: "vault-1",
              results: [],
              note_link_results: body.note_link_targets.map((target) => ({
                target,
                slug: null,
                archived: false,
              })),
            });
          }
          return jsonResponse({
            note: { slug: "todo", relative_path: "x/todo" },
          });
        },
      );
    const onRestoreCreateDraft = vi.fn().mockResolvedValue(true);

    render(
      <MemoryRouter>
        <UnsavedDrafts
          drafts={[
            {
              id: "note-path:vault-1:todo:1",
              kind: "note",
              slug: "todo",
              relativePath: "todo",
              content: "typed into the root todo",
              baseContentHash: "h",
              savedAt: Date.now(),
            },
          ]}
          vaults={[v]}
          onRestoreCreateDraft={onRestoreCreateDraft}
          onDiscard={vi.fn()}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    await screen.findByText(/has no note at/);
    expect(
      fetchMock.mock.calls.some(([input]) => String(input).includes("/notes/")),
    ).toBe(false);

    fireEvent.click(
      screen.getByRole("button", { name: "restore it as a new note here" }),
    );
    expect(onRestoreCreateDraft).toHaveBeenCalledWith(
      "vault-1",
      "",
      "todo",
      "typed into the root todo",
    );
  });
});
