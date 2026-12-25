// The find bar's Select all, and typing at every match (#985).

import { act, fireEvent, render, screen } from "@testing-library/react";
import { undo } from "@codemirror/commands";
import {
  findNext,
  openSearchPanel,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { insertLink, setLinePrefix, wrapSelection } from "./commands";
import { LiveEditor } from "./LiveEditor";

const NOTE = [
  "quokka quokka",
  "",
  "- a quokka",
  "",
  "| Animal | Notes |",
  "| ------ | ----- |",
  "| quokka | the quokka is small |",
  "",
  "Last.",
  "",
].join("\n");

async function mount(value: string) {
  render(
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery=""
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={vi.fn()}
        resolveNote={async () => null}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content)!;
  return {
    view,
    content,
    text: () => view.state.doc.toString(),
    find: (search: string) =>
      act(() => {
        openSearchPanel(view);
        view.dispatch({
          effects: setSearchQuery.of(new SearchQuery({ search })),
        });
      }),
    selectAll: () =>
      fireEvent.click(screen.getByRole("button", { name: "Select all" })),
    selected: () =>
      view.state.selection.ranges.map(({ from, to }) =>
        view.state.sliceDoc(from, to),
      ),
    /** One key at a time, as the browser says it before it types. */
    type: (keys: string) => {
      for (const data of keys) {
        fireEvent(
          content,
          new InputEvent("beforeinput", {
            inputType: "insertText",
            data,
            bubbles: true,
            cancelable: true,
          }),
        );
      }
    },
    press: (key: string) =>
      act(() => {
        runScopeHandlers(view, new KeyboardEvent("keydown", { key }), "editor");
      }),
  };
}

describe("Select all in the find bar (#985)", () => {
  it("selects every match, and typing changes each one", async () => {
    const editor = await mount(NOTE);
    editor.find("quokka");
    editor.selectAll();
    expect(editor.selected()).toEqual(Array(5).fill("quokka"));
    // What is typed goes to the note, not to the button.
    expect(editor.content).toHaveFocus();

    editor.type("emu");
    expect(editor.text()).toBe(NOTE.replaceAll("quokka", "emu"));
    act(() => void undo(editor.view));
    expect(editor.text()).toBe(NOTE);
  });

  it("does so when the first match, or every one, is in a table", async () => {
    const table = NOTE.slice(NOTE.indexOf("| Animal"));
    for (const note of [table, `${table}\nA quokka.\n`]) {
      const editor = await mount(note);
      editor.find("quokka");
      editor.selectAll();
      editor.type("emu");
      expect(editor.text()).toBe(note.replaceAll("quokka", "emu"));
      editor.view.destroy();
      document.body.replaceChildren();
    }
  });

  it("keeps every caret through a pair, Enter and Backspace", async () => {
    const editor = await mount("- quokka\n- quokka\n");
    editor.find("quokka");
    editor.selectAll();
    editor.type("a ");
    editor.type("**");
    expect(editor.selected()).toHaveLength(2);
    editor.press("Backspace");
    editor.press("Backspace");
    editor.press("Backspace");
    expect(editor.selected()).toHaveLength(2);
    editor.press("Enter");
    editor.type("b");
    expect(editor.text()).toMatch(/^- a\n- b\*{0,2}\n- a\n- b\*{0,2}\n$/);
  });

  it("leaves one caret once a cell is clicked", async () => {
    const editor = await mount(NOTE);
    editor.find("quokka");
    editor.selectAll();
    const cell = editor.content.querySelector<HTMLElement>(
      ".cm-atomic-table-cell-source",
    )!;
    cell.tabIndex = 0;
    act(() => cell.focus());
    expect(editor.selected()).toEqual([""]);
  });

  it("types over the one match of Next in a table", async () => {
    const editor = await mount(NOTE.slice(NOTE.indexOf("| Animal")));
    editor.find("quokka");
    act(() => {
      findNext(editor.view);
      editor.view.focus();
    });
    editor.type("emu");
    expect(editor.text()).toContain("| emu | the quokka is small |");
  });
});

describe("the formatting commands with several selections (#985)", () => {
  async function selected(value: string) {
    const editor = await mount(value);
    editor.find("quokka");
    editor.selectAll();
    return editor;
  }

  it("wraps each one, and unwraps them once all are", async () => {
    const editor = await selected("quokka and **quokka**\n");
    act(() => void wrapSelection(editor.view, "**"));
    expect(editor.text()).toBe("**quokka** and **quokka**\n");
    expect(editor.selected()).toEqual(["quokka", "quokka"]);
    act(() => void wrapSelection(editor.view, "**"));
    expect(editor.text()).toBe("quokka and quokka\n");
    expect(editor.selected()).toEqual(["quokka", "quokka"]);
  });

  it("makes a link of each, with the addresses selected", async () => {
    const editor = await selected("quokka, quokka\n");
    act(() => void insertLink(editor.view));
    expect(editor.text()).toBe("[quokka](url), [quokka](url)\n");
    expect(editor.selected()).toEqual(["url", "url"]);
  });

  it("changes each line once, and Tab indents them all", async () => {
    const editor = await selected("quokka quokka\n- quokka\n");
    act(() => void setLinePrefix(editor.view, "- "));
    expect(editor.text()).toBe("- quokka quokka\n- quokka\n");
    editor.press("Tab");
    expect(editor.text()).toBe("  - quokka quokka\n  - quokka\n");
    editor.press("Tab");
    act(() => void setLinePrefix(editor.view, "- "));
    expect(editor.text()).toBe("    quokka quokka\n    quokka\n");
  });
});
