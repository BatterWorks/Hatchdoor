import type { Nodes } from "mdast";
import { describe, expect, it } from "vitest";

import { attachmentEmbedPath } from "./attachmentDrop";
import { parseNoteEmbedHref } from "./noteEmbeds";
import { parseNoteTree, readNoteSpans, WIKILINK_PATTERN } from "./noteTree";
import sharedCases from "./wikilinks.cases.json";
import {
  markdownAssetHref,
  resolveAssetHref,
  rewriteWikilinks,
} from "./wikilinks";

const VAULT_ID = "vault-1";

// The server's reader is held to the same cases (`wikilinks.rs`).
describe("which wikilinks the page draws (#1004)", () => {
  it.each(sharedCases)("$name", ({ markdown, links }) => {
    const { shownAsWritten } = readNoteSpans(markdown);
    const drawn = [...markdown.matchAll(WIKILINK_PATTERN)]
      .filter((match) => !shownAsWritten(match.index))
      .map(([, , body]) => body);
    expect(drawn).toEqual(links);
  });
});

describe("markdownAssetHref (#907)", () => {
  const base = "/api/v1/vaults/vault-1/assets";
  const none = () => null;

  it.each([
    ["my%20pic.png", "Notes/my%20pic.png"],
    ["100%.png", "Notes/100%25.png"],
    ["100%25.png", "Notes/100%25.png"],
    ["a%232.pdf#page=2", "Notes/a%232.pdf#page=2"],
    ["a\\#2.pdf", "Notes/a%232.pdf"],
    ["../my doc.pdf", "my%20doc.pdf"],
  ])("reads %s from the note's folder when nothing answered", (raw, path) => {
    expect(markdownAssetHref(VAULT_ID, raw, "Notes/Home", none)).toBe(
      `${base}/${path}`,
    );
  });

  it("prefers the server's file, asked for by the decoded path", () => {
    const files = new Map([["/enc/my doc.pdf", "enc/my doc.pdf"]]);
    expect(
      markdownAssetHref(
        VAULT_ID,
        "/enc/my%20doc.pdf#page=2",
        "Notes/Home",
        (path) => files.get(path),
      ),
    ).toBe(`${base}/enc/my%20doc.pdf#page=2`);
  });

  it("leaves an external or rooted address as written", () => {
    for (const raw of [
      "https://example.com/a%20b.png",
      "data:image/png;base64,abc",
      `${base}/a%20b.png`,
    ]) {
      expect(markdownAssetHref(VAULT_ID, raw, "Notes/Home", none)).toBe(raw);
    }
  });
});

describe("resolveAssetHref", () => {
  it("passes through absolute and root paths", () => {
    expect(
      resolveAssetHref(VAULT_ID, "https://cdn.example.com/a.png", "Notes/Home"),
    ).toBe("https://cdn.example.com/a.png");
    expect(resolveAssetHref(VAULT_ID, "/public/a.png", "Notes/Home")).toBe(
      "/public/a.png",
    );
    expect(
      resolveAssetHref(VAULT_ID, "data:image/png;base64,abc", "Notes/Home"),
    ).toBe("data:image/png;base64,abc");
  });

  it("resolves note-relative paths to vault assets with encoding", () => {
    expect(
      resolveAssetHref(
        VAULT_ID,
        "Media stack.png",
        "Notes/40-reference/Homelab Atlas",
      ),
    ).toBe(
      "/api/v1/vaults/vault-1/assets/Notes/40-reference/Media%20stack.png",
    );
    expect(
      resolveAssetHref(VAULT_ID, "../img/a b.png#v=1", "Notes/Sub/Entry"),
    ).toBe("/api/v1/vaults/vault-1/assets/Notes/img/a%20b.png#v=1");
    expect(
      resolveAssetHref(VAULT_ID, "..\\img\\a b.png?raw=1", "Notes/Sub/Entry"),
    ).toBe("/api/v1/vaults/vault-1/assets/Notes/img/a%20b.png?raw=1");
  });

  it("returns raw target when normalization becomes empty", () => {
    expect(resolveAssetHref(VAULT_ID, "../../..", "Notes/Sub/Entry")).toBe(
      "../../..",
    );
  });

  it("keys the resolved href to the given vault", () => {
    expect(resolveAssetHref("vault-2", "Media stack.png", "Notes/Home")).toBe(
      "/api/v1/vaults/vault-2/assets/Notes/Media%20stack.png",
    );
  });
});

