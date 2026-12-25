import { act, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

async function mount(written: string, after = "") {
  const value = `| a | b |\n| - | - |\n| ${written} | alone |\n${after}`;
  const asked: string[] = [];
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
        resolveAssetSrc={(raw, form) => {
          asked.push(form);
          return `${root}/${raw}`;
        }}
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
    /** How each path was said to be written, as it was asked for. */
    forms: () => asked,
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
    ["[![a](pic.png) caption](https://a.example)", "caption"],
    ["[![a](pic.png) see `x[0]`](https://a.example/b(c(d)))", "see `x[0]`"],
    // No links, so their words are text. The widget takes the first bracket
    // for a link's all the same, and hides it.
    ["[![a](pic.png)](taken in May)", "](taken in May)"],
    ["[![a](pic.png)][draft]", "][draft]"],
    ["\\[![a](pic.png)\\](see)", "[](see)"],
    ["[site](https://a.example)![the alt](pic.png)", "site"],
    ["beside ![[pic.png]]", "beside"],
    ["![[pic.png]](left)", "(left)"],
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
    "![[pic.png]]",
    "![[Files/my pic.png\\|200]]",
    "**![[_pic_.png]]** ![](b.png)",
    "[![[pic.png]]](https://a.example)",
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
    expect(pictures()).toEqual(["/assets/pic_(1).png", "/assets/pic.png"]);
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

  it.each([
    ["![[pic.png]]", ["pic.png"]],
    ["![[Files/my pic.png\\|200]]", ["Files/my pic.png"]],
    ["![[pic.png#left\\|a\\|b]]", ["pic.png"]],
    ["![](a.png) ![[b.png]] ![](c.png)", ["a.png", "b.png", "c.png"]],
    ["![](<my pic.png>)", ["my pic.png"]],
    ["![see ![](pic.png)]", ["pic.png"]],
    ["![](https://a.example/pic?of=a.pdf)", ["https://a.example/pic?of=a.pdf"]],
    ["`![](code.png)` ![](pic.png)", ["pic.png"]],
    ["\\![](no.png) ![[pic.png]]", ["pic.png"]],
  ])("draws the pictures of %s (#981)", async (written, expected) => {
    const { pictures } = await mount(written);
    expect(pictures()).toEqual(expected.map((path) => `/assets/${path}`));
  });

  it.each([
    "`![](pic.png)`",
    "`![[pic.png]]`",
    "\\![](pic.png)",
    "\\![[pic.png]]",
    "![[Some note]]",
    "![[paper.pdf]]",
    "![](paper.pdf)",
    "![](Note.md)",
    "![](Plan.canvas)",
    "[[pic.png]]",
  ])("draws none for %s, and shows it as text (#981)", async (written) => {
    const { source, pictures } = await mount(written);
    expect(pictures()).toEqual([]);
    expect(source().parentElement!.dataset.hasImage).toBeUndefined();
    expect(source().textContent).toBe(written.replaceAll("\\", ""));
    expect(source().querySelector(".live-editor-cell-picture")).toBeNull();
  });

  it("says that an embed is written as a wikilink", async () => {
    const { forms } = await mount("![[pic.png]] ![](pic.png)");
    expect(forms().slice(-2)).toEqual(["wikilink", "markdown"]);
  });

  it("writes only what is typed beside an embed", async () => {
    const { source, text, written, pictures } = await mount(
      "one ![[pic.png\\|200]]",
    );
    await act(async () => {
      source().focus();
      source().textContent = "one! ![[pic.png|200]]";
      fireEvent.input(source());
    });
    expect(text()).toBe(written("one! ![[pic.png\\|200]]"));
    expect(pictures()).toEqual(["/assets/pic.png"]);
    await act(async () => source().blur());
    expect(shown(source())).toBe("one!");
  });

  it("draws an embed as it is typed, and takes it away", async () => {
    const { source, pictures } = await mount("one");
    for (const [typed, expected] of [
      ["![[pic.png]]", ["/assets/pic.png"]],
      ["`![[pic.png]]`", []],
    ] as const) {
      await act(async () => {
        source().focus();
        source().textContent = typed;
        fireEvent.input(source());
      });
      expect(pictures()).toEqual(expected);
    }
  });

  it.each(["![](pic.png)", "![[pic.png]]"])(
    "draws %s in the last row once, and one below the table under its line (#981)",
    async (written) => {
      const { view } = await mount(written, "\n![](below.png)\n");
      const under = view.contentDOM.querySelectorAll(".live-editor-image img");
      expect([...under].map((img) => img.getAttribute("src"))).toEqual([
        "/assets/below.png",
      ]);
    },
  );

  it("draws one by reference, as the note defines it (#985)", async () => {
    const { source, pictures, view } = await mount(
      "quokka ![alt][r] ![r] ![no][where]",
      "\n[r]: pic.png\n",
    );
    expect(pictures()).toEqual(["/assets/pic.png", "/assets/pic.png"]);
    expect(shown(source())).toMatch(/^quokka\s+!\[no\]\[where\]$/);

    const from = view.state.doc.toString().indexOf("pic.png");
    await act(async () =>
      view.dispatch({ changes: { from, to: from + 3, insert: "new" } }),
    );
    expect(pictures()).toEqual(["/assets/new.png", "/assets/new.png"]);
  });
});
