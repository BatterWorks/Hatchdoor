import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import sharedCases from "../markdownLinks.cases.json";
import { noteMarkdown } from "./linkBrackets";
import { linkTarget } from "./referenceLinks";
import { wikilinkSyntax } from "./wikilinkSyntax";

function open(doc: string) {
  return EditorState.create({
    doc,
    extensions: noteMarkdown([wikilinkSyntax]),
  });
}

/** The text of each link the editor draws, brackets and all, and its target. */
function linksIn(state: EditorState): Array<[string, string | null]> {
  const found: Array<[string, string | null]> = [];
  ensureSyntaxTree(state, state.doc.length, 5000)!.iterate({
    enter: ({ name, from, to, node }) => {
      if (name === "Link") {
        found.push([state.sliceDoc(from, to), linkTarget(state, node)]);
      }
    },
  });
  return found;
}

describe("which brackets are a link in the editor (#1004)", () => {
  // Reading and the server are held to the same cases. In three of them the
  // editor's parser itself reads the note another way: a picture's text, which
  // the editor shows as written, and an indented line under a definition.
  const readAnotherWay = [
    "a link inside the text of a reference picture",
    "a link inside a picture inside a link",
    "a second definition indented far",
  ];
  it.each(sharedCases.filter(({ name }) => !readAnotherWay.includes(name)))(
    "$name",
    ({ markdown, links }) => {
      const drawn = linksIn(open(markdown)).map(([, target]) => target);
      const notes = drawn.filter((target) => target?.endsWith(".md"));
      expect([...new Set(notes)].sort()).toEqual(links);
    },
  );

  it.each([
    ["words in brackets", "A [word] and [two][words] and [x][]."],
    ["an address that does not close", "[a](b(c) d"],
    ["a footnote's mark with no footnote", "A[^1]."],
  ])("draws no link for %s", (_name, markdown) => {
    expect(linksIn(open(markdown))).toEqual([]);
  });

  it.each([
    ["(N.md)", "N.md"],
    ["( <a b.md> 'it\\'s' )", "a b.md"],
    ["(a\\)(b).md (t))", "a\\)(b).md"],
    ['(\nN.md\n"t")', "N.md"],
    ["()", null],
    ["(a%20b\u202fc.md)", "a%20b\u202fc.md"],
  ])("draws a link for [x]%s", (address, target) => {
    expect(linksIn(open(`[x]${address}`))).toEqual([[`[x]${address}`, target]]);
  });

  it("looks again when a definition comes, changes its label or goes", () => {
    const text = "A [1][x](N.md) and [y].\n\nMore.\n\n";
    let state = open(text);
    const undefined_ = [["[x](N.md)", "N.md"]];
    expect(linksIn(state)).toEqual(undefined_);

    const end = text.length;
    state = state.update({ changes: { from: end, insert: "[x]: U.md" } }).state;
    expect(linksIn(state)).toEqual([["[1][x]", "U.md"]]);

    state = state.update({
      changes: { from: end + 1, to: end + 2, insert: "y" },
    }).state;
    expect(linksIn(state)).toEqual([...undefined_, ["[y]", "U.md"]]);

    state = state.update({ changes: { from: end, to: end + 9 } }).state;
    expect(linksIn(state)).toEqual(undefined_);
  });

  it("goes on from what it read while the definitions stay the same", () => {
    const text = `${"A [1][x](N.md) line.\n\n".repeat(200)}[x]: U.md`;
    const state = open(text);
    const before = ensureSyntaxTree(state, text.length, 5000)!;
    const edited = state.update({
      changes: { from: text.length, insert: "x" },
    }).state;
    const after = ensureSyntaxTree(edited, edited.doc.length, 5000)!;
    const first = (tree: typeof after) => tree.topNode.firstChild!.toTree();
    expect(first(after)).toBe(first(before));
  });
});
