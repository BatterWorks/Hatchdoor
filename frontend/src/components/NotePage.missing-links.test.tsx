import { EditorView } from "@codemirror/view";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { healthyVault } from "../test/fixtures/vaults";
import { LINK_CHECK_FAILED } from "../hooks/useCreateFromLink";
import { NotePage } from "./NotePage";
import { forgetResolvedTargets } from "./note-page/wikilinks";

const vault = healthyVault("Alpha");
const VAULT = vault.vault_id;
const PATH = "Journal/Home";

const BODY = [
  "Plain [[No Such Note]] here.",
  "",
  "Alias [[Some Folder/Other Note|an alias]] here.",
  "",
  "Part [[No Such Note#Part two]] here.",
  "",
  "Markdown [a markdown one](not-here.md) here.",
  "",
].join("\n");

const PART: Record<string, { form: string; target: string }> = {
  plain: { form: "wikilink", target: "No Such Note" },
  alias: { form: "wikilink", target: "Some Folder/Other Note" },
  part: { form: "wikilink", target: "No Such Note#Part two" },
  markdown: { form: "markdown", target: "not-here.md" },
};

/** The server: `notes` maps each target it can place to a slug, read anew on
 * every request, so a test can add a note while the page is open. */
function mockServer(body: string, notes: Record<string, string> = {}) {
  const server = { notes, down: false };
  vi.spyOn(globalThis, "fetch").mockImplementation(
    async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const json = (value: unknown, status = 200) =>
        new Response(JSON.stringify(value), { status });
      if (url.includes("/resolve-batch")) {
        if (server.down) {
          return json({ code: "internal_error", message: "no" }, 500);
        }
        const asked = JSON.parse(String(init?.body ?? "{}")) as {
          targets: string[];
          asset_targets: string[];
          note_link_targets?: string[];
        };
        const answer = (target: string) => ({
          target,
          slug: server.notes[target] ?? null,
          archived: false,
        });
        return json({
          vault_id: VAULT,
          results: asked.targets.map(answer),
          note_link_results: (asked.note_link_targets ?? []).map(answer),
          asset_results: asked.asset_targets.map((target) => ({
            target,
            path: null,
          })),
        });
      }
      if (url.includes("/notes/")) {
        const slug = url.split("/notes/")[1].split(/[?#/]/)[0];
        return json({
          vault_id: VAULT,
          note: {
            title: slug,
            slug,
            relative_path: slug === "home" ? PATH : slug,
            content: slug === "home" ? body : "Other.\n",
            content_hash: `hash-${slug}`,
            layer: null,
          },
        });
      }
      return json({ error: "not found" }, 404);
    },
  );
  return server;
}

function renderNote(overrides: Partial<Parameters<typeof NotePage>[0]> = {}) {
  const onCreateNoteFromLink = vi.fn();
  function Address() {
    const { pathname, hash } = useLocation();
    return <div data-testid="address">{pathname + hash}</div>;
  }
  render(
    <MemoryRouter initialEntries={[`/v/${VAULT}/n/home`]}>
      <Address />
      <Routes>
        <Route
          path="/v/:vaultId/n/:slug"
          element={
            <NotePage
              onActiveNoteChange={vi.fn()}
              onTagSelect={vi.fn()}
              propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
              vaultRevision={null}
              writeEnabled
              editRequestId={0}
              vaults={[vault]}
              onCreateNoteFromLink={onCreateNoteFromLink}
              {...overrides}
            />
          }
        />
      </Routes>
    </MemoryRouter>,
  );
  return onCreateNoteFromLink;
}

function openInReading() {
  window.localStorage.setItem("hatchdoor.noteReadingView", "1");
}

/** Clicks the arrow at a Markdown link's end, which is how one opens in the
 * editor. jsdom lays nothing out, so the box is made up. */
function clickArrow(link: HTMLElement) {
  vi.spyOn(link, "getClientRects").mockReturnValue([
    { right: 100, top: 0, bottom: 20 },
  ] as unknown as DOMRectList);
  link.style.fontSize = "16px";
  fireEvent.click(link, { clientX: 99, clientY: 10 });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
  forgetResolvedTargets(VAULT);
});

