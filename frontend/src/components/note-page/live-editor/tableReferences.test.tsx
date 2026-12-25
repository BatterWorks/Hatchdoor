import { act, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

async function mount(cell: string, below = "") {
  const onOpenNote = vi.fn();
  render(
    <MemoryRouter>
      <LiveEditor
        value={`| Host | Notes |\n| --- | --- |\n| Server | ${cell} |\n\n${below}`}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={onOpenNote}
        isMissingNote={({ target }) => target === "Gone.md"}
        resolveNote={async (target) => ({ label: target, missing: false })}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  // The links are drawn once the table is in the page.
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content)!;
  const source = content.querySelectorAll<HTMLElement>(
    ".cm-atomic-table-cell-source",
  )[3];
  /** The text and the address of each link the cell draws. */
  const links = () =>
    [...source.querySelectorAll<HTMLElement>(".cm-atomic-link-wrap")].map(
      (link) => [
        link.querySelector(".cm-atomic-link")!.textContent,
        link.dataset.url,
      ],
    );
  return { onOpenNote, view, content, source, links };
}

describe("a reference link in a table cell of the live editor (#1004)", () => {
  it.each([
    ["see [the plan][p] first", [["the plan", "Plan.md"]]],
    ["[p][]", [["p", "Plan.md"]]],
    ["[P]", [["P", "Plan.md"]]],
    ["[1][p](Other.md)", [["1", "Plan.md"]]],
    ["[1][q](Other.md)", [["q", "Other.md"]]],
    [
      "[a](A.md), [**b**][p] and [c](C.md)",
      [
        ["a", "A.md"],
        ["**b**", "Plan.md"],
        ["c", "C.md"],
      ],
    ],
    ["**in [b][p] bold**", [["b", "Plan.md"]]],
    ["[a\\|b][p]", [["a|b", "Plan.md"]]],
    ["`[a][p]` and \\[p]", []],
    ["[q] and [^1]", []],
    [
      "[][p] [b][p]",
      [
        ["", "Plan.md"],
        ["b", "Plan.md"],
      ],
    ],
  ])("draws the links Reading has in %s", async (cell, expected) => {
    const { source, links } = await mount(
      cell,
      "[p]: <Plan.md> 'title'\n\n[^1]: Foot.md",
    );
    expect(links()).toEqual(expected);
    // The cell still reads back as what is written.
    expect(source.textContent).toBe(cell.replace(/\\/g, ""));
  });

  it("opens the note from the arrow, and marks a link to no note", async () => {
    const { onOpenNote, source } = await mount(
      "[a][p] [b][g]",
      "[p]: Plan.md\n[g]: Gone.md",
    );
    const [plan, gone] = source.querySelectorAll(".cm-atomic-link-wrap");
    expect(plan).toHaveClass("live-editor-note-link");
    expect(gone).toHaveClass("live-editor-missing-link");

    fireEvent.click(plan.querySelector(".cm-atomic-link-icon")!);
    expect(onOpenNote).toHaveBeenCalledExactlyOnceWith({
      form: "markdown",
      target: "Plan.md",
    });
  });

  it("opens a note whose name looks like an address", async () => {
    const { onOpenNote, source } = await mount("[a][w]", "[w]: www.notes.md");
    fireEvent.click(source.querySelector(".cm-atomic-link-icon")!);
    expect(onOpenNote).toHaveBeenCalledExactlyOnceWith({
      form: "markdown",
      target: "www.notes.md",
    });
  });

  it("draws the cell again when the definition comes, changes or goes", async () => {
    const { view, source, links } = await mount("[1][p](Other.md)");
    const without = [["p", "Other.md"]];
    expect(links()).toEqual(without);
    const end = view.state.doc.length;
    const write = async (to: number, insert: string) => {
      await act(async () => {
        view.dispatch({ changes: { from: end, to, insert } });
      });
    };

    await write(end, "[p]: Plan.md");
    expect(links()).toEqual([["1", "Plan.md"]]);
    await write(view.state.doc.length, "[p]: New.md");
    expect(links()).toEqual([["1", "New.md"]]);
    await write(view.state.doc.length, "");
    expect(links()).toEqual(without);
    expect(source.textContent).toBe("[1][p](Other.md)");
  });

  it("leaves a link around a picture to the pictures", async () => {
    const { source, links } = await mount(
      "[![a](p.png)][p] [b][p]",
      "[p]: Plan.md",
    );
    expect(source.textContent).toBe("[![a](p.png)][p] [b][p]");
    expect(source.parentElement!.querySelectorAll("img")).toHaveLength(1);
    expect(links().at(-1)).toEqual(["b", "Plan.md"]);
  });
});
