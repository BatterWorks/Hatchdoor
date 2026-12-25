// What the live editor draws of a note outside its tables: the pictures under
// a line, and code written with four spaces (#985).

import { act, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

function mount(value: string) {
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
        resolveAssetSrc={(raw, form) => `/${form}/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content)!;
  return {
    view,
    content,
    pictures: () =>
      Array.from(
        content.querySelectorAll(".live-editor-image img"),
        (img) => `${img.getAttribute("src")} (${img.getAttribute("alt")})`,
      ),
  };
}

const DEFINED =
  "\n\n[r]: pic.png\n[My  Pic]: <my pic.png> 'Title'\n[r]: b.png\n";

describe("the picture under a line (#985)", () => {
  it.each([
    ["an embed", "![[pic.png]]", "/wikilink/pic.png (pic.png)"],
    [
      "an embed with a width",
      "![[pic.png|200]]",
      "/wikilink/pic.png (pic.png)",
    ],
    ["a Markdown picture", "![alt](pic.png)", "/markdown/pic.png (alt)"],
    ["a name in brackets", "![](<my pic.png>)", "/markdown/my pic.png ()"],
    ["a linked one", "[![a](pic.png)](x.md)", "/markdown/pic.png (a)"],
    ["a reference", "By ![alt][r] here.", "/markdown/pic.png (alt)"],
    ["a label for its text", "![r][]", "/markdown/pic.png (r)"],
    ["a label alone", "![r]", "/markdown/pic.png (r)"],
    ["a label in other letters", "![a][my pic]", "/markdown/my pic.png (a)"],
    [
      "a backslash before a backslash",
      "\\\\![[pic.png]]",
      "/wikilink/pic.png (pic.png)",
    ],
    ["one in a quote", "> ![a][r]", "/markdown/pic.png (a)"],
    [
      "one in another's alt text",
      "![a ![b](b.png)](pic.png)",
      "/markdown/pic.png (a ![b](b.png))",
    ],
  ])("is drawn for %s", (_name, written, expected) => {
    expect(mount(written + DEFINED).pictures()).toEqual([expected]);
  });

  it.each([
    ["code", "One `![[pic.png]]` here."],
    ["code that goes on over a line", "One `code\n![[pic.png]] on` here."],
    ["a fenced block", "```\n![[pic.png]]\n![a](pic.png)\n```"],
    ["code with four spaces", "Text.\n\n    ![[pic.png]] ![a][r]"],
    ["a backslash before it", "\\![[pic.png]] and \\![a](pic.png)"],
    ["an HTML comment", "<!-- ![[pic.png]] -->"],
    ["HTML", "<div>\n![[pic.png]]\n</div>"],
    ["a PDF", "A ![](paper.pdf) and ![](paper.pdf#page=2)."],
    ["a canvas", "![](Plan.canvas)"],
    ["a note", "![](Note.md)"],
    ["a PDF by reference", "![a][p]\n\n[p]: paper.pdf"],
    ["a label nothing defines", "![alt][nowhere] ![nowhere]"],
    ["no address", "![r]()"],
    ["a footnote", "Yes![^1]\n\n[^1]: https://example.com"],
  ])("is not drawn for %s", (_name, written) => {
    expect(mount(written + DEFINED).pictures()).toEqual([]);
  });

  it("follows the definition as it is written", () => {
    const { view, pictures } = mount("![a][x]\n\nText.\n");
    expect(pictures()).toEqual([]);
    act(() =>
      view.dispatch({
        changes: { from: view.state.doc.length, insert: "\n[x]: new.png\n" },
      }),
    );
    expect(pictures()).toEqual(["/markdown/new.png (a)"]);
  });
});

describe("a PDF embed or a formula written as code (#985)", () => {
  it.each([
    ["code", "`![[paper.pdf]] $x$`"],
    ["code that goes on over a line", "`code\n![[paper.pdf]] $x$ on`"],
    ["code with four spaces", "Text.\n\n    ![[paper.pdf]] $x$"],
    ["a backslash before it", "\\![[paper.pdf]] \\$x$"],
  ])("stays as it is in %s", (_name, written) => {
    const { content } = mount(written);
    expect(content.querySelector(".live-editor-pdf")).toBeNull();
    expect(content.querySelector(".live-editor-math-inline")).toBeNull();
  });
});

it("draws a formula with a blank line and four spaces in it (#985)", () => {
  const { content } = mount("a\n\n$$\nx = 1\n\n    y = 2\n$$\n\nend");
  expect(content.querySelector(".live-editor-math")).not.toBeNull();
  expect(content.textContent).not.toContain("$$");
});

describe("code written with four spaces (#985)", () => {
  const slab = (content: HTMLElement) =>
    Array.from(
      content.querySelectorAll(".cm-line.cm-atomic-fenced-code"),
      (line) => line.textContent,
    );

  it.each([
    [
      "at the top level",
      "a\n\n    one\n\n    two\n\nend",
      ["    one", "", "    two"],
    ],
    ["with a tab", "a\n\n\tone\n\nend", ["\tone"]],
    ["in a list", "- a\n\n      one\n\nend", ["      one"]],
    ["that opens a list item", "-     one\n\nend", ["one"]],
    ["in a quote", "> a\n>\n>     one\n\nend", ["one"]],
    ["in a callout", "> [!note] a\n> b\n>\n>     one\n\nend", ["one"]],
  ])("gets the slab of a fenced block %s", (_name, value, expected) => {
    const lines = slab(mount(value).content);
    expect(lines).toHaveLength(expected.length);
    lines.forEach((line, index) =>
      expect(line).toContain(expected[index].trim()),
    );
  });

  it("leaves indented text in a paragraph alone", () => {
    expect(slab(mount("a\n    b").content)).toEqual([]);
  });

  it("loses it with its spaces", () => {
    const { view, content } = mount("a\n\n    one\n");
    act(() => view.dispatch({ changes: { from: 3, to: 7 } }));
    expect(slab(content)).toEqual([]);
  });

  it("shows what is selected on it", () => {
    const { view, content } = mount("a\n\n    one two\n\nend");
    const from = view.state.doc.toString().indexOf("two");
    act(() => view.dispatch({ selection: { anchor: from, head: from + 3 } }));
    expect(
      content.querySelector(".cm-atomic-fenced-selection")?.textContent,
    ).toBe("two");
  });
});
