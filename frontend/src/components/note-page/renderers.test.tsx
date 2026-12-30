import { render, screen } from "@testing-library/react";
import ReactMarkdown from "react-markdown";
import { describe, expect, it, vi } from "vitest";

import { NOTE_SYNTAX_PLUGINS } from "../../lib/markdownSyntax";
import {
  createManualMarkdownComponents,
  createNoteMarkdownComponents,
  noteUrlTransform,
} from "./renderers";
import { ResolvedAssetsContext, rewriteWikilinks } from "./wikilinks";

vi.mock("./PdfPreview", () => ({
  PdfPreview: ({ src, label }: { src: string; label: string }) => (
    <div data-testid="pdf-preview" data-src={src}>
      {label}
    </div>
  ),
}));

const VAULT_ID = "vault-1";

function renderMarkdown(markdown: string, assets = new Map<string, string>()) {
  return render(
    <ResolvedAssetsContext.Provider value={assets}>
      <ReactMarkdown
        remarkPlugins={NOTE_SYNTAX_PLUGINS}
        urlTransform={noteUrlTransform}
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {rewriteWikilinks(VAULT_ID, markdown, new Map(), assets)}
      </ReactMarkdown>
    </ResolvedAssetsContext.Provider>,
  );
}

describe("note markdown asset renderer", () => {
  it("renders embedded PDFs with the cross-platform PDF preview", () => {
    renderMarkdown("![Quarterly report](Attachments/report.PDF#page=2)");

    expect(screen.getByTestId("pdf-preview")).toHaveAttribute(
      "data-src",
      "/api/v1/vaults/vault-1/assets/Notes/Attachments/report.PDF#page=2",
    );
    expect(screen.getByTestId("pdf-preview")).toHaveTextContent(
      "Quarterly report",
    );
  });

  it("opens a PDF link written with %20 from the note's folder (#907)", () => {
    renderMarkdown("[doc](my%20doc.pdf) ![full](100%.png)");

    expect(screen.getByRole("link")).toHaveAttribute(
      "href",
      "/api/v1/vaults/vault-1/assets/Notes/my%20doc.pdf",
    );
    expect(screen.getByRole("img", { name: "full" })).toHaveAttribute(
      "src",
      "/api/v1/vaults/vault-1/assets/Notes/100%25.png",
    );
  });

  it("opens and draws the file the server found for a Markdown path (#907)", () => {
    const base = "/api/v1/vaults/vault-1/assets/enc";
    const lookalike = "Text\n[photo]: plain.pdf\n\n    [Read](plain.pdf)";
    renderMarkdown(
      [
        "[far](/enc/my%20doc.pdf) [bare](plain.pdf) [wrapped",
        "text](plain.pdf#page=2) ![x][ref] [![y](my%20pic.png)][ref]",
        "",
        lookalike,
        "",
        "[ref]: /enc/my%20pic.png",
      ].join("\n"),
      new Map([
        ["/enc/my doc.pdf", "enc/my doc.pdf"],
        ["plain.pdf", "enc/plain.pdf"],
        ["/enc/my pic.png", "enc/my pic.png"],
        ["my pic.png", "enc/my pic.png"],
      ]),
    );

    const pdfs = [...document.querySelectorAll("a.pdf-link")];
    expect(pdfs.map((link) => link.getAttribute("href"))).toEqual([
      `${base}/my%20doc.pdf`,
      `${base}/plain.pdf`,
      `${base}/plain.pdf#page=2`,
    ]);
    for (const name of ["x", "y"]) {
      expect(screen.getByRole("img", { name })).toHaveAttribute(
        "src",
        `${base}/my%20pic.png`,
      );
    }
    // Text that only looks like a link shows as written, never as the asset
    // address, which carries the web token.
    expect(document.body.textContent).not.toContain("/api/v1");
  });

  it("finds a file with an odd name (#907)", () => {
    const names = new Map([
      ["shot 10:30.png", "enc/shot 10:30.png"],
      ["literal%20.png", "enc/literal%20.png"],
      ["literal%20.pdf", "enc/literal%20.pdf"],
      ["take#2.png", "enc/take#2.png"],
      ["take#2.pdf", "enc/take#2.pdf"],
      ["why?.pdf", "enc/why?.pdf"],
    ]);
    renderMarkdown(
      "![a](shot%2010:30.png) ![b](literal%20.png) ![c](take\\#2.png) " +
        "[d](take\\#2.pdf) [e](why%3F.pdf) [h](literal%20.pdf#page=3) [f](javascript:alert%281%29) ![g](x:y.png)",
      names,
    );

    const base = "/api/v1/vaults/vault-1/assets/enc";
    const sources = ["a", "b", "c", "g"].map((name) =>
      screen.getByRole("img", { name }).getAttribute("src"),
    );
    expect(sources).toEqual([
      `${base}/shot%2010%3A30.png`,
      `${base}/literal%2520.png`,
      `${base}/take%232.png`,
      null,
    ]);
    const links = [...document.querySelectorAll("a")];
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      `${base}/take%232.pdf`,
      `${base}/why%3F.pdf`,
      `${base}/literal%2520.pdf#page=3`,
      "",
    ]);
  });

  it("shows a wikilink in code as written, without its file's address (#970)", () => {
    const code = [
      "```",
      "![[my pic.png]]",
      "```",
      "",
      "Inline `![[my pic.png]]` and `[[doc.pdf|the paper]]`.",
      "",
      "> [!note]",
      "> ```mermaid",
      "> [[doc.pdf]]",
      "> ```",
      "",
      "    ![[my pic.png]]",
      "",
      "![[my pic.png]]",
    ].join("\n");
    renderMarkdown(
      code,
      new Map([
        ["my pic.png", "enc/my pic.png"],
        ["doc.pdf", "enc/doc.pdf"],
      ]),
    );

    const shown = document.body.textContent ?? "";
    expect(shown.match(/!\[\[my pic\.png\]\]/g)).toHaveLength(3);
    expect(shown).toContain("[[doc.pdf|the paper]]");
    expect(document.body.innerHTML.match(/\/api\/v1/g)).toHaveLength(1);
    expect(screen.getByRole("img")).toHaveAttribute(
      "src",
      "/api/v1/vaults/vault-1/assets/enc/my%20pic.png",
    );
  });

  it("puts no address in the text whatever stands around an embed (#970)", () => {
    const assets = new Map([["p.png", "enc/p.png"]]);
    for (const [before, after] of [
      ["\\", ""],
      ["[x", "](y.png)"],
      ["<b title='", "'>"],
      ["<!-- ", " -->"],
      ["[a]: ", ""],
      ["` ", ""],
      ["``` ", ""],
      ["[^1]: `", "`"],
      ["$", "$"],
      ["| ", " |"],
      ["\t", ""],
      ["-     ", ""],
    ]) {
      const { container, unmount } = renderMarkdown(
        `${before}![[p.png]]${after}\n${before}[[p.png]]${after}`,
        assets,
      );
      expect(container.textContent, before).not.toContain("/api/");
      unmount();
    }
  });

  it("links a canvas a Markdown path names, embedded or not (#970)", () => {
    renderMarkdown(
      "[board](b%231.canvas) ![the board](b%231.canvas)",
      new Map([["b#1.canvas", "enc/b#1.canvas"]]),
    );

    expect(screen.queryByRole("img")).toBeNull();
    for (const name of ["board", "the board"]) {
      expect(screen.getByRole("link", { name })).toHaveAttribute(
        "href",
        "/api/v1/vaults/vault-1/assets/enc/b%231.canvas",
      );
    }
  });

  it("takes no other address that ends in .pdf for a PDF", () => {
    renderMarkdown(
      "![cover](https://example.com/thumb?src=a.pdf) [s](page.html#a.pdf)",
    );

    expect(screen.getByRole("img", { name: "cover" })).toHaveAttribute(
      "src",
      "https://example.com/thumb?src=a.pdf",
    );
    expect(document.querySelector("a.pdf-link")).toBeNull();
  });

  it("keeps non-PDF embeds as lazy images", () => {
    renderMarkdown("![Diagram](Attachments/diagram.png)");

    const image = screen.getByRole("img", { name: "Diagram" });
    expect(image).toHaveAttribute(
      "src",
      "/api/v1/vaults/vault-1/assets/Notes/Attachments/diagram.png",
    );
    expect(image).toHaveAttribute("loading", "lazy");
  });
});

