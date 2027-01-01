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
import { createRef, StrictMode, useState } from "react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { resetNoteSaves } from "../hooks/useNoteAutosave";
import { NotePage, type NotePlaceHandle } from "./NotePage";

const VAULT = "vault-1";
const BODY = "# Home\n\nquokka one\n\nquokka two\n\n## Last\n\nquokka three\n";
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

/** Serves two notes; a read waits for `gate` when one is given. */
function serve(gate?: Promise<void>, status = 200, content = BODY) {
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
              content,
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

function open(
  address = "home",
  landedEntries = new Set<string>(),
  writable = true,
) {
  const placeRef = createRef<NotePlaceHandle>();
  let setWriteEnabled: (enabled: boolean) => void = () => {};
  function Page() {
    const [writeEnabled, setEnabled] = useState(writable);
    setWriteEnabled = setEnabled;
    return (
      <NotePage
        placeRef={placeRef}
        landedEntriesRef={{ current: landedEntries }}
        onActiveNoteChange={vi.fn()}
        onTagSelect={vi.fn()}
        propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
        vaultRevision={null}
        writeEnabled={writeEnabled}
        editRequestId={0}
        vaults={[]}
      />
    );
  }
  const router = createMemoryRouter(
    [
      {
        path: "/v/:vaultId/n/:slug",
        element: <Page />,
      },
    ],
    { initialEntries: [`/v/${VAULT}/n/${address}`] },
  );
  const utils = render(
    // As the app runs in development, where the text is ready before the
    // page stops showing its skeleton (#884).
    <StrictMode>
      <div className="note-pane">
        <RouterProvider router={router} />
      </div>
    </StrictMode>,
  );
  return {
    ...utils,
    router,
    place: () => placeRef.current!,
    setWriteEnabled: (enabled: boolean) => act(() => setWriteEnabled(enabled)),
  };
}

const PLACE = { line: 3, text: "quokka one", offset: 0, tail: false };
const editor = () => screen.findByRole("textbox", { name: "Note body" });

afterEach(() => {
  cleanup();
  resetNoteSaves();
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

describe("the match bar in Reading (#884)", () => {
  // Reading marks two matches. Editing counts three, the link's address too.
  const TEXT =
    "quokka one\n\n[site](https://example.com/quokka)\n\nquokka three\n";
  const originalScrollIntoView = Element.prototype.scrollIntoView;
  let scrolledTo: (string | null)[] = [];
  beforeEach(() => {
    scrolledTo = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      if (this.matches("mark.search-hit")) {
        scrolledTo.push(this.closest("p")?.textContent ?? null);
      }
    };
  });
  // Test files share one environment (`isolate: false`).
  afterEach(() => {
    Element.prototype.scrollIntoView = originalScrollIntoView;
  });

  const view = (name: string) =>
    fireEvent.click(screen.getByRole("button", { name }));
  const active = () =>
    Array.from(
      document.querySelectorAll(".note-body mark.active-hit"),
      (mark) => mark.closest("p")?.textContent,
    );

  it("shows on a first load, lands once, and Next moves on", async () => {
    window.localStorage.setItem("hatchdoor.noteReadingView", "1");
    serve(undefined, 200, TEXT);
    // The text of the first read is ready while the page still shows its
    // skeleton for the second, as on the dev server.
    const answer = vi.mocked(fetch).getMockImplementation()!;
    let finishSecondRead = () => {};
    const held = new Promise<void>((resolve) => (finishSecondRead = resolve));
    let reads = 0;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).endsWith("/notes/home") && ++reads === 2) {
        await held;
      }
      return answer(input, init);
    });
    open("home?q=quokka");
    await waitFor(() => expect(reads).toBe(2));
    // Time for the first read's text to be ready under the skeleton.
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    finishSecondRead();
    await screen.findByText("Match 1 of 2");
    expect(active()).toEqual(["quokka one"]);
    expect(scrolledTo).toEqual(["quokka one"]);

    view("Next");
    expect(screen.getByText("Match 2 of 2")).toBeInTheDocument();
    expect(active()).toEqual(["quokka three"]);
    expect(scrolledTo).toEqual(["quokka one", "quokka three"]);
  });

  it("follows the switch between Editing and Reading without a jump", async () => {
    serve(undefined, 200, TEXT);
    open("home?q=quokka");
    await editor();
    await screen.findByText("Match 1 of 3");

    view("Reading");
    expect(screen.getByText("Match 1 of 2")).toBeInTheDocument();
    expect(active()).toEqual(["quokka one"]);
    view("Next");
    expect(scrolledTo).toEqual(["quokka three"]);

    view("Editing");
    await editor();
    await screen.findByText("Match 2 of 3");
    view("Reading");
    expect(screen.getByText("Match 2 of 2")).toBeInTheDocument();
    expect(active()).toEqual(["quokka three"]);
    // Changing the view is no arrival: the reader keeps their place.
    expect(scrolledTo).toEqual(["quokka three"]);
  });

  /** The two notes hold the same word in different sentences. */
  const serveTwo = () => {
    serve(undefined, 200, TEXT);
    const answer = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const response = await answer(input, init);
      return String(input).endsWith("/notes/other")
        ? new Response(
            (await response.text())
              .replace("quokka one", "a near quokka")
              .replace("quokka three", "a far quokka"),
          )
        : response;
    });
  };

  it("lands in the next note, not in the one being left", async () => {
    window.localStorage.setItem("hatchdoor.noteReadingView", "1");
    serveTwo();
    const { router } = open("home?q=three");
    await screen.findByText("Match 1 of 1");
    scrolledTo = [];

    await act(() => router.navigate(`/v/${VAULT}/n/other?q=quokka`));
    await waitFor(() =>
      expect(document.querySelector(".note-body")).toHaveTextContent("far"),
    );
    await screen.findByText("Match 1 of 2");
    expect(active()).toEqual(["a near quokka"]);
    expect(scrolledTo).toEqual(["a near quokka"]);
    view("Next");
    expect(scrolledTo).toEqual(["a near quokka", "a far quokka"]);
  });

  it("lands in a read-only note opened from one being edited", async () => {
    serveTwo();
    const { router, setWriteEnabled } = open();
    await editor();

    // Whether the note can be edited is known after the note is: it shows
    // in the editor for a moment, as the one before it did.
    await act(() => router.navigate(`/v/${VAULT}/n/other?q=far quokka`));
    await screen.findByText(/^Match 1 of/);
    setWriteEnabled(false);
    await screen.findByText("Match 1 of 1");
    expect(active()).toEqual(["a far quokka"]);
    expect(scrolledTo).toEqual(["a far quokka"]);
  });
});

