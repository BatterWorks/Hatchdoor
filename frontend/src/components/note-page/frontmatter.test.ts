import { describe, expect, it } from "vitest";

import {
  buildContentWithFrontmatter,
  parseFrontmatterEntries,
  splitFrontmatter,
} from "./frontmatter";

describe("splitFrontmatter", () => {
  it("splits fenced YAML frontmatter from the markdown body", () => {
    expect(splitFrontmatter("---\ntitle: Home\n---\n# Body")).toEqual({
      raw: "title: Home",
      body: "# Body",
    });
  });

  it("leaves content unchanged when there is no closing fence", () => {
    const content = "---\ntitle: Home\n# Body";
    expect(splitFrontmatter(content)).toEqual({ raw: null, body: content });
  });
});

describe("parseFrontmatterEntries", () => {
  it("parses flat scalar fields and simple lists", () => {
    expect(
      parseFrontmatterEntries("title: Home\ntags:\n  - work\n  - planning"),
    ).toMatchObject({
      editable: true,
      entries: [
        { id: "title", key: "title", value: "Home", kind: "text" },
        { id: "tags", key: "tags", value: "work, planning", kind: "list" },
      ],
    });
  });

  it("reads a flow sequence as a list (#817)", () => {
    expect(
      parseFrontmatterEntries(
        "tags: [debops, ansible]\naliases: [\"A note\", 'b c']\nempty: []",
      ),
    ).toMatchObject({
      editable: true,
      entries: [
        { key: "tags", value: "debops, ansible", kind: "list" },
        { key: "aliases", value: "A note, b c", kind: "list" },
        { key: "empty", value: "", kind: "list" },
      ],
    });
  });

  it.each([
    ["a nested flow sequence", "tags: [a, [b, c]]"],
    ["a flow mapping", "owner: {name: Ada}"],
    ["a flow sequence spanning lines", "tags: [a,\n  b]"],
    ["an item holding a comma", 'tags: ["a, b", c]'],
    ["an empty item", "tags: [a, , b]"],
  ])("refuses %s so field editing cannot corrupt it", (_label, raw) => {
    expect(parseFrontmatterEntries(raw)).toEqual({
      editable: false,
      entries: [],
    });
  });

  it("refuses nested mappings so structured editing cannot corrupt them", () => {
    expect(parseFrontmatterEntries("title: Home\nowner:\n  name: Ada")).toEqual(
      { editable: false, entries: [] },
    );
  });
});

describe("buildContentWithFrontmatter", () => {
  it("does not remove an independent byte order mark from the note body", () => {
    const content = "\uFEFF---\ntitle: Old\n---\n\uFEFFBody";
    const { body } = splitFrontmatter(content);
    const entries = [
      { id: "title", key: "title", value: "New", kind: "text" as const },
    ];
    expect(buildContentWithFrontmatter(entries, body, true)).toBe(
      "\uFEFF---\ntitle: New\n---\n\uFEFFBody",
    );
  });

  it("keeps the byte order mark at the beginning through property edits", () => {
    const { body } = splitFrontmatter("\uFEFF---\ntitle: Old\n---\n# Body");
    const entries = [
      { id: "title", key: "title", value: "New", kind: "text" as const },
    ];
    expect(buildContentWithFrontmatter(entries, body, true)).toBe(
      "\uFEFF---\ntitle: New\n---\n# Body",
    );
    expect(buildContentWithFrontmatter([], body, true)).toBe("\uFEFF# Body");
    expect(buildContentWithFrontmatter(entries, "\uFEFF# Body", true)).toBe(
      "\uFEFF---\ntitle: New\n---\n\uFEFF# Body",
    );
  });

  it("serializes edited entries and preserves the body", () => {
    expect(
      buildContentWithFrontmatter(
        [
          { id: "title", key: "title", value: "Home Base", kind: "text" },
          { id: "tags", key: "tags", value: "work, planning", kind: "list" },
        ],
        "# Body",
      ),
    ).toBe("---\ntitle: Home Base\ntags:\n  - work\n  - planning\n---\n# Body");
  });

  it("writes an edited flow list back as a flow list (#817)", () => {
    const content = "---\ntitle: Example\ntags: [debops, ansible]\n---\nBody";
    const { raw, body } = splitFrontmatter(content);
    const { entries } = parseFrontmatterEntries(raw!);
    const next = entries.map((entry) =>
      entry.key === "tags"
        ? { ...entry, value: "debops, ansible, python, c: d" }
        : entry,
    );
    expect(buildContentWithFrontmatter(next, body)).toBe(
      '---\ntitle: Example\ntags: [debops, ansible, python, "c: d"]\n---\nBody',
    );
    const cleared = entries.map((entry) =>
      entry.key === "tags" ? { ...entry, value: " " } : entry,
    );
    expect(buildContentWithFrontmatter(cleared, body)).toBe(
      "---\ntitle: Example\ntags: []\n---\nBody",
    );
  });

  it("writes untouched entries back exactly as the note had them (#817)", () => {
    const raw = [
      "title: 'Example'",
      'first_seen: "2026-11-23"',
      "",
      'version: "1.0"',
      "tags: [ debops,ansible ]",
      "aliases:",
      '    - "One"',
      "  - two",
      "",
    ].join("\n");
    const { entries } = parseFrontmatterEntries(raw);
    expect(buildContentWithFrontmatter(entries, "Body")).toBe(
      `---\n${raw}\n---\nBody`,
    );

    const next = entries.map((entry) =>
      entry.key === "title" ? { ...entry, value: "Renamed" } : entry,
    );
    expect(buildContentWithFrontmatter(next, "Body")).toBe(
      `---\n${raw.replace("title: 'Example'", "title: Renamed")}\n---\nBody`,
    );
  });

  it("quotes a written flow item the parser would otherwise refuse (#817)", () => {
    const { entries } = parseFrontmatterEntries("tags: [a]");
    const next = entries.map((entry) => ({
      ...entry,
      value: `a, c#, it's, say "hi"`,
    }));
    const content = buildContentWithFrontmatter(next, "Body");
    expect(content).toBe(`---\ntags: [a, "c#", "it's", 'say "hi"']\n---\nBody`);
    expect(
      parseFrontmatterEntries(splitFrontmatter(content).raw!),
    ).toMatchObject({
      editable: true,
      entries: [{ key: "tags", value: `a, c#, it's, say "hi"` }],
    });
  });

  it("keeps a block list a block list when it is edited (#817)", () => {
    const { entries } = parseFrontmatterEntries(
      "tags:\n  - work\n  - planning",
    );
    const next = entries.map((entry) => ({ ...entry, value: "work, later" }));
    expect(buildContentWithFrontmatter(next, "Body")).toBe(
      "---\ntags:\n  - work\n  - later\n---\nBody",
    );
  });

  it("drops empty property names and removes frontmatter when no fields remain", () => {
    expect(
      buildContentWithFrontmatter(
        [{ id: "blank", key: " ", value: "ignored", kind: "text" }],
        "# Body",
      ),
    ).toBe("# Body");
  });
});