describe("block embeds inside paragraphs", () => {
  // A PDF embed on its own line is parsed as a paragraph containing an image.
  // PdfPreview renders a div (and its loading state renders a p), so leaving
  // the paragraph in place produces invalid nesting: React logs
  // "<p> cannot contain a nested <p>" and the browser silently splits the
  // paragraph, detaching the preview from its own container.
  it("does not wrap a PDF preview in a paragraph", () => {
    const { container } = render(
      <ReactMarkdown
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {"![Report](Attachments/report.pdf)"}
      </ReactMarkdown>,
    );

    expect(container.querySelector("p [data-testid='pdf-preview']")).toBeNull();
    expect(
      container.querySelector("[data-testid='pdf-preview']"),
    ).not.toBeNull();
  });

  it("keeps an ordinary paragraph wrapping its text", () => {
    const { container } = render(
      <ReactMarkdown
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {"Just prose here."}
      </ReactMarkdown>,
    );

    expect(container.querySelector("p")?.textContent).toBe("Just prose here.");
  });

  it("keeps a paragraph that mixes text with an inline image", () => {
    const { container } = render(
      <ReactMarkdown
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {"Before ![Diagram](Attachments/diagram.png) after"}
      </ReactMarkdown>,
    );

    expect(container.querySelector("p")).not.toBeNull();
    expect(container.querySelector("p img")).not.toBeNull();
  });
});

