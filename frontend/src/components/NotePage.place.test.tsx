// What the note page tells the shell about the reader's place, and the match
// the reader is on while the note changes under a search (#855).

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { createRef } from "react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { NotePage, type NotePlaceHandle } from "./NotePage";

const VAULT = "vault-1";
const BODY = "# Home\n\nquokka one\n\nquokka two\n\n## Last\n\nquokka three\n";
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

/** Serves two notes; a read waits for `gate` when one is given. */
function serve(gate?: Promise<void>, status = 200) {
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const slug = /\/notes\/([^/?]+)$/.exec(url)?.[1];
    if (init?.method === "PUT") {
      return json({
        vault_id: VAULT,
        ok: true,
        slug: "home",
        relative_path: "home.md",
        content_hash: "hash-2",
        quality_warnings: [],
        rewritten_notes: 0,
        moved_assets: 0,
      });
    }
    if (slug) {
      await gate;
      return status === 200
        ? json({
            vault_id: VAULT,
            note: {
              title: slug,
              slug,
              relative_path: `${slug}.md`,
              content: BODY,
              content_hash: "hash-1",
              layer: null,
            },
          })
        : json({ error: "boom" }, status);
    }
    if (url.includes("/links")) {
      return json({ vault_id: VAULT, outgoing: [], backlinks: [] });
    }
    if (url.includes("/resolve-batch")) {
      return json({ vault_id: VAULT, results: [] });
    }
    return json({ error: "not found" }, 404);
  });
}

function open(address = "home") {
  const placeRef = createRef<NotePlaceHandle>();
  const router = createMemoryRouter(
    [
      {
        path: "/v/:vaultId/n/:slug",
        element: (
          <NotePage
            placeRef={placeRef}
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
    { initialEntries: [`/v/${VAULT}/n/${address}`] },
  );
  const utils = render(
    <div className="note-pane">
      <RouterProvider router={router} />
    </div>,
  );
  return { ...utils, router, place: () => placeRef.current! };
}

const PLACE = { line: 3, text: "quokka one", offset: 0, tail: false };
const editor = () => screen.findByRole("textbox", { name: "Note body" });

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("NotePage's place (#855)", () => {
  it("is loading until the note is read, then there", async () => {
    let read = () => {};
    serve(new Promise<void>((resolve) => (read = resolve)));
    const { place } = open();
    expect(place().read()).toBeNull();
    expect(place().returnTo(PLACE)).toBe("loading");
    read();
    await editor();
    expect(place().returnTo(PLACE)).toBe("there");
    expect(place().read()).toMatchObject({ text: "# Home", tail: false });
  });

  it("has no editor in Reading, nor for a note that cannot be read", async () => {
    serve();
    const { place } = open();
    await editor();
    fireEvent.click(screen.getByRole("button", { name: "Reading" }));
    expect(place().read()).toBeNull();
    expect(place().returnTo(PLACE)).toBe("no-editor");
    cleanup();

    serve(undefined, 500);
    const failed = open();
    await waitFor(() =>
      expect(failed.place().returnTo(PLACE)).toBe("no-editor"),
    );
  });

  it("brings back the space a heading jump had added under the note", async () => {
    serve();
    const { place, container } = open();
    await editor();
    const tail = () =>
      container.querySelector(".note-content")?.getAttribute("data-tail");
    expect(tail()).toBe("false");
    act(() => {
      place().returnTo({ ...PLACE, tail: true });
    });
    expect(tail()).toBe("true");
    expect(place().read()?.tail).toBe(true);
  });
});

describe("the match the reader is on (#855)", () => {
  const next = () =>
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
  const current = () =>
    document.querySelector(".active-hit")?.closest(".cm-line")?.textContent;

  it("stays when an edit is saved, and starts over in another note", async () => {
    serve();
    const { router } = open("home?q=quokka");
    const content = await editor();
    await screen.findByText("Match 1 of 3");
    next();
    expect(current()).toBe("quokka two");

    fireEvent.focus(content);
    const view = EditorView.findFromDOM(content)!;
    act(() =>
      view.dispatch({ changes: { from: view.state.doc.length, insert: "x" } }),
    );
    fireEvent.blur(content);
    next();
    // The page resolves the links of the changed text after the step.
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(screen.getByText("Match 3 of 3")).toBeInTheDocument();
    expect(current()).toBe("quokka three");

    // One match fewer: the last one left is the one the reader is on.
    act(() => {
      const from = view.state.doc.toString().indexOf("quokka three");
      view.dispatch({ changes: { from, to: from + 6, insert: "" } });
    });
    expect(screen.getByText("Match 2 of 2")).toBeInTheDocument();
    expect(current()).toBe("quokka two");

    await act(() => router.navigate(`/v/${VAULT}/n/other?q=quokka`));
    await screen.findByText("Match 1 of 3");
    expect(current()).toBe("quokka one");
  });
});
