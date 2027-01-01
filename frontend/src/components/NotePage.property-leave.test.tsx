// What happens to a property value typed just before its note is left (#974).
// Unlike the body's editor, a field React takes out of the page reports no
// loss of focus, so nothing used to hand its value over.

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { StrictMode } from "react";
import { createMemoryRouter, Link, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { loadNoteDraft } from "../lib/writeDrafts";
import { resetNoteSaves } from "../hooks/useNoteAutosave";
import { withoutTimer } from "../test/timing";
import { NotePage } from "./NotePage";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const RESTORED = /Restored an edit that had not reached the vault yet/;
const OPEN = "---\nstatus: open\n---\nThe same text.\n";
const DONE = "---\nstatus: done\n---\nThe same text.\n";

/** Notes on disk by `<vault>/<slug>`. A write is checked against the hash on
 * disk, as the server does. */
function serve() {
  const file = () => ({ content: OPEN, hash: "same" });
  const server = {
    files: {
      "vault-a/README": file(),
      "vault-b/README": file(),
      "vault-b/Other": file(),
    } as Record<string, { content: string; hash: string }>,
    refuseWrites: false,
    writes: [] as RequestInit[],
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const [, vaultId, slug] =
      /\/vaults\/([^/]+)\/notes\/([^/?]+)$/.exec(url) ?? [];
    const file = server.files[`${vaultId}/${slug}`];
    if (file && init?.method === "PUT") {
      server.writes.push(init);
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
        relative_path: slug,
        content_hash: file.hash,
      });
    }
    if (file) {
      return json({
        vault_id: vaultId,
        note: {
          title: slug,
          slug,
          relative_path: slug,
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

const NOTE = "/v/vault-b/n/README";

function open(entries: string[], { strict = false } = {}) {
  const router = createMemoryRouter(
    [
      { path: "/", element: <Link to={NOTE}>home</Link> },
      { path: "/settings", element: <p>settings</p> },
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
    { initialEntries: entries },
  );
  const page = <RouterProvider router={router} />;
  render(strict ? <StrictMode>{page}</StrictMode> : page);
  return router;
}

const editor = () => screen.findByRole("textbox", { name: "Note body" });

async function openField() {
  await editor();
  fireEvent.click(screen.getByText("open"));
  return screen.getByRole("textbox", { name: "Editing status" });
}

async function typeStatus(value: string) {
  fireEvent.change(await openField(), { target: { value } });
}

const settle = () => act(() => new Promise((r) => setTimeout(r, 30)));

beforeEach(() => {
  window.localStorage.setItem(NOTE_PROPERTIES_COLLAPSED_KEY, "0");
  window.localStorage.setItem(`${NOTE_PROPERTIES_COLLAPSED_KEY}.mobile`, "0");
});

afterEach(() => {
  cleanup();
  resetNoteSaves();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("leaving a note with the caret in a property (#974)", () => {
  it.each([
    ["another note", "/v/vault-b/n/Other"],
    ["a note of another Vault", "/v/vault-a/n/README"],
    ["Home", "/"],
    ["Settings", "/settings"],
  ])("saves the value in its own note on going to %s", async (_, other) => {
    const server = serve();
    const router = open([other, NOTE]);
    await typeStatus("done");
    await act(() => router.navigate(-1));

    await waitFor(() =>
      expect(server.files["vault-b/README"].content).toBe(DONE),
    );
    await settle();
    expect(server.writes).toHaveLength(1);
    expect(server.files["vault-a/README"].content).toBe(OPEN);
    expect(server.files["vault-b/Other"].content).toBe(OPEN);
    expect(loadNoteDraft("vault-b", "README")).toBeNull();
    expect(loadNoteDraft("vault-a", "README")).toBeNull();
    expect(loadNoteDraft("vault-b", "Other")).toBeNull();
  });

  it.each(["/v/vault-b/n/Other", "/v/vault-a/n/README", "/"])(
    "finds the value again on returning from %s when its save failed",
    async (other) => {
      const server = serve();
      server.refuseWrites = true;
      const router = open([other, NOTE]);
      await typeStatus("done");
      await act(() => router.navigate(-1));
      await settle();
      expect(loadNoteDraft("vault-b", "README")?.content).toBe(DONE);

      server.refuseWrites = false;
      await act(() => router.navigate(1));
      expect(await screen.findByText(RESTORED)).toBeInTheDocument();
      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(DONE),
      );
    },
  );

  it("writes nothing when the field was opened and not changed", async () => {
    const server = serve();
    const router = open(["/v/vault-b/n/Other", NOTE]);
    await openField();
    await act(() => router.navigate(-1));
    await settle();
    expect(server.writes).toHaveLength(0);
    expect(loadNoteDraft("vault-b", "README")).toBeNull();
  });

  it("saves once when Enter closed the field", async () => {
    const server = serve();
    open([NOTE]);
    await typeStatus("done");
    fireEvent.keyDown(screen.getByRole("textbox", { name: /Editing/ }), {
      key: "Enter",
    });
    await settle();
    expect(server.writes).toHaveLength(1);
    expect(server.files["vault-b/README"].content).toBe(DONE);
  });

  it("opens the field in development's double mount too", async () => {
    serve();
    open([NOTE], { strict: true });
    expect(await openField()).toHaveFocus();
  });

  // Text that reached the body while the field was open, as an upload that
  // finishes late puts its embed there, is not in the note the field read.
  it("keeps body text that landed while the field was open", async () => {
    const server = serve();
    const router = open(["/", NOTE]);
    await typeStatus("done");
    const view = EditorView.findFromDOM(await editor())!;
    act(() => view.dispatch({ changes: { from: 0, insert: "Late. " } }));
    await act(() => router.navigate(-1));
    await waitFor(() =>
      expect(server.files["vault-b/README"].content).toBe(
        "---\nstatus: done\n---\nLate. The same text.\n",
      ),
    );
  });
});

describe("closing or hiding the page with the caret in a property (#974)", () => {
  it("asks before the page closes, and keeps the value", async () => {
    const server = serve();
    open([NOTE]);
    await typeStatus("done");

    const leaving = new Event("beforeunload", { cancelable: true });
    act(() => void window.dispatchEvent(leaving));
    expect(leaving.defaultPrevented).toBe(true);

    act(() => void window.dispatchEvent(new Event("pagehide")));
    expect(loadNoteDraft("vault-b", "README")?.content).toBe(DONE);
    // The send outlives the page, as the body's does (#330).
    expect(server.writes.map(({ keepalive }) => keepalive)).toEqual([true]);
  });

  it("sends the value when the reader stays, then leaves at once", async () => {
    const server = serve();
    const router = open(["/v/vault-b/n/Other", NOTE]);
    await typeStatus("done");
    act(
      () =>
        void window.dispatchEvent(
          new Event("beforeunload", { cancelable: true }),
        ),
    );
    await act(() => router.navigate(-1));
    await waitFor(() =>
      expect(server.files["vault-b/README"].content).toBe(DONE),
    );
    expect(server.writes).toHaveLength(1);
  });

  it("does not ask when nothing was changed", async () => {
    serve();
    open([NOTE]);
    await openField();
    const leaving = new Event("beforeunload", { cancelable: true });
    act(() => void window.dispatchEvent(leaving));
    expect(leaving.defaultPrevented).toBe(false);
  });

  // Most browsers blur the field first, which saves it already. One that only
  // hides the page, as a phone changing apps can, gets the same.
  it.each(["a blur", "Back"])(
    "saves when the page is hidden without a blur, and can carry on, to %s",
    async (how) => {
      const server = serve();
      const router = open(["/", NOTE]);
      const pauseEnds = withoutTimer(2_000);
      await typeStatus("done");
      const visibility = vi
        .spyOn(document, "visibilityState", "get")
        .mockReturnValue("hidden");
      act(() => void document.dispatchEvent(new Event("visibilitychange")));
      visibility.mockRestore();
      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(DONE),
      );
      expect(pauseEnds).toHaveBeenCalled();

      // Back to what the note said at first: still an edit of what was saved.
      const field = screen.getByRole("textbox", { name: "Editing status" });
      expect(field).toHaveValue("done");
      fireEvent.change(field, { target: { value: "open" } });
      if (how === "a blur") {
        fireEvent.blur(field);
      } else {
        await act(() => router.navigate(-1));
      }
      await waitFor(() =>
        expect(server.files["vault-b/README"].content).toBe(OPEN),
      );
    },
  );
});
