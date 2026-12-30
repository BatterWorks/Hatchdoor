import { describe, expect, it } from "vitest";

import {
  missingNoteHref,
  newNoteFromLink,
  parseMissingNoteHref,
  type NoteLinkRef,
} from "./missingLinks";

const wikilink = (target: string): NoteLinkRef => ({
  form: "wikilink",
  target,
});
const markdown = (target: string): NoteLinkRef => ({
  form: "markdown",
  target,
});

const HERE = "Journal/2026/Today";

describe("newNoteFromLink", () => {
  it.each([
    ["Triage No Such Note", "Triage No Such Note"],
    ["Triage No Such Note#Part two", "Triage No Such Note"],
    ["Triage No Such Note^block", "Triage No Such Note"],
    ["Triage No Such Note.md", "Triage No Such Note"],
    ["Plan.MD#Part", "Plan"],
    ["Release 2.8", "Release 2.8"],
    ["Node.js", "Node.js"],
  ])("names %s in the open note's folder", (target, name) => {
    expect(newNoteFromLink(wikilink(target), HERE, [])).toEqual({
      folder: "Journal/2026",
      name,
    });
  });

  it("puts a note linked from the Vault root there", () => {
    expect(newNoteFromLink(wikilink("New"), "Today", ["Journal"])).toEqual({
      folder: "",
      name: "New",
    });
  });

  it.each([
    // As written when the Vault has no such folder.
    ["Some Folder/New", [], "Some Folder"],
    ["Some Folder/New", ["Other"], "Some Folder"],
    // In the Vault's own spelling when it has.
    ["some folder/New", ["Some Folder"], "Some Folder"],
    // A path from the root wins over one that ends the same way.
    ["b/New", ["a/b", "b"], "b"],
    ["b/New", ["a/b"], "a/b"],
    // Whole segments only.
    ["b/New", ["a/bb", "ab"], "b"],
    // Of several, the one nearest the open note.
    ["b/New", ["a/b", "Journal/b"], "Journal/b"],
    // A leading slash counts from the Vault root.
    ["/b/New", ["a/b"], "b"],
    ["/New", ["a/b"], ""],
    ["b\\New", ["b"], "b"],
    ["../projects/New", ["Journal/Projects"], "Journal/Projects"],
    ["../New", [], "Journal"],
    ["../../../New", [], "Journal/2026"],
  ])(
    "reads the folder of [[%s]] with folders %j",
    (target, folders, folder) => {
      expect(newNoteFromLink(wikilink(target), HERE, folders)).toEqual({
        folder,
        name: "New",
      });
    },
  );

  it.each([
    ["triage-not-here.md", [], "Journal/2026", "triage-not-here"],
    ["triage-not-here.md#part", [], "Journal/2026", "triage-not-here"],
    ["../My%20plan.md", [], "Journal", "My plan"],
    ["sub/New.md", [], "Journal/2026/sub", "New"],
    // The Vault root is the second reading, for a folder only it has.
    ["Projects/New.md", ["Projects"], "Projects", "New"],
    [
      "Projects/New.md",
      ["Projects", "Journal/2026/Projects"],
      "Journal/2026/Projects",
      "New",
    ],
    ["/Projects/New.md", ["Journal/2026/Projects"], "Projects", "New"],
    ["a\\_b.md", [], "Journal/2026", "a_b"],
  ])(
    "reads the path of [x](%s) with folders %j",
    (path, folders, folder, name) => {
      expect(newNoteFromLink(markdown(path), HERE, folders)).toEqual({
        folder,
        name,
      });
    },
  );

  it.each([
    wikilink("photo.png"),
    wikilink("photo.PNG"),
    wikilink("scan.pdf"),
    wikilink("photo.heif"),
    wikilink("notes.txt"),
    wikilink("board.canvas"),
    wikilink("song.mp3"),
    wikilink("report.docx"),
    // Names a place in its own note, or nothing at all.
    wikilink("#Part two"),
    wikilink("Folder/"),
    wikilink(".md"),
    wikilink(".."),
    // Leaves the Vault, where no note can be.
    markdown("../../../out.md"),
    markdown("photo.png"),
  ])("offers no note for %j", (link) => {
    expect(newNoteFromLink(link, HERE, [])).toBeNull();
  });
});

describe("missingNoteHref", () => {
  it.each([
    wikilink("Folder/A note (draft#Part two"),
    markdown("../My%20plan.md#part"),
    wikilink("50% off?markdown"),
  ])("carries %j to the renderer and back", (link) => {
    const href = missingNoteHref(link);
    expect(href).toMatch(/^\/__missing__\/[^()\s#]+$/);
    expect(parseMissingNoteHref(href)).toEqual(link);
  });

  it("reads a hand-written one without failing", () => {
    expect(parseMissingNoteHref("/__missing__/50%")).toEqual(wikilink("50%"));
    expect(parseMissingNoteHref("/v/x/n/y")).toBeNull();
    expect(parseMissingNoteHref(undefined)).toBeNull();
  });
});
