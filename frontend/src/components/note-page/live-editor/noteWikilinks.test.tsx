import { act, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import sharedCases from "../wikilinks.cases.json";
import { LiveEditor } from "./LiveEditor";

async function mount(value: string) {
  const onOpenNote = vi.fn();
  const resolveNote = vi.fn(async (target: string) =>
    target === "Gone" ? null : { label: target, missing: false },
  );
  const { container } = render(
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={onOpenNote}
        resolveNote={resolveNote}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const links = () => [
    ...content.querySelectorAll<HTMLElement>(
      "[data-wiki-link-target], .live-editor-cell-link",
    ),
  ];
  return {
    container,
    content,
    view: EditorView.findFromDOM(content)!,
    links,
    onOpenNote,
    resolveNote,
  };
}

describe("wikilinks in the live editor (#1004)", () => {
  // Reading and the server are held to the same cases. In two of them the
  // editor's parser itself reads the note another way: it looks for code and for
  // the edges of a cell inside a wikilink too.
  const readAnotherWay = [
    "a backtick in a name closes no code",
    "between backticks of two rows",
  ];
  const cases = sharedCases.filter(
    ({ name }) => !readAnotherWay.includes(name),
  );
  it.each(cases)("draws the ones Reading has: $name", async (shared) => {
    // The caret stands at the start, outside every link.
    const { links } = await mount(`x\n\n${shared.markdown}`);
    const targets = links().map(
      (link) => link.dataset.wikiLinkTarget ?? link.textContent!.slice(2, -2),
    );
    expect(targets).toEqual(
      shared.links.map((body) => body.split("|")[0].replace(/\\$/, "")),
    );
  });

  it("shows a note's title, asks once, and opens it on a click", async () => {
    const { links, onOpenNote, resolveNote } = await mount(
      "x [[Plan]] [[Plan]] [[Gone]] [[Plan#A| its text ]]",
    );
    expect(links().map((link) => link.textContent)).toEqual([
      "Plan",
      "Plan",
      "Missing link",
      "its text",
    ]);
    expect(links()[2]).toHaveClass("cm-atomic-wiki-link-missing");
    expect(resolveNote.mock.calls).toEqual([["Plan"], ["Gone"]]);

    expect(fireEvent.pointerDown(links()[3])).toBe(false);
    fireEvent.click(links()[3]);
    expect(onOpenNote).toHaveBeenCalledExactlyOnceWith({
      form: "wikilink",
      target: "Plan#A",
    });
  });

  it("draws none in HTML", async () => {
    const { links } = await mount(
      "x <!-- [[A]] --> [[B]]\n\n<div>\n[[C]]\n</div>",
    );
    expect(links().map((link) => link.textContent)).toEqual(["B"]);
  });

  it("draws a file behind the brackets of an embed shown as code", async () => {
    const { container } = await mount(
      "Type `![[` as in ![[pic.png]].\n\n| a |\n| --- |\n| `![[` ![[cell.png]] |",
    );
    const drawn = [...container.querySelectorAll("img[src]")].map((img) =>
      img.getAttribute("src"),
    );
    expect(drawn).toEqual(["/assets/pic.png", "/assets/cell.png"]);
  });

  it("goes into a link on Backspace, and shows it as written", async () => {
    const { content, view, links } = await mount("x [[Plan]]");
    act(() => view.dispatch({ selection: { anchor: 10 } }));
    expect(links()).toHaveLength(1);
    fireEvent.keyDown(content, { key: "Backspace" });
    expect(view.state.doc.toString()).toBe("x [[Plan]]");
    expect(view.state.selection.main.head).toBe(8);
    expect(links()).toHaveLength(0);
  });
});
