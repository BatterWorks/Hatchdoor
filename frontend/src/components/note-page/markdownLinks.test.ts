import type { Nodes } from "mdast";
import { describe, expect, it } from "vitest";

import {
  decodePercent,
  findMarkdownFilePaths,
  findMarkdownNoteLinks,
  noteLinkTarget,
} from "./markdownLinks";
import sharedCases from "./markdownLinks.cases.json";
import { parseNoteTree } from "./noteTree";

function rawPaths(markdown: string): string[] {
  return findMarkdownNoteLinks(markdown).map((link) => link.rawPath);
}

function everyNode(node: Nodes): Nodes[] {
  return [
    node,
    ...("children" in node ? node.children.flatMap(everyNode) : []),
  ];
}

describe("findMarkdownNoteLinks (ADR-28)", () => {
  it("finds inline, angle-bracketed and reference-definition note links", () => {
    const markdown = [
      "See [a](../20-projects/Beacon%20Launch.md) and [b](<../x/Two Words.md>).",
      'Then [c][plan] and [plan]. [d](/20-projects/Plan.md#Goals "t")',
      "",
      "[plan]: ../20-projects/Plan.md",
    ].join("\n");
    expect(rawPaths(markdown)).toEqual([
      "../20-projects/Beacon%20Launch.md",
      "../x/Two Words.md",
      "/20-projects/Plan.md",
      "../20-projects/Plan.md",
    ]);
  });

  it("skips non-note targets, images, code, wikilinks and external URLs", () => {
    const markdown = [
      "[pdf](report.pdf) [video](clip.mp4) [web](https://example.com/a.md)",
      "![img](Note.md) `[code](Note.md)` [[Note.md]] [mail](mailto:x.md)",
      "```",
      "[fenced](Note.md)",
      "```",
      "[proto](//host/a.md) [bare](.md) [ext](Note.markdown)",
    ].join("\n");
    expect(rawPaths(markdown)).toEqual([]);
  });

  it("finds a definition behind the marks of a quote or a list item (#970)", () => {
    const markdown = [
      "> [a]: A.md",
      "",
      "> [!note]",
      ">",
      "> [b]: <B 2.md>",
      "",
      "- [c]: C.md",
      "",
      "  [d]: D.md",
      "",
      "1. > [e]: E.md",
    ].join("\n");
    expect(rawPaths(markdown)).toEqual([
      "A.md",
      "B 2.md",
      "C.md",
      "D.md",
      "E.md",
    ]);
    const [first] = findMarkdownNoteLinks(markdown);
    expect(markdown.slice(first.start, first.end)).toBe("A.md");
  });

  it("counts past a byte order mark (#970)", () => {
    const markdown = "\uFEFFSee [a].\n\n[a]: A.md";
    const [link] = findMarkdownNoteLinks(markdown);
    expect(markdown.slice(link.start, link.end)).toBe("A.md");
  });

  it("takes no definition from a code block or a paragraph (#970)", () => {
    const markdown = [
      "> ```",
      "> [a]: A.md",
      "> ```",
      "",
      "    [b]: B.md",
      "",
      "Text",
      "[c]: C.md",
    ].join("\n");
    expect(rawPaths(markdown)).toEqual([]);
  });

  // The server's scanner is held to the same cases (`markdown_links.rs`).
  it.each(sharedCases)(
    "finds the links the page draws: $name",
    ({ markdown, links }) => {
      const drawn = new Set<string>();
      const defined = new Map<string, string>();
      // A wikilink is a link on the page before the parser sees it.
      const shown = markdown.replace(/(?<!!)\[\[[^\]\r\n]+\]\]/g, "[w](/w)");
      const nodes = everyNode(parseNoteTree(shown));
      for (const node of nodes) {
        if (node.type === "definition" && !defined.has(node.identifier)) {
          defined.set(node.identifier, node.url);
        }
      }
      for (const node of nodes) {
        if (node.type === "link") drawn.add(node.url);
        if (node.type === "linkReference") {
          drawn.add(defined.get(node.identifier) ?? "");
        }
      }
      expect([...drawn].filter((url) => url.endsWith(".md")).sort()).toEqual(
        links,
      );

      // A definition is located whether or not a link uses it.
      const unused = [...defined.values()].filter((url) => !drawn.has(url));
      expect(
        new Set(rawPaths(markdown).filter((path) => !unused.includes(path))),
      ).toEqual(new Set(links));
    },
  );

  it("finds a link behind a lone backtick, which the page draws", () => {
    expect(rawPaths("[a](A.md) ` [b](B.md)\n[c](C.md)")).toEqual([
      "A.md",
      "B.md",
      "C.md",
    ]);
  });

  it("locates the destination so an angle-bracketed one can be replaced whole", () => {
    const markdown = "x [a](<Two Words.md#Top>) y";
    const [link] = findMarkdownNoteLinks(markdown);
    expect(link.angle).toBe(true);
    expect(markdown.slice(link.start, link.end)).toBe("Two Words.md#Top");
    expect(link.anchor).toBe("Top");
  });
});

