// Long text in Settings (#1078), read from the stylesheet itself: jsdom lays
// nothing out, so the live check measures the drawn boxes and this keeps what
// stops a long value from covering its label or widening the page.
import { describe, expect, it } from "vitest";

import peopleCss from "../people/people.css?raw";
import signingInCss from "../signing-in/signing-in.css?raw";
import accessTableCss from "../vault-access/access-table.css?raw";
import settingsCss from "./settings.css?raw";

/** The declarations of the one rule whose whole selector list is `selector`,
 * outside any media query. */
function rule(selector: string, sheet = settingsCss): string {
  const css = sheet
    .replace(/\/\*[\s\S]*?\*\//g, "")
    // What holds at some widths only.
    .replace(/^@media[^{]*\{[\s\S]*?^\}/gm, "");
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const found = [
    ...css.matchAll(new RegExp(`(?<=^|})\\s*${escaped}\\s*\\{([^}]*)\\}`, "g")),
  ];
  expect(found).toHaveLength(1);
  return found[0][1];
}

describe("a plaque row with a long value (#1078)", () => {
  it("moves the value under the label when the two do not fit side by side", () => {
    const row = rule(".settings-plaque-row");
    expect(row).toMatch(/display:\s*flex;/);
    expect(row).toMatch(/flex-wrap:\s*wrap;/);
    // A basis of its own would count the value as shorter than it is, and it
    // would never move.
    expect(rule(".settings-plaque dd")).not.toMatch(/flex/);
  });

  it("starts a value under its label at the left edge", () => {
    expect(rule(".settings-plaque dd")).not.toMatch(/text-align|margin-left/);
  });

  it("keeps room for the label, which also pushes a value that fits to the right", () => {
    expect(rule(".settings-plaque dt")).toMatch(/flex:\s*1 1 9rem;/);
  });

  it("breaks a label or a value anywhere rather than leave the plaque", () => {
    for (const part of ["dt", "dd"]) {
      const declarations = rule(`.settings-plaque ${part}`);
      expect(declarations).toMatch(/min-width:\s*0;/);
      expect(declarations).toMatch(/overflow-wrap:\s*anywhere;/);
    }
  });
});

describe("a long word in a name (#1078)", () => {
  it("is set to break on the pages and in the dialogs, without squeezing a label", () => {
    expect(rule(".settings-layout,\n.settings-modal")).toMatch(
      /overflow-wrap:\s*break-word;/,
    );
  });

  // Each of these is as wide as its longest word unless told otherwise, and
  // the word then never breaks.
  it.each([
    [".settings-index .settings-vault-index-item .settings-index-title", 0],
    [".settings-notice.is-kept > span", 0],
    [".settings-draft-row", 0],
    [".settings-draft-row .settings-plaque-head", 0],
    [".settings-btn,\n.settings-mini", "100%"],
    [".settings-console-files", "100%"],
    [".settings-modal", "min(32rem, 100%)"],
  ])("finds a line to break on in %s", (selector, width) => {
    expect(rule(selector)).toContain(
      width === 0 ? "min-width: 0;" : `max-width: ${width};`,
    );
  });
});

describe("a long word in a name, where the page gives no line (#1078)", () => {
  it.each([
    ".settings-sec-title",
    ".settings-sec-blurb",
    ".settings-line .settings-row-label .settings-link",
  ])("shrinks %s itself", (selector) => {
    expect(rule(selector)).toMatch(/overflow-wrap:\s*anywhere;/);
  });

  it("lets the button that names a person take a second line", () => {
    const button = rule(".settings-label-row .settings-mini");
    expect(button).toMatch(/white-space:\s*normal;/);
    expect(button).toMatch(/min-width:\s*0;/);
  });

  it("breaks in the folder picker, which is not only in Settings", () => {
    expect(rule(".folder-picker")).toMatch(/overflow-wrap:\s*break-word;/);
    expect(rule(".folder-picker .folder-picker-row-note")).toMatch(
      /max-width:\s*100%;/,
    );
  });

  it("breaks in the parts other features style", () => {
    expect(rule(".access-menu .ui-button", accessTableCss)).toMatch(
      /overflow-wrap:\s*anywhere;/,
    );
    expect(rule(".person-waiting > span", peopleCss)).toMatch(
      /min-width:\s*0;/,
    );
    expect(rule(".access-tick > span", signingInCss)).toMatch(
      /min-width:\s*0;/,
    );
  });
});

describe("the box of an unsaved draft (#1078)", () => {
  it("keeps the date on one line", () => {
    expect(
      rule(".settings-draft-row .settings-plaque-head-row .settings-muted"),
    ).toMatch(/white-space:\s*nowrap;/);
  });

  it("gives its list of Vaults less room before its label, beside it only", () => {
    expect(settingsCss).toMatch(
      /@media \(min-width: 901px\) \{\s*\.settings-draft-destination \{\s*grid-template-columns: minmax\(min-content, 1fr\) minmax\(0, 21\.5rem\);/,
    );
  });
});