describe("a missing link in Reading (#851)", () => {
  it.each([
    [0, /^No Such Note, .*does not exist.*create/, PART.plain],
    [1, /^an alias, /, PART.alias],
    [2, /^No Such Note, /, PART.part],
    [3, /^a markdown one, /, PART.markdown],
  ])("asks for the note link %i names", async (index, name, link) => {
    openInReading();
    mockServer(BODY);
    const onCreate = renderNote();
    await screen.findAllByRole("button", { name: /does not exist/ });

    const button = screen.getAllByRole("button", { name: /does not exist/ })[
      index
    ];
    expect(button).toHaveAccessibleName(name);
    fireEvent.click(button);

    await waitFor(() => expect(onCreate).toHaveBeenCalledTimes(1));
    expect(onCreate).toHaveBeenCalledWith(VAULT, link, PATH);
  });

  it("is a Tab stop that Enter presses", async () => {
    openInReading();
    mockServer("[[No Such Note]]\n");
    const onCreate = renderNote();
    const button = await screen.findByRole("button", {
      name: /does not exist/,
    });
    expect(button).toHaveAttribute("tabindex", "0");

    fireEvent.keyDown(button, { key: "Enter" });

    await waitFor(() => expect(onCreate).toHaveBeenCalledTimes(1));
  });

  it("opens the note when it has appeared since the link was drawn", async () => {
    openInReading();
    const server = mockServer(
      "[[Later#Part two]] and [x](later.md#Part%20two)\n",
    );
    const onCreate = renderNote();
    const [first] = await screen.findAllByRole("button", {
      name: /does not exist/,
    });
    server.notes["Later#Part two"] = "later";

    fireEvent.click(first);

    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent(
        `/v/${VAULT}/n/later#part-two`,
      ),
    );
    expect(onCreate).not.toHaveBeenCalled();
  });

  it("opens the note after a failed request had drawn its link as missing", async () => {
    openInReading();
    const server = mockServer("[x](there.md#Part%20two)\n", {
      "there.md": "there",
    });
    server.down = true;
    const onCreate = renderNote();
    const button = await screen.findByRole("button", {
      name: /does not exist/,
    });
    server.down = false;

    fireEvent.click(button);

    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent(
        `/v/${VAULT}/n/there#part-two`,
      ),
    );
    expect(onCreate).not.toHaveBeenCalled();
  });

  it.each(["[x](there.md)\n", "[[There|x]]\n"])(
    "says so, and offers no new note, when %s cannot be looked up",
    async (body) => {
      openInReading();
      const server = mockServer(body, { "there.md": "there", There: "there" });
      server.down = true;
      const onWriteNotice = vi.fn();
      const onCreate = renderNote({ onWriteNotice });

      fireEvent.click(
        await screen.findByRole("button", { name: /does not exist/ }),
      );

      await waitFor(() =>
        expect(onWriteNotice).toHaveBeenCalledWith(LINK_CHECK_FAILED),
      );
      expect(onCreate).not.toHaveBeenCalled();
    },
  );

  it("does nothing once the person has left the page", async () => {
    openInReading();
    const server = mockServer("[[No Such Note]]\n");
    const onWriteNotice = vi.fn();
    const onCreate = renderNote({ onWriteNotice });
    const button = await screen.findByRole("button", {
      name: /does not exist/,
    });
    server.down = true;
    fireEvent.click(button);
    cleanup();

    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(onCreate).not.toHaveBeenCalled();
    expect(onWriteNotice).not.toHaveBeenCalledWith(LINK_CHECK_FAILED);
  });

  it.each([
    ["writing is off", { writeEnabled: false }],
    [
      "the Vault takes no writes",
      {
        vaults: [
          {
            ...vault,
            capabilities: { ...vault.capabilities, mutate: false },
          },
        ],
      },
    ],
  ])("offers nothing where %s", async (_when, overrides) => {
    openInReading();
    mockServer(BODY);
    renderNote(overrides);

    const link = await screen.findByText("an alias");
    await waitFor(() => expect(link).toHaveClass("broken-link"));
    expect(link).not.toHaveAttribute("tabindex");
    expect(
      screen.queryByRole("button", { name: /does not exist/ }),
    ).not.toBeInTheDocument();
  });

  it("offers nothing for a missing picture or file", async () => {
    openInReading();
    mockServer("![[gone.png]] ![[gone.pdf]] [[gone.png]] [[Real Gap]]\n");
    renderNote();

    const offered = await screen.findAllByRole("button", {
      name: /does not exist/,
    });
    expect(offered.map((button) => button.textContent)).toEqual(["Real Gap"]);
  });
});

