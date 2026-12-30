import { act, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

function mount(value: string) {
  const onChange = vi.fn();
  render(
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={vi.fn()}
        resolveNote={async () => null}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={onChange}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content as HTMLElement)!;
  /** The element that draws line `number` of the note. */
  const line = (number: number) => {
    const at = view.domAtPos(view.state.doc.line(number).from).node;
    const element = at instanceof HTMLElement ? at : at.parentElement!;
    return element.closest<HTMLElement>(".cm-line")!;
  };
  return { view, line, onChange };
}

const gap = (line: HTMLElement) => line.style.getPropertyValue("--gap");
const inset = (line: HTMLElement) => line.style.getPropertyValue("--inset");
const marker = (line: HTMLElement) =>
  line
    .querySelector<HTMLElement>(".live-editor-number")
    ?.style.getPropertyValue("--number");

describe("the reading view's spacing in the live editor (#852)", () => {
  it.each([
    ["two paragraphs", "One.\n\nTwo.", "1.2rem"],
    ["a paragraph and a section", "One.\n\n## Two", "2.6rem"],
    ["a section and its text", "## One\n\nTwo.", "0.5rem"],
    ["a list and a paragraph", "- One\n\nTwo.", "1.2rem"],
    ["a paragraph and a table", "One.\n\n| a |\n| - |\n", "1.6rem"],
    ["a paragraph and a quote", "One.\n\n> Two.", "1.8rem"],
  ])("puts it on the empty line between %s", (_name, value, expected) => {
    expect(gap(mount(value).line(2))).toBe(expected);
  });

  it("leaves further empty lines a line's height", () => {
    const { line } = mount("One.\n\n\nTwo.");
    expect(gap(line(2))).toBe("1.2rem");
    expect(line(3)).not.toHaveClass("live-editor-gap");
  });

  it("puts it under a block with no empty line after it", () => {
    const { line } = mount("One.\n## Two\nThree.");
    expect(line(1).style.paddingBottom).toBe("2.6rem");
    expect(line(2).style.paddingBottom).toBe("0.5rem");
  });

  it.each([
    ["a callout", "> [!note] Title\n> Body.\n\nAfter.", 3],
    ["a code block", "```\ncode\n```\n\nAfter.", 4],
    ["a picture", "![alt](a.png)\n\nAfter.", 2],
  ])("leaves the line beside %s alone", (_name, value, number) => {
    expect(mount(value).line(number)).not.toHaveClass("live-editor-gap");
  });

  it("follows the text as it is typed", () => {
    const { view, line } = mount("One.\n\nTwo.");
    act(() => {
      view.dispatch({ changes: { from: 6, insert: "## " } });
    });
    expect(gap(line(2))).toBe("2.6rem");
  });
});

describe("the reading view's lists in the live editor (#852)", () => {
  it("indents and marks bullets by depth", () => {
    const { line } = mount("- One\n  - Two\n    - Three\n");
    expect([1, 2, 3].map((number) => inset(line(number)))).toEqual([
      "1.4rem",
      "2.8rem",
      "4.2rem",
    ]);
    expect(line(1)).toHaveClass("live-editor-dash");
    expect(line(2)).toHaveClass("live-editor-dash-short");
    expect(line(3)).toHaveClass("live-editor-dot");
  });

  it("numbers nested lists with letters, then Roman numerals", () => {
    const { line, view } = mount(
      "3. Three\n   1. One\n   2. Two\n      1. One\n4. Four\n",
    );
    expect(marker(line(1))).toBeUndefined();
    expect(marker(line(2))).toBe('"a."');
    expect(marker(line(3))).toBe('"b."');
    expect(marker(line(4))).toBe('"i."');
    // What is written stays in the note.
    expect(view.state.doc.line(3).text).toBe("   2. Two");
  });

  it.each([
    ["paragraphs, with empty lines in it", "- One\n\n- Two\n", "-loose"],
    ["items, with none", "- One\n- Two\n", ""],
  ])("sets a list as %s", (_name, value, kind) => {
    expect(mount(value).line(1)).toHaveClass(`live-editor-item${kind}`);
  });

  it("crosses out a done task on every line of it, not the items under it", () => {
    const { line } = mount("- [x] Done\n  and wrapped\n  - Under it\n");
    expect(line(1)).toHaveClass("live-editor-task-done");
    expect(line(2)).toHaveClass("live-editor-task-done");
    expect(line(3)).not.toHaveClass("live-editor-task-done");
  });
});

describe("wikilinks in the live editor (#852)", () => {
  it("draws an aliased wikilink as a wikilink, not as a web link", () => {
    mount("See [[Runbook|the page]] and [a site](https://example.org).\n");
    const links = document.querySelectorAll(".cm-atomic-link");
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveTextContent("a site");
  });

  it("tells a Markdown link to a note from one to a website", () => {
    mount("[a note](Runbook.md) and [a site](https://example.org)\n\nEnd.");
    const notes = document.querySelectorAll(
      ".live-editor-note-link .cm-atomic-link",
    );
    expect(notes).toHaveLength(1);
    expect(notes[0]).toHaveTextContent("a note");
  });

  it.each([
    ["## Section", "0.6rem"],
    ["### Third", ""],
    ["> quote", "0.2rem"],
  ])("counts the title's space above a first block: %s", (block, space) => {
    mount(`${block}\n\nText.\n`);
    const first = document.querySelector<HTMLElement>(".cm-line")!;
    expect(first.style.paddingTop).toBe(space);
  });

  it("gives no arrow to a link the editor does not open", () => {
    mount("[a file](a.pdf), [a part](#part) and [a site](https://a.org).\n");
    expect(document.querySelectorAll(".live-editor-inert-link")).toHaveLength(
      2,
    );
  });

  it("changes nothing in a note that is only opened", async () => {
    const value = "# T\n1. a\n   1. b\n\n| a |\n|:-:|\n| [[X\\|y]] |\n- [x] c";
    const { view, onChange } = mount(value);
    // The layers over the tables run once the editor is in the page.
    await act(async () => {});
    expect(view.state.doc.toString()).toBe(value);
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe("code in a quote (#972)", () => {
  it("keeps the code block's ground under the quote's bars", () => {
    const code = mount("> ```sh\n> echo hi\n> ```\n").line(2);
    expect(code).toHaveClass("live-editor-quote", "cm-atomic-fenced-code");
    // The `background` shorthand would clear the stylesheet's colour.
    expect(code.style.cssText).not.toMatch(/background(-color)?:/);
    expect(code.style.backgroundImage).toContain("var(--hot)");
  });
});