describe("noteLinkTarget", () => {
  it("separates the anchor and needs .md on the path, not the anchor", () => {
    expect(noteLinkTarget("Install.md#First%20Run")).toEqual({
      rawPath: "Install.md",
      anchor: "First%20Run",
    });
    expect(noteLinkTarget("Install#x.md")).toBeNull();
  });

  it("takes .md in any case, as the server does (#675)", () => {
    expect(noteLinkTarget("Upper.MD")).toEqual({
      rawPath: "Upper.MD",
      anchor: "",
    });
    expect(noteLinkTarget("a/Mixed.Md#top")).toEqual({
      rawPath: "a/Mixed.Md",
      anchor: "top",
    });
    expect(noteLinkTarget(".MD")).toBeNull();
    expect(noteLinkTarget("Note.MDX")).toBeNull();
  });
});

describe("decodePercent", () => {
  it("keeps a bare percent literal", () => {
    expect(decodePercent("Save%2020%%20now.md")).toBe("Save 20% now.md");
    expect(decodePercent("Caf%C3%A9.md")).toBe("Café.md");
    expect(decodePercent("%FF.md")).toBe("%FF.md");
  });
});

describe("findMarkdownFilePaths (#907)", () => {
  it("finds every form a file is named in, decoded and once", () => {
    const markdown = [
      "![one](my%20pic.png) [far](/enc/my%20doc.pdf#page=2) [bare](plain.pdf)",
      "[![a](in%20link.png)](Note.md) [![b](in-ref.png)][ref] ![c](<my pic.png>)",
      "text [wrapped",
      "over two lines](wrapped.pdf) [odd](doc%232%20%28a.pdf) ![d](100%.png)",
      "",
      "[ref]: /enc/ref%20pic.png 'title'",
    ].join("\n");
    const paths = findMarkdownFilePaths(markdown);
    // An escaped name is asked for as written too, since a file can have it.
    expect(paths.filter((path) => !/%[0-9A-F]{2}/.test(path))).toEqual([
      "my pic.png",
      "/enc/my doc.pdf",
      "plain.pdf",
      "in link.png",
      "in-ref.png",
      "wrapped.pdf",
      "doc#2 (a.pdf",
      "100%.png",
      "/enc/ref pic.png",
    ]);
    expect(paths).toContain("my%20pic.png");
  });

  it("finds a file named on the next line (#1004)", () => {
    expect(
      findMarkdownFilePaths(
        "> [p]:\r\n> a.png\n\n![b](\nb.png)\n\n[c](\n  c.pdf\n  'title')",
      ),
    ).toEqual(["a.png", "b.png", "c.pdf"]);
    expect(
      findMarkdownFilePaths(
        "[a]:\na.png\n[b]:\nb.png\nText ![c](c.png\n'title') [d](d.pdf\n)",
      ),
    ).toEqual(["a.png", "b.png", "c.png", "d.pdf"]);
  });

  it("finds a definition inside a quote and a list item", () => {
    expect(
      findMarkdownFilePaths(
        "> [!note]\n> [a]: /enc/a.png\n\n- item\n\n      [b]: b.png\n1. [c]: c.png",
      ),
    ).toEqual(["/enc/a.png", "b.png", "c.png"]);
  });

  it("asks for no note, no address and no path without an extension", () => {
    expect(
      findMarkdownFilePaths(
        "[a](Note.md#x) [b](https://example.com/a.pdf) [c](#top) [d](folder/x)",
      ),
    ).toEqual([]);
  });
});