describe("uploaded attachment round trip", () => {
  // The embed we write and the href we resolve are computed by different
  // modules. If they ever disagree, every attachment in a subfolder note 404s,
  // which is exactly the bug this pairing fixes.
  it.each(["Home.md", "Projects/Foo.md", "Projects/2026/Q3/Foo.md"])(
    "resolves back to the uploaded path from %s",
    (notePath) => {
      const embed = attachmentEmbedPath("Attachments/report.pdf", notePath);

      expect(resolveAssetHref(VAULT_ID, embed, notePath)).toBe(
        "/api/v1/vaults/vault-1/assets/Attachments/report.pdf",
      );
    },
  );
});

describe("rewriteWikilinks line counts", () => {
  // Under autosave, a rendered tree with fewer lines than the source means
  // every block below the collapse is misaddressed, so an edit writes to the
  // wrong lines and confirms the hash: silent, persisted file corruption.
  it("preserves line count when a note contains a dangling open bracket", () => {
    const input = "TODO link to [[\n\nAnother paragraph with [[Real Note]].";

    const output = rewriteWikilinks(VAULT_ID, input, new Map());

    expect(output.split("\n")).toHaveLength(input.split("\n").length);
  });

  it("leaves a wikilink split across lines as literal text", () => {
    const input = "See [[Real\nNote]] there.";

    expect(rewriteWikilinks(VAULT_ID, input, new Map())).toBe(input);
  });

  it("preserves line count when an embed target spans lines", () => {
    const input = "![[Attachments/a\nb.png]]\n\nAfter.";

    const output = rewriteWikilinks(VAULT_ID, input, new Map());

    expect(output.split("\n")).toHaveLength(input.split("\n").length);
  });

  it("still rewrites an ordinary wikilink to its resolved slug", () => {
    const resolved = new Map([
      ["Real Note", { slug: "real-note", archived: false }],
    ]);

    expect(rewriteWikilinks(VAULT_ID, "See [[Real Note]].", resolved)).toBe(
      "See [Real Note](/v/vault-1/n/real-note).",
    );
  });
});

describe("rewriteWikilinks with files", () => {
  // The address holds the web token, so it never enters the text (#970): the
  // renderer finds it from the path once the Markdown is parsed.
  const files = (markdown: string, assets: [string, string | null][] = []) =>
    rewriteWikilinks(VAULT_ID, markdown, new Map(), new Map(assets));

  it("names an embedded picture or PDF by its path", () => {
    expect(
      files("![[Some document.pdf]] ![[a/shot.png|200]]", [
        ["Some document.pdf", "98_Attachments/Some document.pdf"],
        ["a/shot.png", null],
      ]),
    ).toBe("![Some document\\.pdf](Some%20document.pdf) ![200](a/shot.png)");
  });

  it("names a linked PDF by its path and keeps its page", () => {
    expect(files("[[Plan.pdf#page=3]]")).toBe("[Plan\\.pdf](Plan.pdf#page=3)");
  });

  // #579, ADR-53: a canvas is not drawn, so linked or embedded it is a link
  // to the file, which the asset route sends as a download.
  it("turns a canvas link and a canvas embed into a link to the file", () => {
    expect(
      files("[[Plan.canvas]] and ![[Plan.canvas|the board]]", [
        ["Plan.canvas", "Boards/Plan.canvas"],
      ]),
    ).toBe("[Plan\\.canvas](Plan.canvas) and [the board](Plan.canvas)");
  });

  it("encodes what would break the Markdown link", () => {
    expect(files("![[a (1)/100% <x>.png]]")).toBe(
      "![a \\(1\\)/100% <x>\\.png](a%20%281%29/100%25%20%3Cx%3E.png)",
    );
  });
});

