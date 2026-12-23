import { Text } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import { findPlace } from "./place";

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
