// The room a page of Settings has, which is not the window's (#1095). jsdom
// lays nothing out, so the live check measures the drawn boxes and this keeps
// the widths the layout turns at.
import { afterEach, describe, expect, it, vi } from "vitest";

import agentKeysCss from "../agent-keys/agent-keys.css?raw";
import settingsCss from "./settings.css?raw";
import { isUnderIndex } from "./underIndex";

const css = settingsCss.replace(/\/\*[\s\S]*?\*\//g, "");

/** The declarations of `selector` while `container` is at most `width` wide.
 * They tie with the rule for any width, so they count only after it. */
function narrow(selector: string, container: string, width: string): string {
  const own = `${selector} {`;
  const everywhere = css.indexOf(`\n${own}`);
  expect(everywhere).toBeGreaterThan(-1);
  const at = `@container ${container} (max-width: ${width}) {`;
  for (
    let from = css.indexOf(at);
    from > -1;
    from = css.indexOf(at, from + 1)
  ) {
    const block = css.slice(from, css.indexOf("\n}", from));
    const start = block.indexOf(`\n  ${own}`);
    if (start > -1) {
      expect(from).toBeGreaterThan(everywhere);
      return block.slice(start, block.indexOf("}", start));
    }
  }
  throw new Error(`no ${selector} in ${at}`);
}

describe("a page of Settings in a narrow window (#1095)", () => {
  it("makes the page and its main column containers", () => {
    expect(css).toMatch(
      /\n\.settings-page \{[^}]*container: settings-page \/ inline-size;/,
    );
    expect(css).toMatch(
      /\n\.settings-main \{[^}]*container: settings-main \/ inline-size;/,
    );
  });

  it("puts a row's control under its label", () => {
    expect(narrow(".settings-row", "settings-main", "34rem")).toContain(
      "grid-template-columns: 1fr;",
    );
    // A draft's row is a row too, with columns of its own on a wide page.
    const draft = css.indexOf("\n.settings-draft-destination {");
    expect(draft).toBeGreaterThan(-1);
    expect(draft).toBeLessThan(
      css.indexOf("@container settings-main (max-width: 34rem)"),
    );
  });

  it("puts the list of pages on top before a page gets less than 20rem", () => {
    expect(narrow(".settings-layout", "settings-page", "39rem")).toContain(
      "grid-template-columns: 1fr;",
    );
    expect(narrow(".settings-index", "settings-page", "39rem")).toContain(
      "position: static;",
    );
    // The list and the gap beside it: what 39rem leaves a page.
    expect(css).toMatch(/grid-template-columns: 17rem 1fr;\s*gap: 2rem;/);
  });
});

describe("the options that name a person (#1095)", () => {
  const sheet = agentKeysCss.replace(/\/\*[\s\S]*?\*\//g, "");

  it("breaks a name longer than a line, at any width", () => {
    expect(sheet).toMatch(
      /\n\.key-scope button \{[^}]*white-space: normal;\s*overflow-wrap: anywhere;/,
    );
  });

  it("stacks them above 640px when they do not fit side by side", () => {
    expect(sheet).toMatch(
      /@media \(min-width: 641px\) \{\s*\.key-scope \{\s*flex-wrap: wrap;/,
    );
  });
});

describe("whether a page stands under the list (#1095)", () => {
  afterEach(() => vi.restoreAllMocks());

  const drawn = (index: { bottom: number }, page: { top: number }) => {
    const layout = document.createElement("div");
    layout.append(
      document.createElement("aside"),
      document.createElement("div"),
    );
    const [list, main] = layout.children;
    vi.spyOn(list, "getBoundingClientRect").mockReturnValue(index as DOMRect);
    vi.spyOn(main, "getBoundingClientRect").mockReturnValue(page as DOMRect);
    return main;
  };

  it("does when it starts below the list's end", () => {
    expect(isUnderIndex(drawn({ bottom: 900 }, { top: 932 }))).toBe(true);
  });

  it("does not beside it, scrolled or not", () => {
    expect(isUnderIndex(drawn({ bottom: 900 }, { top: 106 }))).toBe(false);
    expect(isUnderIndex(drawn({ bottom: 900 }, { top: -400 }))).toBe(false);
  });

  it("does not without a list", () => {
    expect(isUnderIndex(document.createElement("div"))).toBe(false);
    expect(isUnderIndex(null)).toBe(false);
  });
});