describe("rewriteWikilinks behind a bracket (#997)", () => {
  const resolved = new Map([["Note", { slug: "note", archived: false }]]);
  const hrefs = (markdown: string) => {
    const defined = new Map<string, string>();
    const found: string[] = [];
    const walk = (node: Nodes) => {
      if (node.type === "definition") defined.set(node.identifier, node.url);
      if (node.type === "link") found.push(node.url);
      if (node.type === "linkReference") found.push(`ref ${node.identifier}`);
      if ("children" in node) node.children.forEach(walk);
    };
    walk(parseNoteTree(rewriteWikilinks(VAULT_ID, markdown, resolved)));
    return found;
  };
  const route = `/v/${VAULT_ID}/n/note`;

  it.each([
    ["no definition", "[1][[Note]]", [route]],
    ["the link's text defined", "[1][[Note|x]]\n\n[x]: u.txt", [route]],
    ["the bracket defined", "[1][[Note]]\n\n[1]: u.txt", ["ref 1", route]],
    ["nested brackets", "[a [1]][[Note|x]]\n\n[x]: u.txt", [route]],
    [
      "a wikilink before it",
      "[[Note]][[Note]]\n\n[Note]: u.txt",
      [route, route],
    ],
  ])("leads to its note with %s", (_name, markdown, expected) => {
    expect(hrefs(markdown)).toEqual(expected);
  });

  it("sets nothing between a bracket and the link without a definition", () => {
    expect(rewriteWikilinks(VAULT_ID, "[1][[Note]]", resolved)).toBe(
      `[1][Note](${route})`,
    );
  });

  it("points a link behind an undefined label at its note", () => {
    expect(
      rewriteWikilinks(
        VAULT_ID,
        "[1][x](C%23%20tips.md)",
        new Map(),
        new Map(),
        new Map([["C%23%20tips.md", { slug: "c-tips", archived: false }]]),
      ),
    ).toBe(`[1][x](/v/${VAULT_ID}/n/c-tips)`);
  });
});

describe("rewriteWikilinks and code (#970)", () => {
  const resolved = new Map([["Note", { slug: "note", archived: false }]]);
  const links = new Map([["a.md", { slug: "a", archived: false }]]);
  const rewrite = (markdown: string) =>
    rewriteWikilinks(VAULT_ID, markdown, resolved, new Map(), links);

  it.each([
    ["a fence", "```\n![[p.png]] [[Note]] [x](a.md)\n```"],
    ["a tilde fence holding backticks", "~~~\n```\n[[Note]]\n~~~"],
    ["an unclosed fence", "```\n[[Note]]"],
    ["an indented block", "Text\n\n    ![[p.png]] [x](a.md)"],
    ["a fence in a quote", "> ```\n> ![[p.png]]\n> ```"],
    ["a fence in a callout", "> [!note] T\n> ```\n> ![[p.png]]\n> ```"],
    ["a fence in a list item", "- a\n\n  ```\n  ![[p.png]]\n  ```"],
    ["inline code", "`![[p.png]]` and ``[[Note]] ` ``"],
    ["inline code over two lines", "`a\n![[p.png]] [x](a.md)`"],
    ["a definition in a fence", "> ```\n> [d]: a.md\n> ```"],
    ["math", "$$\n[[Note]]\n$$\n\n$[[Note]]$"],
    ["an HTML block", "<div>\n![[p.png]]\n</div>"],
  ])("leaves %s as written", (_name, markdown) => {
    expect(rewrite(markdown)).toBe(markdown);
  });

  it("still rewrites around it", () => {
    expect(rewrite("`[[Note]]` [[Note]]\n\n    [[Note]]\n\n[[Note]]")).toBe(
      "`[[Note]]` [Note](/v/vault-1/n/note)\n\n    [[Note]]\n\n[Note](/v/vault-1/n/note)",
    );
    // Indented, but it carries the paragraph on.
    expect(rewrite("Text\n    [[Note]]")).toBe(
      "Text\n    [Note](/v/vault-1/n/note)",
    );
    // A backtick with no partner opens nothing.
    expect(rewrite("a ` b [[Note]]")).toBe("a ` b [Note](/v/vault-1/n/note)");
  });

  it("keeps a link's own pipe from ending a table cell", () => {
    expect(rewrite("| a |\n| - |\n| `[[Note|x]]` |")).toBe(
      "| a |\n| - |\n| `[[Note\\|x]]` |",
    );
  });

  it("routes a note link in a definition behind a quote's or a list's marks", () => {
    expect(rewrite("> [d]: a.md\n\n- [e]: <a.md>")).toBe(
      "> [d]: /v/vault-1/n/a\n\n- [e]: /v/vault-1/n/a",
    );
  });
});

