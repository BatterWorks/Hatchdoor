// Where text goes when the reader leaves a note with the caret still in it
// (#901). The page is reused from note to note, so for one render it holds the
// note being left under the address being opened.

import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { loadNoteDraft } from "../lib/writeDrafts";
import { NotePage } from "./NotePage";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const HELD = /An unsaved edit to this note is being held/;
const RESTORED = /Restored an edit that had not reached the vault yet/;
const TYPED = "Typed at the last moment.\n";

type File = { content: string; hash: string };

/** Notes on disk by `<vault>/<slug>`, each at `<slug>.md` in its Vault. A
 * write is checked against the hash on disk, as the server does. */
function serve(files: Record<string, File>) {
  const server = {
    files,
    refuseWrites: false,
    /** Awaited before a write is applied, reads answering meanwhile. */
    beforeWrite: undefined as Promise<void> | undefined,
    writes: 0,
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const [, vaultId, slug] =
      /\/vaults\/([^/]+)\/notes\/([^/?]+)$/.exec(url) ?? [];
    const file = files[`${vaultId}/${slug}`];
    if (file && init?.method === "PUT") {
      server.writes += 1;
      await server.beforeWrite;
      if (server.refuseWrites) {
        return json({ code: "vault_unavailable", message: "Unavailable" }, 503);
      }
      const sent = JSON.parse(String(init.body));
      if (sent.expected_content_hash !== file.hash) {
        return json({ message: "changed on disk" }, 409);
      }
      file.content = sent.content;
      file.hash = `${file.hash}+`;
      return json({
        vault_id: vaultId,
        ok: true,
        slug,
        relative_path: `${slug}.md`,
        content_hash: file.hash,
      });
    }
    if (file) {
      return json({
        vault_id: vaultId,
        note: {
          title: slug,
          slug,
          relative_path: `${slug}.md`,
          content: file.content,
          content_hash: file.hash,
          layer: null,
        },
      });
    }
    if (url.includes("/links")) {
      return json({ vault_id: vaultId, outgoing: [], backlinks: [] });
    }
    if (url.includes("/resolve-batch")) {
      return json({ results: [] });
    }
    return json({ error: "not found" }, 404);
  });
  return server;
}