describe("block anchors in the note renderers (#578)", () => {
  function renderNote(markdown: string): HTMLElement {
    return render(
      <ReactMarkdown
        remarkPlugins={NOTE_SYNTAX_PLUGINS}
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {markdown}
      </ReactMarkdown>,
    ).container;
  }

  it("keeps a heading and a block that share a name as two elements", () => {
    renderNote("## Notes\n\nA paragraph. ^notes\n");

    expect(document.getElementById("notes")?.tagName).toBe("H2");
    const block = document.getElementById("^notes");
    expect(block?.tagName).toBe("P");
    expect(block?.textContent).toBe("A paragraph.");
  });

  it.each([
    ["a list item", "- one\n- two ^abc", "LI"],
    ["a plain quote", "> Quoted. ^abc", "BLOCKQUOTE"],
    ["a callout", "> [!note] Title\n> Body. ^abc", "DIV"],
    ["a folding callout", "> [!tip]- Title\n> Body. ^abc", "DETAILS"],
    ["a pull quote", "> [!quote] Someone\n> Said. ^abc", "FIGURE"],
    ["a table", "| a |\n| - |\n| b |\n\n^abc", "DIV"],
    [
      "a line of a callout's first paragraph",
      "> [!note] Title\n> Step. ^abc\n>\n> More.",
      "P",
    ],
    [
      "a callout that is only a title",
      "> [!note] Title ^abc\n>\n> More.",
      "DIV",
    ],
  ])("anchors %s on the element it draws", (_, markdown, tag) => {
    const container = renderNote(markdown);

    const anchored = container.querySelectorAll("[id='^abc']");
    expect(anchored).toHaveLength(1);
    expect(anchored[0].tagName).toBe(tag);
    expect(container.textContent).not.toContain("^abc");
  });

  it("lets the manual choose the ids its blocks get", () => {
    const { container } = render(
      <ReactMarkdown
        remarkPlugins={NOTE_SYNTAX_PLUGINS}
        components={createManualMarkdownComponents(
          new Map(),
          (href, children) => (
            <a href={href}>{children}</a>
          ),
          (id) => (id ? `help-${id}` : undefined),
        )}
      >
        {"A paragraph. ^abc\n\n- item ^def\n\nPlain.\n"}
      </ReactMarkdown>,
    );

    expect(
      Array.from(container.querySelectorAll("[id]")).map((el) => el.id),
    ).toEqual(["help-^abc", "help-^def"]);
  });
});

describe("task lists in the reading view (#852)", () => {
  function renderTasks(markdown: string) {
    return render(
      <ReactMarkdown
        remarkPlugins={NOTE_SYNTAX_PLUGINS}
        components={createNoteMarkdownComponents(
          VAULT_ID,
          "Notes/Entry",
          new Map(),
        )}
      >
        {markdown}
      </ReactMarkdown>,
    );
  }

  it("crosses out a done task's own text and not the items under it", () => {
    const { container } = renderTasks(
      "- [x] Done **well**\n  - Under it\n- [ ] Open\n",
    );
    const done = container.querySelectorAll(".task-done");
    expect(done).toHaveLength(1);
    expect(done[0]).toHaveTextContent(/^Done well$/);
  });

  it("still only shows the state of its boxes", () => {
    renderTasks("- [x] Done\n- [ ] Open\n");
    const [done, open] = screen.getAllByRole("checkbox");
    expect(done).toBeChecked();
    expect(open).not.toBeChecked();
    expect(done).toBeDisabled();
    expect(open).toBeDisabled();
  });
});

describe("the number a list starts at (#972)", () => {
  /** What the list's counter is set to; its first item adds one. */
  const counters = (container: HTMLElement) =>
    Array.from(
      container.querySelectorAll("ol"),
      (list) => list.style.counterReset,
    );

  it("counts from the number the first item is written with", () => {
    const { container } = renderMarkdown("3. three\n4. four\n");
    expect(counters(container)).toEqual(["olc 2"]);
    expect(container.querySelector("ol")).toHaveAttribute("start", "3");
  });

  it("counts from 0", () => {
    const { container } = renderMarkdown("0. zero\n1. one\n");
    expect(counters(container)).toEqual(["olc -1"]);
  });

  it("leaves a list written from 1 to the stylesheet", () => {
    const { container } = renderMarkdown("1. one\n2. two\n");
    expect(counters(container)).toEqual([""]);
  });

  it.each([
    [
      "nested lists",
      "1. one\n\n   3. c\n\n      3. iii\n",
      ["", "olc 2", "olc 2"],
    ],
    ["a quote", "> 5. five\n", ["olc 4"]],
    ["a callout", "> [!note] Steps\n>\n> 5. five\n", ["olc 4"]],
  ])("does so in %s", (_name, markdown, expected) => {
    const { container } = renderMarkdown(markdown);
    expect(counters(container)).toEqual(expected);
  });

  it("does so in the manual", () => {
    const { container } = render(
      <ReactMarkdown
        components={createManualMarkdownComponents(new Map(), (_, text) => (
          <>{text}</>
        ))}
      >
        {"3. three\n"}
      </ReactMarkdown>,
    );
    expect(counters(container)).toEqual(["olc 2"]);
  });
});