describe("a missing link in Editing (#851)", () => {
  async function editorLinks() {
    await screen.findByRole("textbox", { name: "Note body" });
    await waitFor(() => {
      expect(
        document.querySelectorAll(".cm-atomic-wiki-link-missing"),
      ).toHaveLength(2);
      expect(
        document.querySelectorAll(".live-editor-missing-link"),
      ).toHaveLength(2);
    });
    const missing = [
      ...document.querySelectorAll<HTMLElement>(".cm-atomic-wiki-link-missing"),
    ];
    return {
      plain: missing[0],
      part: missing[1],
      alias: document.querySelector<HTMLElement>(
        ".live-editor-missing-link .cm-atomic-wiki-link",
      )!,
      // The alias carries this class too: a wikilink's inner brackets parse
      // as a Markdown link.
      markdown: [
        ...document.querySelectorAll<HTMLElement>(
          ".live-editor-missing-link .cm-atomic-link",
        ),
      ].pop()!,
    };
  }

  it("marks all four forms and asks for the note each names", async () => {
    mockServer(BODY);
    const onCreate = renderNote();
    const links = await editorLinks();
    expect(links.alias.textContent).toBe("an alias");
    expect(links.markdown.textContent).toBe("a markdown one");

    for (const which of ["plain", "part", "alias", "markdown"] as const) {
      onCreate.mockClear();
      if (which === "markdown") {
        clickArrow(links.markdown);
      } else {
        fireEvent.click(links[which], { button: 0 });
      }
      await waitFor(() => expect(onCreate).toHaveBeenCalledTimes(1));
      expect(onCreate).toHaveBeenCalledWith(VAULT, PART[which], PATH);
    }
  });

  it("leaves links to notes that exist, code and files unmarked", async () => {
    mockServer(
      "[[There|a]] [b](there.md) `[[Gone|c]]` ![[gone.png|200]] [[Gone|d]]\n\n```\n[[Gone|e]]\n```\n",
      { There: "there", "there.md": "there" },
    );
    renderNote();
    await screen.findByRole("textbox", { name: "Note body" });

    await waitFor(() =>
      expect(
        document.querySelector(".live-editor-missing-link"),
      ).not.toBeNull(),
    );
    expect(
      [...document.querySelectorAll(".live-editor-missing-link")].map(
        (mark) => mark.textContent,
      ),
    ).toEqual(["[[Gone|d]]"]);
  });

  it("marks a missing Markdown link in a table cell", async () => {
    mockServer(
      "Top.\n\n| a | b |\n| - | - |\n| [x](gone.md) | [y](there.md) |\n",
      {
        "there.md": "there",
      },
    );
    const onCreate = renderNote();
    await waitFor(() =>
      expect(
        document.querySelector(".live-editor-missing-link"),
      ).not.toBeNull(),
    );
    const marked = [...document.querySelectorAll(".live-editor-missing-link")];
    expect(marked.map((mark) => (mark as HTMLElement).dataset.url)).toEqual([
      "gone.md",
    ]);

    fireEvent.click(marked[0].querySelector(".cm-atomic-link-icon")!);
    await waitFor(() => expect(onCreate).toHaveBeenCalledTimes(1));
  });

  it("reads a bare address ending in .md as an address", async () => {
    mockServer(
      "Write to someone@example.md or www.example.md/docs/readme.md today.\n",
    );
    const onCreate = renderNote();
    await screen.findByRole("textbox", { name: "Note body" });
    const links = document.querySelectorAll<HTMLElement>(".cm-atomic-link");
    expect(links).toHaveLength(2);
    links.forEach(clickArrow);

    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(onCreate).not.toHaveBeenCalled();
  });

  it("reads the same words as a note when they are a link's destination", async () => {
    mockServer("[standup](Standup@2026-12-01.md)\n");
    const onCreate = renderNote();
    await waitFor(() =>
      expect(
        document.querySelector(".live-editor-missing-link"),
      ).not.toBeNull(),
    );
    clickArrow(document.querySelector<HTMLElement>(".cm-atomic-link")!);
    await waitFor(() => expect(onCreate).toHaveBeenCalledTimes(1));
  });

  it("redraws every link in place, caret kept, once a note was created", async () => {
    const server = mockServer(BODY);
    renderNote();
    await editorLinks();
    const box = screen.getByRole("textbox", { name: "Note body" });
    const view = EditorView.findFromDOM(box)!;
    act(() => view.dispatch({ selection: { anchor: 2 } }));
    server.notes = {
      "No Such Note": "no-such-note",
      "No Such Note#Part two": "no-such-note",
      "Some Folder/Other Note": "other-note",
      "not-here.md": "not-here",
    };

    act(() => forgetResolvedTargets(VAULT));

    await waitFor(() => {
      expect(
        document.querySelector(
          ".live-editor-missing-link, .cm-atomic-wiki-link-missing",
        ),
      ).toBeNull();
      expect(
        document.querySelectorAll(".cm-atomic-wiki-link-resolved").length,
      ).toBeGreaterThanOrEqual(3);
    });
    expect(EditorView.findFromDOM(box)).toBe(view);
    expect(view.state.selection.main.head).toBe(2);
  });

  it("opens a Markdown link's note at its heading", async () => {
    mockServer("[b](<there.md#Part two>)\n", { "there.md": "there" });
    const onCreate = renderNote();
    await screen.findByRole("textbox", { name: "Note body" });

    clickArrow(document.querySelector<HTMLElement>(".cm-atomic-link")!);

    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent(
        `/v/${VAULT}/n/there#part-two`,
      ),
    );
    expect(onCreate).not.toHaveBeenCalled();
  });
});
