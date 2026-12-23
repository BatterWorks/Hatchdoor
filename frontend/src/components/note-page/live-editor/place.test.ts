import { Text } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";

import { findPlace, readPlace, returnToPlace } from "./place";

const doc = (...lines: string[]) => Text.of(lines);

describe("findPlace (#855)", () => {
  const place = { line: 3, text: "here", offset: 0 };

  it("is the line itself in an unchanged note", () => {
    expect(findPlace(doc("a", "b", "here", "here"), place)).toBe(3);
  });

  it("follows the line when text was added or removed above it", () => {
    expect(findPlace(doc("new", "new", "a", "b", "here"), place)).toBe(5);
    expect(findPlace(doc("here", "c", "d", "e"), place)).toBe(1);
  });

  it("takes the nearest line that says the same", () => {
    expect(findPlace(doc("here", "b", "x", "here", "c"), place)).toBe(4);
  });

  it("stays near when the line is gone, within a shorter note", () => {
    expect(findPlace(doc("a", "b", "c", "d"), place)).toBe(3);
    expect(findPlace(doc("a"), place)).toBe(1);
  });
});

describe("a place in the pane (#855)", () => {
  // jsdom has no layout, so every line sits at 0: what is left to test is
  // which line names the place, and which way the pane moves.
  function mountInPane(text: string) {
    const pane = document.createElement("div");
    pane.className = "note-pane";
    document.body.append(pane);
    return { pane, view: new EditorView({ doc: text, parent: pane }) };
  }

  it("is named by the first line with text", () => {
    const { view } = mountInPane("\n  \nfirst\nsecond");
    expect(readPlace(view)).toMatchObject({ line: 3, text: "first" });
    view.destroy();
  });

  it("scrolls the pane until the line is as far from its top as it was", () => {
    const { pane, view } = mountInPane("first\nsecond");
    const movedBy = (offset: number) => {
      pane.scrollTop = 100;
      returnToPlace(view, { line: 2, text: "second", offset });
      return pane.scrollTop - 100;
    };
    // 30px further above the pane's top is 30px further down the note.
    expect(movedBy(-30) - movedBy(0)).toBe(30);
    const { offset } = readPlace(view)!;
    const first = { line: 1, text: "first", offset };
    pane.scrollTop = 100;
    returnToPlace(view, first);
    expect(pane.scrollTop).toBe(100);
    view.destroy();
  });

  it("is nothing outside the note pane", () => {
    const view = new EditorView({ doc: "first", parent: document.body });
    expect(readPlace(view)).toBeNull();
    view.destroy();
  });
});