describe("the landing in Editing (#972)", () => {
  /** The text of each line the editor was asked to scroll to. */
  let scrolledTo: string[] = [];
  beforeEach(() => {
    scrolledTo = [];
    const dispatch = EditorView.prototype.dispatch;
    vi.spyOn(EditorView.prototype, "dispatch").mockImplementation(function (
      this: EditorView,
      ...specs: unknown[]
    ) {
      for (const spec of specs as { effects?: unknown }[]) {
        for (const effect of [spec.effects ?? []].flat() as {
          value?: { range?: { head: number } };
        }[]) {
          const at = effect.value?.range?.head;
          if (at !== undefined) {
            scrolledTo.push(this.state.doc.lineAt(at).text);
          }
        }
      }
      return (dispatch as (...args: unknown[]) => void).apply(this, specs);
    });
  });
  const settled = () =>
    act(() => new Promise((resolve) => setTimeout(resolve, 80)));
  const view = (name: string) =>
    fireEvent.click(screen.getByRole("button", { name }));

  it("goes to the first match on a first load, without the focus", async () => {
    serve();
    open("home?q=quokka");
    const content = await editor();
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
    expect(content).not.toHaveFocus();
  });

  it("does so in the next note, and for another search of the same one", async () => {
    serve();
    const { router } = open();
    await editor();
    await settled();
    expect(scrolledTo).toEqual([]);

    await act(() => router.navigate(`/v/${VAULT}/n/other?q=quokka`));
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
    await act(() => router.navigate(`/v/${VAULT}/n/other?q=three`));
    await waitFor(() =>
      expect(scrolledTo).toEqual(["quokka one", "quokka three"]),
    );
  });

  it("lands though Reading showed the note until it proved writable", async () => {
    serve();
    const { setWriteEnabled } = open("home?q=quokka", undefined, false);
    await waitFor(() =>
      expect(document.querySelector("mark.search-hit")).not.toBeNull(),
    );
    setWriteEnabled(true);
    await editor();
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
  });

  it("leaves a reader who had moved on in Reading before it proved writable", async () => {
    serve();
    const { setWriteEnabled } = open("home?q=quokka", undefined, false);
    await screen.findByText("Match 1 of 3");
    fireEvent.wheel(document.querySelector(".note-body")!);
    setWriteEnabled(true);
    await editor();
    await settled();
    expect(scrolledTo).toEqual([]);
  });

  it("lands when Editing is chosen before Reading could", async () => {
    window.localStorage.setItem("hatchdoor.noteReadingView", "1");
    serve(undefined, 200, `[[Other]]\n\n${BODY}`);
    const answer = vi.mocked(fetch).getMockImplementation()!;
    let resolveLinks = () => {};
    const held = new Promise<void>((resolve) => (resolveLinks = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/resolve-batch")) {
        await held;
      }
      return answer(input, init);
    });
    open("home?q=quokka");
    fireEvent.click(await screen.findByRole("button", { name: "Editing" }));
    await editor();
    resolveLinks();
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
  });

  it("does not land on the way from Reading to Editing", async () => {
    window.localStorage.setItem("hatchdoor.noteReadingView", "1");
    serve();
    open("home?q=quokka");
    await screen.findByText("Match 1 of 3");
    view("Editing");
    await editor();
    await settled();
    expect(scrolledTo).not.toContain("quokka one");
  });

  it("knows a return to a result that was picked twice", async () => {
    serve();
    const { router } = open("home?q=quokka");
    await waitFor(() => expect(scrolledTo).toHaveLength(1));
    await act(() => router.navigate(`/v/${VAULT}/n/home?q=quokka`));
    await act(() => router.navigate(`/v/${VAULT}/n/other`));
    await editor();
    await settled();
    await act(() => router.navigate(-1));
    await screen.findByText("Match 1 of 3");
    await settled();
    expect(scrolledTo).toEqual(["quokka one"]);
  });

  it("goes to the heading a result names when nothing matches", async () => {
    serve();
    open("home?q=nowhere&m=Home+%3E+Last");
    await waitFor(() => expect(scrolledTo).toEqual(["## Last"]));
  });

  it("leaves an address with a heading to its own jump", async () => {
    serve();
    open("home?q=quokka#last");
    await waitFor(() => expect(scrolledTo).toEqual(["## Last"]));
    await settled();
    expect(scrolledTo).toEqual(["## Last"]);
  });

  it("does not come back on an edit, a save or a change of view", async () => {
    serve();
    open("home?q=quokka");
    const content = await editor();
    await waitFor(() => expect(scrolledTo).toHaveLength(1));

    fireEvent.focus(content);
    const live = EditorView.findFromDOM(content)!;
    act(() =>
      live.dispatch({
        changes: { from: live.state.doc.length, insert: "quokka four" },
      }),
    );
    fireEvent.blur(content);
    await screen.findByText("Match 1 of 4");
    await settled();
    expect(scrolledTo).toEqual(["quokka one"]);

    view("Reading");
    view("Editing");
    await editor();
    await settled();
    expect(scrolledTo.filter((line) => line === "quokka one")).toHaveLength(1);
  });

  it("leaves a return to the shell, which has the reader's place", async () => {
    serve();
    const { router } = open("home?q=quokka");
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
    await act(() => router.navigate(`/v/${VAULT}/n/other`));
    await editor();
    await settled();
    await act(() => router.navigate(-1));
    await screen.findByText("Match 1 of 3");
    await settled();
    expect(scrolledTo).toEqual(["quokka one"]);
  });

  it("knows a return after the page itself went away", async () => {
    serve();
    const landed = new Set<string>();
    open("home?q=quokka", landed);
    await waitFor(() => expect(scrolledTo).toEqual(["quokka one"]));
    // A test router's first entry always has the same key.
    cleanup();
    open("home?q=quokka", landed);
    await screen.findByText("Match 1 of 3");
    await settled();
    expect(scrolledTo).toEqual(["quokka one"]);
  });
});