describe("rewriteWikilinks with block links (#578)", () => {
  const other = { slug: "other-note", archived: false };
  const link = (markdown: string, target: string) =>
    rewriteWikilinks(VAULT_ID, markdown, new Map([[target, other]]));

  it("points a block link at the block's anchor", () => {
    expect(link("[[Other note#^abc]]", "Other note#^abc")).toBe(
      "[Other note](/v/vault-1/n/other-note#^abc)",
    );
    expect(link("[[Other note^abc|see]]", "Other note^abc")).toBe(
      "[see](/v/vault-1/n/other-note#^abc)",
    );
    expect(link("[[#^abc]]", "#^abc")).toContain(
      "(/v/vault-1/n/other-note#^abc)",
    );
  });

  it("leaves a heading link as it was", () => {
    expect(link("[[Other note#Some Heading]]", "Other note#Some Heading")).toBe(
      "[Other note](/v/vault-1/n/other-note#some-heading)",
    );
    // A heading that happens to be named like the block id is another place.
    expect(link("[[Other note#abc]]", "Other note#abc")).toBe(
      "[Other note](/v/vault-1/n/other-note#abc)",
    );
  });
});

describe("rewriteWikilinks with note embeds (#573, #699)", () => {
  const other = { slug: "other-note", archived: false };
  const embed = (
    markdown: string,
    notes: [string, { slug: string; archived: boolean } | null][],
    assets: [string, string | null][] = [],
  ) => rewriteWikilinks(VAULT_ID, markdown, new Map(notes), new Map(assets));

  it("marks an embedded note for the renderer to draw, not an image (#699)", () => {
    const output = embed("![[Other note]]", [["Other note", other]]);
    expect(output).toBe("[Other note](/__embed__/other-note)");
    expect(parseNoteEmbedHref("/__embed__/other-note")).toEqual({
      slug: "other-note",
      archived: false,
      anchor: "",
    });
  });

  it("carries a heading embed's and a block embed's anchor", () => {
    expect(
      embed("![[Other note#Some Heading]]", [
        ["Other note#Some Heading", other],
      ]),
    ).toBe("[Other note](/__embed__/other-note#some-heading)");
    expect(
      embed("![[Other note#^abc123]]", [["Other note#^abc123", other]]),
    ).toBe("[Other note](/__embed__/other-note#^abc123)");
    expect(
      embed("![[Other note^abc123]]", [["Other note^abc123", other]]),
    ).toBe("[Other note](/__embed__/other-note#^abc123)");
    // The Markdown parser hands the renderer the destination percent-encoded.
    expect(parseNoteEmbedHref("/__embed__/other-note#%5Eabc123")?.anchor).toBe(
      "^abc123",
    );
  });

  it("labels an embed the way the same wikilink is and keeps an archived slug whole", () => {
    const archived = { slug: "Old/Other note.md", archived: true };
    const output = embed("![[Old/Other note]]", [["Old/Other note", archived]]);
    expect(output).toBe(
      "[Old/Other note](/__embed__/Old/Other%20note.md?archived)",
    );
    expect(
      parseNoteEmbedHref("/__embed__/Old/Other%20note.md?archived"),
    ).toEqual({ slug: "Old/Other note.md", archived: true, anchor: "" });
    expect(embed("![[Other note|alias]]", [["Other note", other]])).toBe(
      "[alias](/__embed__/other-note)",
    );
  });

  it("draws an embed of a missing note as the missing-note link", () => {
    expect(embed("![[Missing note]]", [["Missing note", null]])).toBe(
      embed("[[Missing note]]", [["Missing note", null]]),
    );
  });

  it("tries a .md embed as a note even when a file answered to it", () => {
    expect(
      embed(
        "![[Other note.md]]",
        [["Other note.md", other]],
        [["Other note.md", "Other note.md"]],
      ),
    ).toBe("[Other note\\.md](/__embed__/other-note)");
  });

  it("finds a note whose name ends like an extension when no file matches", () => {
    expect(embed("![[Release 2.8]]", [["Release 2.8", other]])).toBe(
      "[Release 2\\.8](/__embed__/other-note)",
    );
  });

  it("keeps image and PDF embeds as files", () => {
    expect(
      embed(
        "![[picture.png]] ![[report.pdf]]",
        [
          ["picture.png", null],
          ["report.pdf", null],
        ],
        [
          ["picture.png", "Attachments/picture.png"],
          ["report.pdf", "Attachments/report.pdf"],
        ],
      ),
    ).toBe("![picture\\.png](picture.png) ![report\\.pdf](report.pdf)");
    // So does a file name nothing resolved.
    expect(
      embed("![[shot.png]]", [["shot.png", null]], [["shot.png", null]]),
    ).toBe("![shot\\.png](shot.png)");
  });
});

