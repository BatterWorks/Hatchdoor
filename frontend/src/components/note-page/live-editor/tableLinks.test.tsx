import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { LiveEditor } from "./LiveEditor";

type ResolveNote = (
  target: string,
) => Promise<{ label: string; missing: boolean } | null>;

async function mount(
  cell: string,
  resolveNote: ResolveNote = async (target) =>
    target === "Nowhere" ? null : { label: target, missing: false },
) {
  const onOpenNote = vi.fn();
  render(
    <MemoryRouter>
      <LiveEditor
        value={`| Host | Notes |\n| --- | --- |\n| Server | ${cell} |\n`}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={onOpenNote}
        resolveNote={resolveNote}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  // The links are drawn once the table is in the page.
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const source = content.querySelectorAll<HTMLElement>(
    ".cm-atomic-table-cell-source",
  )[3];
  return {
    onOpenNote,
    source,
    link: () => source.querySelector(".live-editor-cell-link"),
  };
}

const shown = (source: Element) =>
  source.querySelector(".live-editor-cell-link-text")?.textContent;

describe("a wikilink in a table cell of the live editor (#852)", () => {
  it.each([
    ["[[Runbook]]", "Runbook", "Runbook"],
    ["[[Runbook\\|by an alias]]", "by an alias", "Runbook"],
    ["see [[Runbook#Steps]] first", "Runbook#Steps", "Runbook#Steps"],
    [
      "[[_templates/_daily|the day]]".replace("|", "\\|"),
      "the day",
      "_templates/_daily",
    ],
  ])("draws %s and opens its note on a click", async (cell, label, target) => {
    const { onOpenNote, source, link } = await mount(cell);
    expect(shown(source)).toBe(label);
    // The cell still reads back as what is written.
    expect(source.textContent).toBe(cell.replace("\\|", "|"));

    expect(fireEvent.mouseDown(link()!)).toBe(false);
    fireEvent.click(link()!);
    expect(onOpenNote).toHaveBeenCalledWith({ form: "wikilink", target });
  });

  it.each(["`[[Runbook]]`", "![[Runbook]]", "[[photo.png]]"])(
    "leaves %s as written",
    async (cell) => {
      expect((await mount(cell)).link()).toBeNull();
    },
  );

  it("marks a link to no note", async () => {
    const { link } = await mount("[[Nowhere]]");
    await waitFor(() =>
      expect(link()).toHaveClass("cm-atomic-wiki-link-missing"),
    );
  });

  it("puts the caret in a cell being typed in, and opens nothing", async () => {
    const { onOpenNote, source, link } = await mount("[[Runbook]]");
    // jsdom gives focus to an editable element only with a tab index.
    source.tabIndex = 0;
    act(() => source.focus());
    expect(fireEvent.mouseDown(link()!)).toBe(true);
    fireEvent.click(link()!);
    expect(onOpenNote).not.toHaveBeenCalled();
  });

  it("opens its note while the caret is in the text around the table", async () => {
    const { onOpenNote, link } = await mount("[[Runbook]]");
    const content = screen.getByRole("textbox", { name: "Note body" });
    act(() => content.focus());
    expect(content).toHaveFocus();
    expect(fireEvent.mouseDown(link()!)).toBe(false);
    fireEvent.click(link()!);
    expect(onOpenNote).toHaveBeenCalledTimes(1);
  });

  it("opens its note while the caret is in another cell", async () => {
    const { onOpenNote, link } = await mount("[[Runbook]]");
    const other = document.querySelector<HTMLElement>(
      ".cm-atomic-table-cell-source",
    )!;
    other.tabIndex = 0;
    act(() => other.focus());
    fireEvent.click(link()!);
    expect(onOpenNote).toHaveBeenCalledTimes(1);
  });

  it("shows an archived note's path while the caret is in the text", async () => {
    let answer!: (note: { label: string; missing: boolean }) => void;
    const { source } = await mount(
      "[[Archive/Old]]",
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    act(() => screen.getByRole("textbox", { name: "Note body" }).focus());
    await act(async () => answer({ label: "Archive/Old", missing: false }));
    expect(shown(source)).toBe("Archive/Old");
  });

  it("opens the note a link names after it was typed in", async () => {
    const { onOpenNote, source, link } = await mount("[[Old]] and more");
    source.tabIndex = 0;
    act(() => source.focus());
    await act(async () => {
      // A loose space keeps the widget from drawing the cell again.
      link()!.textContent = "[[New]]";
      source.append("  x");
      fireEvent.input(source);
    });
    await act(async () => source.blur());
    fireEvent.click(link()!);
    expect(onOpenNote).toHaveBeenCalledWith({
      form: "wikilink",
      target: "New",
    });
  });

  it.each([
    ["\\[\\[Note\\]\\]", []],
    ["\\[\\[Note\\]\\] or  [[Note]]", ["[[Note]]"]],
    ["[[dir\\note]]", ["[[dir\\note]]"]],
    ["C:\\\\[[Note]]", ["[[Note]]"]],
  ])("draws links and not escaped brackets: %s", async (cell, expected) => {
    const { source } = await mount(cell);
    const drawn = source.querySelectorAll(".live-editor-cell-link");
    expect([...drawn].map((link) => link.textContent)).toEqual(expected);
  });
});
