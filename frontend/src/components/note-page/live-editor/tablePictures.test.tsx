import { act, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

async function mount(written: string, after = "") {
  const value = `| a | b |\n| - | - |\n| ${written} | alone |\n${after}`;
  const element = (settledFor: string, root: string) => (
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={vi.fn()}
        resolveNote={async () => null}
        resolveAssetSrc={(raw) => `${root}/${raw}`}
        assetsResolvedFor={settledFor}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>
  );
  const { rerender } = render(element("", "/assets"));
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content as HTMLElement)!;
  const source = () => {
    const cell = content.querySelectorAll<HTMLElement>(
      ".cm-atomic-table-cell-source",
    )[2];
    // jsdom gives focus to an editable element only with a tab index.
    cell.tabIndex = 0;
    return cell;
  };
  return {
    view,
    source,
    text: () => view.state.doc.toString(),
    written: (next: string) => value.replace(written, next),
    settle: async (root: string) => {
      rerender(element("settled", root));
      await act(async () => {});
    },
    pictures: () =>
      [...source().parentElement!.querySelectorAll("img")].map((img) =>
        img.getAttribute("src"),
      ),
  };
}

/** What a cell shows of its source while the caret is elsewhere. */
function shown(source: HTMLElement): string {
  const copy = source.cloneNode(true) as HTMLElement;
  for (const hidden of copy.querySelectorAll(
    ".live-editor-cell-picture, .cm-atomic-mark",
  )) {
    hidden.remove();
  }
  return copy.textContent!.trim();
}

/** Whether the stylesheet is told that there is text beside the picture. */
const hasText = (source: HTMLElement) =>
  source.classList.contains("live-editor-cell-beside-picture");

describe("a picture in a table cell of the live editor (#971)", () => {
  it.each([
    ["quokka beside ![](pic.png)", "quokka beside"],
    ["![the alt](pic.png) quokka", "quokka"],
    ["<div>quokka ![](pic.png)</div>", "<div>quokka </div>"],
    ["one ![a](pic.png) two ![b](_b_/c_d_.png) three", "one  two  three"],
    ["**bold** ![](pic.png 'title')", "bold"],
    ["a\\*b ![](pic.png)", "a*b"],
    ["linked [![alt](pic.png)](https://a.example) here", "linked  here"],
    ["`![](pic.png)` as code", "`![](pic.png)` as code"],
    ["[![a](pic.png) caption](https://a.example)", "caption"],
    ["[![a](pic.png) see `x[0]`](https://a.example/b(c(d)))", "see `x[0]`"],
    // No links, so their words are text. The widget takes the first bracket
    // for a link's all the same, and hides it.
    ["[![a](pic.png)](taken in May)", "](taken in May)"],
    ["[![a](pic.png)][draft]", "][draft]"],
    ["\\[![a](pic.png)\\](see)", "[](see)"],
    ["[site](https://a.example)![the alt](pic.png)", "site"],
  ])("shows the text of %s", async (written, expected) => {
    const { source } = await mount(written);
    expect(shown(source())).toBe(expected);
    expect(hasText(source())).toBe(true);
    // The cell still reads back as what is written.
    expect(source().textContent).toBe(written.replaceAll("\\", ""));
  });

  it.each([
    "![](pic.png)",
    "![the alt](pic.png)",
    "**![](pic.png)**",
    "![](a.png)<br>![](b.png)",
    "[![alt](pic.png)](https://a.example)",
    '[![alt](pic.png)](https://a.example "Title")',
    "[![](pic.png)](https://a.example/Foo_(bar))",
    '[![](pic.png)](https://a.example "smile :)")',
    "![a](pic_(1).png)",
  ])("shows no Markdown for %s", async (written) => {
    const { source } = await mount(written);
    expect(hasText(source())).toBe(false);
  });

  it("hides a link by reference around a picture", async () => {
    const { source } = await mount(
      "[![](pic.png)][My Ref]",
      "\n[my ref]: https://a.example\n",
    );
    expect(hasText(source())).toBe(false);
  });

  it("follows a reference that is written later", async () => {
    const { source, view } = await mount("[![](pic.png)][ref]", "\nBelow.\n");
    expect(shown(source())).toBe("][ref]");
    const insert = "\n[ref]: https://a.example\n";
    await act(async () => {
      view.dispatch({ changes: { from: view.state.doc.length, insert } });
    });
    expect(shown(source())).toBe("");
    await act(async () => {
      const to = view.state.doc.length;
      view.dispatch({ changes: { from: to - insert.length, to } });
    });
    expect(shown(source())).toBe("][ref]");
    expect(source().textContent).toBe("[![](pic.png)][ref]");
  });

  it("is not held up by a row of pictures in an open bracket", async () => {
    const row = "![a](x.png) ".repeat(40);
    const { source } = await mount(`[${row}]`);
    expect(shown(source()).replace(/\s/g, "")).toBe("]");
  });

  it("leaves no link arrow behind, and keeps that of a link beside it", async () => {
    const { source } = await mount(
      "[site](https://a.example) ![the alt](https://a.example/pic.png)",
    );
    const arrows = source().querySelectorAll(".cm-atomic-link-icon");
    expect(
      [...arrows].map((arrow) =>
        arrow.classList.contains("live-editor-cell-picture"),
      ),
    ).toEqual([false, true]);
  });

  it("finds a picture with parentheses or angle brackets in its path", async () => {
    const { pictures } = await mount(
      "![a](pic_(1).png) `![](code.png)` ![](<pic.png>)",
    );
    expect(pictures()).toEqual([
      "/assets/pic_(1).png",
      "/assets/code.png",
      "/assets/pic.png",
    ]);
  });

  it("draws the picture the note names", async () => {
    const { pictures, settle } = await mount(
      "text ![](pic.png) ![](my%20pic.png)",
    );
    expect(pictures()).toEqual(["/assets/pic.png", "/assets/my%20pic.png"]);
    // The server has said where they are.
    await settle("/found");
    expect(pictures()).toEqual(["/found/pic.png", "/found/my%20pic.png"]);
  });

  it("writes only what is typed beside the picture", async () => {
    const { source, text, written, pictures } =
      await mount("one  ![](pic.png)");
    await act(async () => {
      source().focus();
      source().querySelector(".live-editor-cell-picture")!.append(" two");
      fireEvent.input(source());
    });
    expect(text()).toBe(written("one  ![](pic.png) two"));
    expect(pictures()).toEqual(["/assets/pic.png"]);
    await act(async () => source().blur());
    expect(shown(source())).toBe("one  two");
    expect(text()).toBe(written("one  ![](pic.png) two"));
  });

  it("takes the mark away with the picture", async () => {
    const { source } = await mount("one ![](pic.png)");
    await act(async () => {
      source().focus();
      source().textContent = "one";
      fireEvent.input(source());
      source().blur();
    });
    expect(hasText(source())).toBe(false);
    expect(shown(source())).toBe("one");
  });
});
