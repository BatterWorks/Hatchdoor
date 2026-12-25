import { act, fireEvent, render, screen } from "@testing-library/react";
import { undo } from "@codemirror/commands";
import { createRef } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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
    await mount("> | a | b |\n> | - | - |\n> | x | quokka |\n");
    expect(current()).toEqual(["quokka"]);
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

  async function step(
    value: string,
    hit: number,
    then?: (pane: HTMLElement) => Promise<void>,
  ) {
    const { view } = await mount(value);
    const layout = layOut();
    try {
      // Inside a pane, as the note page has it.
      view.dom.parentElement!.replaceWith(layout.pane);
      layout.pane.append(view.dom);
      await act(async () => handle.current!.scrollToHit(hit));
      await then?.(layout.pane);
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
});