describe("rewriteWikilinks with an escaped alias pipe", () => {
  it("renders a table-cell link as a resolved link labelled with its alias", () => {
    const resolved = new Map([
      ["Host - BatterGate", { slug: "host-battergate", archived: false }],
    ]);

    expect(
      rewriteWikilinks(
        VAULT_ID,
        "| 443 | [[Host - BatterGate\\|battergate]] |",
        resolved,
      ),
    ).toBe("| 443 | [battergate](/v/vault-1/n/host-battergate) |");
  });

  it("names an escaped embed's file and labels it with the size suffix", () => {
    const assets = new Map([["image.png", "98_Attachments/image.png"]]);

    expect(
      rewriteWikilinks(
        VAULT_ID,
        "| pic | ![[image.png\\|200]] |",
        new Map(),
        assets,
      ),
    ).toBe("| pic | ![200](image.png) |");
  });
});

describe("rewriteWikilinks with Markdown note links (ADR-28)", () => {
  const resolved = new Map([
    [
      "../20-projects/Beacon%20Launch.md",
      { slug: "beacon-launch", archived: false },
    ],
    [
      "../20-projects/Beacon Launch.md",
      { slug: "beacon-launch", archived: false },
    ],
    ["Install.md", { slug: "install", archived: false }],
    ["Old.md", { slug: "old", archived: true }],
  ]);

  function rewrite(markdown: string): string {
    return rewriteWikilinks(VAULT_ID, markdown, new Map(), new Map(), resolved);
  }

  it("routes a resolved link in-app and keeps its text and title", () => {
    expect(rewrite('[x](../20-projects/Beacon%20Launch.md "t")')).toBe(
      '[x](/v/vault-1/n/beacon-launch "t")',
    );
    expect(rewrite("[x](<../20-projects/Beacon Launch.md>)")).toBe(
      "[x](/v/vault-1/n/beacon-launch)",
    );
  });

  it("lands both anchor spellings on the same heading", () => {
    expect(
      rewrite("[a](Install.md#First%20Run) [b](Install.md#first-run)"),
    ).toBe(
      "[a](/v/vault-1/n/install#first-run) [b](/v/vault-1/n/install#first-run)",
    );
  });

  it("points a block link at the block's anchor (#578)", () => {
    expect(rewrite("[a](Install.md#^abc) [b](Install.md#%5Eabc)")).toBe(
      "[a](/v/vault-1/n/install#^abc) [b](/v/vault-1/n/install#^abc)",
    );
  });

  it("rewrites a reference definition so every use follows", () => {
    expect(rewrite("[see][i] and [i]\n\n[i]: Install.md")).toBe(
      "[see][i] and [i]\n\n[i]: /v/vault-1/n/install",
    );
  });

  it("sends an unresolved target to the missing-link form and an archived one to the archive", () => {
    expect(rewrite("[x](Nope.md) [y](Old.md)")).toBe(
      "[x](/__missing__/Nope.md?markdown) [y](/__archived__/old)",
    );
  });

  it("leaves other links, images and code alone and keeps the line count", () => {
    const markdown = [
      "[pdf](report.pdf) ![x](Install.md) [web](https://example.com/a.md)",
      "`[code](Install.md)`",
      "```",
      "[fenced](Install.md)",
      "```",
    ].join("\n");
    const out = rewrite(markdown);
    expect(out).toBe(markdown);
    expect(out.split("\n")).toHaveLength(markdown.split("\n").length);
  });
});

describe("rewriteWikilinks with Markdown paths to files", () => {
  // The page's text can show a destination, in code or a line that only looks
  // like a definition, and an asset address carries the web token.
  it("leaves every one as written, for the renderer to look up", () => {
    const markdown = [
      "![](c.png) [Read](c.pdf)",
      "[photo]: c.png",
      "",
      "    ![](c.png)",
    ].join("\n");
    const assets = new Map([
      ["c.png", "Attachments/c.png"],
      ["c.pdf", "Attachments/c.pdf"],
    ]);
    expect(rewriteWikilinks(VAULT_ID, markdown, new Map(), assets)).toBe(
      markdown,
    );
  });
});
