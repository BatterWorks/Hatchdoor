import { act, fireEvent, render, screen } from "@testing-library/react";
import { undo } from "@codemirror/commands";
import { createRef } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  closeSearchPanel,
  findNext,
  findPrevious,
  openSearchPanel,
  replaceAll,
  replaceNext,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";

import { LiveEditor, type LiveEditorHandle } from "./LiveEditor";

// jsdom has no CSS Custom Highlight API. The registry is a map of sets of
// ranges, which is all a test needs to read back what would be painted.
class FakeHighlight extends Set<Range> {
  priority = 0;
}

beforeEach(() => {
  vi.stubGlobal("Highlight", FakeHighlight);
  vi.stubGlobal("CSS", { highlights: new Map<string, FakeHighlight>() });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

/** The painted ranges' text, in the order they stand in the page. */
function painted(name: string): string[] {
  const ranges = [
    ...((CSS.highlights.get(name) as unknown as FakeHighlight) ?? []),
  ];
  return ranges
    .sort((a, b) => a.compareBoundaryPoints(Range.START_TO_START, b))
    .map((range) => range.toString());
}
const others = () => painted("table-search-hit");
const current = () => painted("table-search-hit-active");

const TABLE = [
  "A quokka here.",
  "",
  "| Animal | Notes |",
  "|:-------|------:|",
  "| Quokka | a\\*b and quokka   |",
  "| wombat | **bold quokka** |",
  "",
  "Last quokka.",
  "",
].join("\n");

const handle = createRef<LiveEditorHandle>();

async function mount(value: string, searchQuery = "quokka", currentHit = 0) {
  const onChange = vi.fn();
  const element = (query: string, hit: number) => (
    <MemoryRouter>
      <LiveEditor
        ref={handle}
        value={value}
        searchQuery={query}
        currentHit={hit}
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={vi.fn()}
        resolveNote={async (target) => ({ label: target, missing: false })}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={onChange}
        onCommit={vi.fn()}
      />
    </MemoryRouter>
  );
  const { rerender, unmount } = render(element(searchQuery, currentHit));
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content as HTMLElement)!;
  return {
    view,
    onChange,
    unmount,
    text: () => view.state.doc.toString(),
    search: async (query: string, hit: number) => {
      rerender(element(query, hit));
      await act(async () => {});
    },
    cell: (index: number) => {
      const source = content.querySelectorAll<HTMLElement>(
        ".cm-atomic-table-cell-source",
      )[index];
      // jsdom gives focus to an editable element only with a tab index.
      source.tabIndex = 0;
      return source;
    },
  };
}

/** Leave `text` in a cell, as a key pressed in it does. */
async function type(cell: HTMLElement, text: string) {
  await act(async () => {
    cell.focus();
    cell.textContent = text;
    fireEvent.input(cell);
  });
}

describe("a search match in a table cell of the live editor (#885)", () => {
  it("marks every match and tells the current one apart", async () => {
    const { search, onChange } = await mount(TABLE);
    // The first match is in the paragraph above.
    expect(others()).toEqual(["Quokka", "quokka", "quokka"]);
    expect(current()).toEqual([]);

    await search("quokka", 2);
    expect(others()).toEqual(["Quokka", "quokka"]);
    expect(current()).toEqual(["quokka"]);
    const [range] = CSS.highlights.get("table-search-hit-active")!;
    expect((range as Range).startContainer.textContent).toBe("a*b and quokka");

    await search("", 0);
    expect([...others(), ...current()]).toEqual([]);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("writes only the change made in a cell, and marks what it then says", async () => {
    const { cell, text, view } = await mount(TABLE, "quokka", 2);
    await type(cell(3), "a*b and quokka, quokka");
    expect(text()).toBe(
      TABLE.replace("b and quokka  ", "b and quokka, quokka  "),
    );
    expect(others()).toEqual(["Quokka", "quokka", "quokka"]);
    expect(current()).toEqual(["quokka"]);

    await act(async () => {
      undo(view);
    });
    expect(text()).toBe(TABLE);
    expect(others()).toEqual(["Quokka", "quokka"]);
    expect(current()).toEqual(["quokka"]);
  });

  it("leaves the cell's own elements alone", async () => {
    const { cell, search } = await mount(TABLE, "");
    const before = cell(5).innerHTML;
    await search("quokka", 3);
    expect(current()).toEqual(["quokka"]);
    expect(cell(5).innerHTML).toBe(before);
  });

  it.each([
    ["the text of a Markdown link", "[a quokka page](Home.md)", ["quokka"]],
    ["the address of a Markdown link", "[page](quokka.md)", ["page", "quokka"]],
    [
      "the target of a wikilink with its own text",
      "[[Quokka\\|the animal]]",
      ["Quokka", "the animal"],
    ],
    ["a wikilink to a note", "[[Quokka Target]]", ["Quokka"]],
    ["a word beside a picture", "a quokka ![x](pic.png)", ["quokka"]],
    ["a word after an escape", "\\*\\_ quokka", ["quokka"]],
    ["a word after two spaces", "a  b  quokka", ["quokka"]],
  ])("marks %s", async (_name, written, expected) => {
    await mount(`| a |\n| - |\n| ${written} |\n`);
    expect(current().sort()).toEqual([...expected].sort());
    expect(others()).toEqual([]);
  });

  it.each([
    ["[page](quokka.md)", ".cm-atomic-link", "page"],
    ["[[Quokka\\|the animal]]", ".live-editor-cell-link-text", "the animal"],
  ])(
    "marks only the match in %s while the caret is in it",
    async (written, text, label) => {
      const { cell } = await mount(`| a |\n| - |\n| ${written} |\n`);
      expect(current()).toContain(label);

      await act(async () => {
        cell(1).focus();
        const shown = cell(1).querySelector(text)!;
        window.getSelection()!.collapse(shown.firstChild, 1);
        fireEvent.mouseUp(cell(1));
      });
      expect(current()).toHaveLength(1);
      expect(current()).not.toContain(label);

      await act(async () => cell(1).blur());
      expect(current()).toContain(label);
    },
  );

  it("keeps a wikilink's mark while the caret is in the text around the table", async () => {
    const { view } = await mount(
      "Text.\n\n| a |\n| - |\n| [[Quokka\\|the animal]] |\n",
    );
    await act(async () => view.contentDOM.focus());
    expect(view.contentDOM).toHaveFocus();
    expect(current()).toContain("the animal");
  });

  it("does not paint again for a caret that only moves", async () => {
    const { view } = await mount(TABLE);
    const ranges = () => [...CSS.highlights.get("table-search-hit")!];
    const before = ranges();
    await act(async () => {
      view.dispatch({ selection: { anchor: 3 } });
    });
    // The very ranges painted before, and not new ones on the same words.
    expect(ranges().every((range, index) => range === before[index])).toBe(
      true,
    );
    expect(ranges()).toHaveLength(before.length);
  });

  it("marks a match in a table inside a quote", async () => {
    await mount("> | a | b |\n> | - | - |\n> | x | quokka |\n> quokka | y\n");
    expect(current()).toEqual(["quokka"]);
    expect(others()).toEqual(["quokka"]);
  });

  it("takes its marks along when the editor goes", async () => {
    const { unmount } = await mount(TABLE);
    unmount();
    expect(others()).toEqual([]);
  });

  it("does nothing in a browser without the highlight API", async () => {
    vi.stubGlobal("CSS", {});
    // Painting happens in a microtask, where an error reaches no caller.
    const onError = vi.fn();
    process.on("uncaughtException", onError);
    try {
      const { cell } = await mount(TABLE);
      await new Promise((resolve) => setTimeout(resolve));
      expect(cell(2).textContent).toBe("Quokka");
      expect(onError).not.toHaveBeenCalled();
    } finally {
      process.off("uncaughtException", onError);
    }
  });
});

describe("stepping to a match in a table (#971)", () => {
  const ROW = 40;
  /** The table starts this far down the page. */
  let tableTop = 1000;
  const PANE_HEIGHT = 600;

  // jsdom lays nothing out. Rows of 40px and characters of 10px stand in for
  // it, in a pane and a table that scroll.
  function layOut() {
    const pane = document.createElement("div");
    pane.className = "note-pane";
    pane.getBoundingClientRect = () => new DOMRect(0, 0, 300, PANE_HEIGHT);
    const rectOf = (node: Node, from: number, to: number) => {
      const element = node instanceof Element ? node : node.parentElement!;
      if (element.closest("[hidden]")) {
        return new DOMRect();
      }
      const tr = element.closest("tr");
      const wrap = element.closest<HTMLElement>(".cm-atomic-table");
      if (!tr || !wrap) {
        return new DOMRect(0, tableTop - pane.scrollTop, 300, 20);
      }
      const row = [...wrap.querySelectorAll("tr")].indexOf(tr);
      return new DOMRect(
        from * 10 - wrap.scrollLeft,
        tableTop + row * ROW - pane.scrollTop,
        (to - from) * 10,
        ROW,
      );
    };
    const rects = [
      vi
        .spyOn(Element.prototype, "getBoundingClientRect")
        .mockImplementation(function (this: Element) {
          return this.classList.contains("cm-atomic-table")
            ? new DOMRect(0, tableTop - pane.scrollTop, 300, 5000)
            : rectOf(this, 0, 1);
        }),
      vi
        .spyOn(Range.prototype, "getBoundingClientRect")
        .mockImplementation(function (this: Range) {
          return rectOf(this.startContainer, this.startOffset, this.endOffset);
        }),
    ];
    return {
      pane,
      middleOf: (row: number) =>
        tableTop + row * ROW + ROW / 2 - PANE_HEIGHT / 2,
      restore: () => rects.forEach((rect) => rect.mockRestore()),
    };
  }

  const rows = (written: Record<number, string>) =>
    [
      "Text.",
      "",
      "| a |",
      "| - |",
      ...Array.from(
        { length: 120 },
        (_, index) => `| ${written[index + 1] ?? "row"} |`,
      ),
      "",
      "Last quokka.",
      "",
    ].join("\n");

  const step = (
    value: string,
    hit: number,
    then?: (pane: HTMLElement) => Promise<void>,
  ) =>
    inPane(value, "quokka", async (_view, pane) => {
      await act(async () => handle.current!.scrollToHit(hit));
      await then?.(pane);
    });

  /** Where the pane is after `steps`. */
  async function inPane(
    value: string,
    searchQuery: string,
    steps: (view: EditorView, pane: HTMLElement) => Promise<void>,
  ) {
    const { view } = await mount(value, searchQuery);
    const layout = layOut();
    try {
      // Inside a pane, as the note page has it.
      view.dom.parentElement!.replaceWith(layout.pane);
      layout.pane.append(view.dom);
      await steps(view, layout.pane);
      return {
        top: layout.pane.scrollTop,
        left: view.contentDOM.querySelector(".cm-atomic-table")!.scrollLeft,
        middleOf: layout.middleOf,
      };
    } finally {
      layout.restore();
      tableTop = 1000;
    }
  }

  it("brings its row to the middle of the pane", async () => {
    const value = rows({ 5: "quokka", 110: "quokka" });
    const first = await step(value, 0);
    expect(first.top).toBe(first.middleOf(5));
  });

  it("shows the row for a cell a quoted table has no column for", async () => {
    const quoted = rows({ 50: "row | quokka" }).replace(/^\|/gm, "> |");
    const { top, middleOf } = await step(quoted, 0, async () => {
      await act(frames);
    });
    expect(top).toBe(middleOf(50));
  });

  it("goes on to one much further down", async () => {
    const value = rows({ 5: "quokka", 110: "quokka" });
    const second = await step(value, 1);
    expect(second.top).toBe(second.middleOf(110));
  });

  it("brings a match at the end of a long cell into view", async () => {
    const { left } = await step(rows({ 7: `${"x".repeat(100)} quokka` }), 0);
    // The table shows 300px, and the match runs from 1010 to 1070.
    expect(left).toBeGreaterThanOrEqual(1070 - 300);
    expect(left).toBeLessThanOrEqual(1010);
  });

  const frames = () => new Promise((resolve) => setTimeout(resolve, 80));

  it("stays there while pictures above it load, until the reader scrolls", async () => {
    const { top } = await step(rows({ 5: "quokka" }), 0, async (pane) => {
      tableTop += 300;
      await frames();
      expect(pane.scrollTop).toBe(920 + 300);
      fireEvent.wheel(pane);
      tableTop += 300;
      await frames();
    });
    expect(top).toBe(920 + 300);
  });

  it("follows a match in a link that is drawn after its table", async () => {
    const value = rows({ 5: `[[${"x".repeat(100)} quokka]]` });
    const { left } = await step(value, 0, async (pane) => {
      const cell = pane.querySelectorAll(".cm-atomic-table-cell-source")[5];
      expect(cell.querySelector(".live-editor-cell-link-text")).not.toBeNull();
      await act(async () => {
        // The widget draws the cell anew, and the link is drawn after it.
        const drawn = cell.textContent;
        cell.textContent = drawn;
        pane.querySelector(".cm-atomic-table")!.scrollLeft = 0;
        await frames();
      });
      expect(cell.querySelector(".live-editor-cell-link-text")).not.toBeNull();
    });
    expect(left).toBeGreaterThanOrEqual(1070 - 300);
    expect(left).toBeLessThanOrEqual(1010);
  });

  it("lets go of one match for the next", async () => {
    const value = rows({ 5: "quokka" });
    const { top } = await step(value, 0, async (pane) => {
      // The paragraph under the table, with no key or button in between.
      await act(async () => handle.current!.scrollToHit(1));
      pane.scrollTop = 0;
      await frames();
    });
    expect(top).toBe(0);
  });

  it("does not need the highlight API", async () => {
    vi.stubGlobal("CSS", {});
    const { top, middleOf } = await step(rows({ 5: "quokka" }), 0);
    expect(top).toBe(middleOf(5));
  });

  describe("with the find bar (#981)", () => {
    const value = rows({ 5: "quokka", 60: "a quokka", 110: "quokka" });

    it("brings each match to the middle, forwards and back", async () => {
      await inPane(value, "", async (view, pane) => {
        const at = async (command: (view: EditorView) => boolean) => {
          await act(async () => {
            command(view);
          });
          return pane.scrollTop;
        };
        const middle = (row: number) => 1000 + row * ROW + ROW / 2 - 300;
        await find(view, { search: "quokka" });
        expect(await at(findNext)).toBe(middle(5));
        expect(current()).toEqual(["quokka"]);
        expect(others()).toHaveLength(2);
        expect(await at(findNext)).toBe(middle(60));
        expect(await at(findNext)).toBe(middle(110));
        expect(await at(findPrevious)).toBe(middle(60));
        const [range] = CSS.highlights.get("table-search-hit-active")!;
        expect((range as Range).startContainer.textContent).toBe("a quokka");
      });
    });

    it("lets go of the table for a match in a paragraph", async () => {
      const { top } = await inPane(value, "", async (view, pane) => {
        await find(view, { search: "quokka" });
        for (let step = 0; step < 4; step += 1) {
          await act(async () => {
            findNext(view);
          });
        }
        expect(view.state.selection.main.from).toBe(
          value.lastIndexOf("quokka"),
        );
        expect(current()).toEqual([]);
        pane.scrollTop = 0;
        await frames();
      });
      expect(top).toBe(0);
    });

    it.each([
      ["the dashes", "| a |\n| - |\n| b |\n", "-", 0],
      ["a list's number", "1. | a |\n   | - |\n   | b |\n", "1", 0],
      ["a quote's mark", "> | a |\n> | - |\n> | b |\n", "> | b", 1],
    ])("shows the row by %s", async (_name, written, search, row) => {
      const { top, middleOf } = await inPane(written, "", async (view) => {
        await find(view, { search, literal: true });
        await act(async () => {
          findNext(view);
        });
      });
      expect(top).toBe(middleOf(row));
    });
  });
});

/** Open the find bar and look for something in it. */
async function find(
  view: EditorView,
  query: ConstructorParameters<typeof SearchQuery>[0],
) {
  await act(async () => {
    openSearchPanel(view);
    view.dispatch({ effects: setSearchQuery.of(new SearchQuery(query)) });
  });
}

describe("the find bar's matches in a table (#981)", () => {
  it("marks them while the bar is open", async () => {
    const { view } = await mount(TABLE, "");
    await find(view, { search: "quokka" });
    expect(others()).toEqual(["Quokka", "quokka", "quokka"]);
    await find(view, { search: "quokka", caseSensitive: true });
    expect(others()).toEqual(["quokka", "quokka"]);
    await find(view, { search: "b\\w+|x*", regexp: true });
    expect(others()).toEqual(["bat", "bold"]);
    // Not a valid expression, half typed.
    await find(view, { search: "b(", regexp: true });
    expect([...others(), ...current()]).toEqual([]);
    await find(view, { search: "quokka" });
    await act(async () => {
      closeSearchPanel(view);
    });
    expect([...others(), ...current()]).toEqual([]);
  });

  it("marks the match it is on with the bar closed", async () => {
    const { view } = await mount(TABLE, "");
    await find(view, { search: "quokka" });
    await act(async () => {
      closeSearchPanel(view);
      findNext(view);
      findNext(view);
    });
    expect(current()).toEqual(["Quokka"]);
    expect(others()).toEqual([]);
  });

  it("marks a match that overlaps another", async () => {
    const { view } = await mount("| a |\n| - |\n| xxx |\n\nEnd.", "");
    await find(view, { search: "xx" });
    await act(async () => {
      view.dispatch({ selection: { anchor: view.state.doc.length } });
      findPrevious(view);
    });
    const [range] = CSS.highlights.get("table-search-hit-active")!;
    expect([(range as Range).startOffset, range.endOffset]).toEqual([1, 3]);
  });

  it("reads around the match for a regular expression", async () => {
    const { view } = await mount("| a |\n| - |\n| a quokka page |\n", "");
    await find(view, { search: "quokka(?= page)", regexp: true });
    await act(async () => {
      findNext(view);
    });
    expect(current()).toEqual(["quokka"]);
    expect(others()).toEqual([]);
    // Still selected, and no match of what is looked for now.
    await find(view, { search: "quokka$", regexp: true });
    expect(current()).toEqual([]);
  });

  it("replaces only the match", async () => {
    const { view, text } = await mount(TABLE, "");
    await find(view, { search: "quokka", replace: "numbat" });
    await act(async () => {
      findNext(view);
      findNext(view);
      findNext(view);
    });
    expect(current()).toEqual(["quokka"]);
    await act(async () => {
      replaceNext(view);
    });
    const replaced = TABLE.replace("b and quokka", "b and numbat");
    expect(text()).toBe(replaced);
    // On to the next one.
    expect(current()).toEqual(["quokka"]);
    expect(others()).toEqual(["Quokka"]);
    await act(async () => {
      replaceAll(view);
    });
    expect(text()).toBe(replaced.replace(/quokka/gi, "numbat"));
  });
});