/** Opens `first`, then `second`, so Back leads from one to the other. */
function openBoth(first: string, second: string) {
  const address = (note: string) => `/v/${note.replace("/", "/n/")}`;
  const router = createMemoryRouter(
    [
      {
        path: "/v/:vaultId/n/:slug",
        element: (
          <NotePage
            onActiveNoteChange={vi.fn()}
            onTagSelect={vi.fn()}
            propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
            vaultRevision={null}
            writeEnabled={true}
            editRequestId={0}
            vaults={[]}
          />
        ),
      },
    ],
    { initialEntries: [address(first), address(second)] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

const editor = () => screen.findByRole("textbox", { name: "Note body" });

async function typeWithTheCaretIn(text: string) {
  const content = await editor();
  act(() => content.focus());
  const view = EditorView.findFromDOM(content)!;
  act(() =>
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
    }),
  );
  expect(content).toHaveFocus();
}

beforeEach(() => {
  // A browser blurs a focused element as it is taken out of the page; jsdom
  // only moves the focus. That blur is what commits the text on the way out.
  const removeChild = Node.prototype.removeChild;
  vi.spyOn(Node.prototype, "removeChild").mockImplementation(function <
    T extends Node,
  >(this: Node, child: T): T {
    const focused = document.activeElement;
    if (focused && focused !== document.body && child.contains(focused)) {
      focused.dispatchEvent(new FocusEvent("blur"));
    }
    return removeChild.call(this, child) as T;
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("leaving a note with the caret still in it (#901)", () => {
  // The same text in both files is the worst case: a draft filed under the
  // wrong one would match its version and be saved into it.
  const notes = () => ({
    "vault-a/README": { content: "The same text.\n", hash: "same" },
    "vault-b/README": { content: "The same text.\n", hash: "same" },
    "vault-b/Other": { content: "The same text.\n", hash: "same" },
  });

  it.each([
    ["the other Vault's note on Back", "vault-a/README", "vault-b/README"],
    ["the other Vault's note on Forward", "vault-b/README", "vault-a/README"],
    ["another note of the Vault on Back", "vault-b/Other", "vault-b/README"],
    ["another note of the Vault on Forward", "vault-b/README", "vault-b/Other"],
  ])(
    "saves the text where it was typed, not in %s",
    async (_, first, second) => {
      const forward = first === "vault-b/README";
      const other = forward ? second : first;
      const [otherVault, otherSlug] = other.split("/");
      const server = serve(notes());
      const router = openBoth(first, second);
      if (forward) {
        await editor();
        await act(() => router.navigate(-1));
      }
      await typeWithTheCaretIn(TYPED);
      await act(() => router.navigate(forward ? 1 : -1));

      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(TYPED),
      );
      expect(await editor()).toHaveTextContent("The same text.");
      expect(loadNoteDraft(otherVault, `${otherSlug}.md`)).toBeNull();
      expect(loadNoteDraft("vault-b", "README.md")).toBeNull();
      expect(screen.queryByText(HELD)).not.toBeInTheDocument();
      expect(screen.queryByText(RESTORED)).not.toBeInTheDocument();
      expect(server.files[other].content).toBe("The same text.\n");
    },
  );

  it.each([
    ["another Vault", "vault-a/README", "vault-a", "README.md"],
    ["the same Vault", "vault-b/Other", "vault-b", "Other.md"],
  ])(
    "finds the text again on returning from %s when its save failed",
    async (_where, other, otherVault, otherPath) => {
      const server = serve(notes());
      server.refuseWrites = true;
      const router = openBoth(other, "vault-b/README");
      await typeWithTheCaretIn(TYPED);
      await act(() => router.navigate(-1));

      expect(await editor()).toHaveTextContent("The same text.");
      expect(loadNoteDraft(otherVault, otherPath)).toBeNull();
      expect(loadNoteDraft("vault-b", "README.md")?.content).toBe(TYPED);

      server.refuseWrites = false;
      await act(() => router.navigate(1));
      expect(await screen.findByText(RESTORED)).toBeInTheDocument();
      expect(await editor()).toHaveTextContent("Typed at the last moment.");
      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(TYPED),
      );
      expect(server.files[other].content).toBe("The same text.\n");
    },
  );

  // The return reads the note before the save on the way out is applied, and
  // restores its text. It has to know that save as this note's own, or it
  // sends the text again and is refused for its own edit (#803).
  it.each(["vault-a/README", "vault-b/Other"])(
    "takes over the save still out on a quick return from %s",
    async (other) => {
      const server = serve(notes());
      let apply = () => {};
      server.beforeWrite = new Promise((resolve) => (apply = resolve));
      const router = openBoth(other, "vault-b/README");
      await typeWithTheCaretIn(TYPED);
      await act(() => router.navigate(-1));
      expect(await editor()).toHaveTextContent("The same text.");
      await act(() => router.navigate(1));
      expect(await screen.findByText(RESTORED)).toBeInTheDocument();
      await act(async () => apply());

      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(TYPED),
      );
      await waitFor(() =>
        expect(loadNoteDraft("vault-b", "README.md")).toBeNull(),
      );
      expect(server.writes).toBe(1);
      expect(
        screen.queryByText(/This note changed somewhere else/),
      ).not.toBeInTheDocument();
      expect(server.files[other].content).toBe("The same text.\n");
    },
  );

  // Text typed behind a save still out stays held for its note, which sends it
  // on the next visit (#695). It must be that note's, whatever opened next.
  it.each([
    ["vault-a/README", "vault-a", "README.md"],
    ["vault-b/Other", "vault-b", "Other.md"],
  ])(
    "holds text typed behind an earlier save for its own note, leaving for %s",
    async (other, otherVault, otherPath) => {
      const server = serve(notes());
      let apply = () => {};
      server.beforeWrite = new Promise((resolve) => (apply = resolve));
      const router = openBoth(other, "vault-b/README");
      await typeWithTheCaretIn("An earlier edit.\n");
      const content = await editor();
      act(() => content.blur());
      await waitFor(() => expect(server.writes).toBe(1));
      await typeWithTheCaretIn(TYPED);
      await act(() => router.navigate(-1));
      expect(await editor()).toHaveTextContent("The same text.");
      await act(async () => apply());
      expect(loadNoteDraft("vault-b", "README.md")?.content).toBe(TYPED);
      expect(loadNoteDraft(otherVault, otherPath)).toBeNull();

      await act(() => router.navigate(1));
      expect(await screen.findByText(RESTORED)).toBeInTheDocument();
      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(TYPED),
      );
      expect(server.files[other].content).toBe("The same text.\n");
    },
  );
});