describe("the place when write access comes or goes (#985)", () => {
  const LONG = `# Home\n\nquokka one\n\n## Middle\n\nquokka two\n\n## Last\n\nquokka three\n`;
  const originalScrollIntoView = Element.prototype.scrollIntoView;
  let scrolledTo: (string | null)[] = [];

  // jsdom lays nothing out, so each line and heading is told where it stands.
  const at = (tops: Record<string, number>) =>
    vi
      .spyOn(Element.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: Element) {
        return new DOMRect(0, tops[this.textContent ?? ""] ?? 0, 100, 20);
      });
  const scrollPane = () => {
    document.querySelector(".note-pane")!.scrollTop = 500;
  };
  beforeEach(() => {
    scrolledTo = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolledTo.push(this.closest("p, h2")?.textContent ?? null);
    };
    const scrollIntoView = EditorView.scrollIntoView.bind(EditorView);
    vi.spyOn(EditorView, "scrollIntoView").mockImplementation((pos, opts) => {
      const line = LONG.slice(0, pos as number).split("\n").length - 1;
      scrolledTo.push(LONG.split("\n")[line]);
      return scrollIntoView(pos, opts);
    });
  });
  afterEach(() => {
    Element.prototype.scrollIntoView = originalScrollIntoView;
  });
  const settled = () =>
    act(() => new Promise((resolve) => setTimeout(resolve, 120)));
  const next = () =>
    fireEvent.click(screen.getByRole("button", { name: "Next" }));

  it("goes to the match the bar names, in the editor and back in Reading", async () => {
    serve(undefined, 200, LONG);
    const { setWriteEnabled } = open("home?q=quokka", undefined, false);
    await screen.findByText("Match 1 of 3");
    next();
    scrollPane();
    scrolledTo = [];
    setWriteEnabled(true);
    await editor();
    await settled();
    expect(screen.getByText("Match 2 of 3")).toBeInTheDocument();
    expect(scrolledTo).toEqual(["quokka two"]);

    next();
    scrollPane();
    scrolledTo = [];
    setWriteEnabled(false);
    await settled();
    expect(screen.getByText("Match 3 of 3")).toBeInTheDocument();
    expect(scrolledTo).toEqual(["quokka three"]);
  });

  it("goes to a match stepped to on the first screen, which can move down", async () => {
    serve(undefined, 200, LONG);
    const { setWriteEnabled } = open("home?q=quokka", undefined, false);
    await screen.findByText("Match 1 of 3");
    next();
    scrolledTo = [];
    setWriteEnabled(true);
    await editor();
    await settled();
    expect(screen.getByText("Match 2 of 3")).toBeInTheDocument();
    expect(scrolledTo).toEqual(["quokka two"]);
  });

  it("stays by the heading without a search", async () => {
    serve(undefined, 200, LONG);
    const { setWriteEnabled } = open("home", undefined, false);
    await screen.findByText("quokka two");
    at({ Home: -900, Middle: 80, Last: 900 });
    scrollPane();
    setWriteEnabled(true);
    await editor();
    await settled();
    expect(scrolledTo).toEqual(["## Middle"]);
  });

  it("leaves a reader at the top there", async () => {
    serve(undefined, 200, LONG);
    const { setWriteEnabled } = open("home", undefined, false);
    await screen.findByText("quokka two");
    setWriteEnabled(true);
    await editor();
    await settled();
    expect(scrolledTo).toEqual([]);
  });

  it("does not take one note's place to the next", async () => {
    serve(undefined, 200, LONG);
    const { router, setWriteEnabled } = open("home", undefined, false);
    await screen.findByText("quokka two");
    at({ Home: -900, Middle: 80, Last: 900 });
    scrollPane();
    await act(async () => {
      void router.navigate(`/v/${VAULT}/n/other`);
      setWriteEnabled(true);
    });
    await editor();
    await settled();
    expect(scrolledTo).toEqual([]);
  });
});
