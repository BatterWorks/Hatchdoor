// The find bar's Select all, and typing at every match (#985).

import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { completionStatus, startCompletion } from "@codemirror/autocomplete";
import { addCursorBelow, isolateHistory, undo } from "@codemirror/commands";
import {
  findNext,
  openSearchPanel,
  SearchQuery,
  selectNextOccurrence,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { insertLink, setLinePrefix, wrapSelection } from "./commands";
import type { ExplorerNote } from "../../../types";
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

async function mount(value: string, noteCandidates: ExplorerNote[] = []) {
  render(
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery=""
        touch={false}
        noteCandidates={noteCandidates}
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
      // Whether the browser is left to type any of them.
      let left = false;
      for (const data of keys) {
        left =
          fireEvent(
            content,
            new InputEvent("beforeinput", {
              inputType: "insertText",
              data,
              bubbles: true,
              cancelable: true,
            }),
          ) || left;
      }
      return left;
    },
    press: (key: string, held: KeyboardEventInit = {}) =>
      act(() => {
        runScopeHandlers(
          view,
          new KeyboardEvent("keydown", { key, ...held }),
          "editor",
        );
      }),
    // The browser says it at the element the selection starts in.
    paste: (text: string) =>
      fireEvent.paste(content.querySelector(".cm-line") ?? content, {
        clipboardData: { getData: () => text, files: [], items: [] },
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
    expect(editor.text()).toBe("- a\n- b\n- a\n- b\n");
  });

  it("writes no number twice when Enter is pressed in a numbered list", async () => {
    const editor = await mount("1. quokka\n2. quokka\n3. x\n");
    editor.find("quokka");
    editor.selectAll();
    editor.type("a");
    editor.press("Enter");
    expect(editor.text()).toMatch(/^1\. a\n *\n2\. a\n *\n3\. x\n$/);
  });

  it("offers no notes, since a pick would go to one caret", async () => {
    const home = { vault_id: "v", title: "Home", slug: "home" };
    const editor = await mount("quokka\n\nquokka\n", [home]);
    const offered = () => completionStatus(editor.view.state);
    editor.find("quokka");
    editor.selectAll();
    editor.type("a [[");
    act(() => void startCompletion(editor.view));
    await waitFor(() => expect(offered()).toBeNull());
    // One caret in the same place is offered it.
    const anchor = editor.view.state.selection.main.head;
    act(() => editor.view.dispatch({ selection: { anchor } }));
    act(() => void startCompletion(editor.view));
    await waitFor(() => expect(offered()).toBe("active"));
  });

  it("is the one thing that makes several", async () => {
    const editor = await mount("quokka\nquokka\n");
    act(() => editor.view.dispatch({ selection: { anchor: 0, head: 6 } }));
    act(() => void selectNextOccurrence(editor.view));
    expect(editor.selected()).toEqual(["quokka"]);
    act(() => void addCursorBelow(editor.view));
    expect(editor.selected()).toHaveLength(1);
    const adds = editor.view.state
      .facet(EditorView.clickAddsSelectionRange)
      .some((asks) => asks(new MouseEvent("mousedown", { ctrlKey: true })));
    expect(adds).toBe(false);
  });

  it("brings the several back with undo", async () => {
    const editor = await mount("quokka\nquokka\n");
    editor.find("quokka");
    editor.selectAll();
    editor.type("a");
    act(() => editor.view.dispatch({ selection: { anchor: 0 } }));
    act(() => void undo(editor.view));
    expect(editor.selected()).toEqual(["quokka", "quokka"]);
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

describe("the keys at a match in a table (#985)", () => {
  /** Both, since one match in a table is typed over in the same way. */
  const ways = ["Next", "Select all"] as const;

  async function at(way: (typeof ways)[number], row: string) {
    const head = "Above.\n\n| A | B |\n| - | - |\n";
    const editor = await mount(`${head}${row}\n\nBelow.\n`);
    editor.find("quokka");
    if (way === "Next") {
      act(() => {
        findNext(editor.view);
        editor.view.focus();
      });
    } else {
      editor.selectAll();
    }
    return {
      ...editor,
      row: () => {
        const text = editor.text();
        expect(text.startsWith(head)).toBe(true);
        expect(text.endsWith("\n\nBelow.\n")).toBe(true);
        return text.slice(head.length, -"\n\nBelow.\n".length);
      },
    };
  }

  it.each(ways)("keep the row's cells as they were, after %s", async (way) => {
    const editor = await at(way, "| quokka | b |");
    editor.type("a|b");
    expect(editor.row()).toBe("| a\\|b | b |");
    editor.press("Enter");
    editor.press("Enter", { shiftKey: true });
    editor.press("Enter", { ctrlKey: true });
    expect(editor.row()).toBe("| a\\|b | b |");
    editor.press("Backspace");
    editor.press("Backspace");
    expect(editor.row()).toBe("| a | b |");
    for (let n = 0; n < 5; n += 1) {
      editor.press("Backspace");
      editor.press("Delete");
      editor.press("Backspace", { ctrlKey: true });
    }
    expect(editor.row()).toMatch(/^\| *\| b \|$/);
    editor.type("c");
    expect(editor.row()).toMatch(/^\| *c *\| b \|$/);
  });

  it.each(ways)("take a pasted text on one line, after %s", async (way) => {
    const editor = await at(way, "| quokka | b |");
    editor.paste("x | y\r\nz");
    expect(editor.row()).toBe("| x \\| y z | b |");
  });

  it("let no backslash take the cell's own pipe", async () => {
    const editor = await at("Next", "|quokka|b|");
    editor.type("a\\");
    expect(editor.row()).toBe("|a\\ |b|");
    editor.type("|");
    expect(editor.row()).toBe("|a\\| |b|");
  });

  it("type on in a last cell with no pipe after it", async () => {
    const editor = await at("Next", "a | quokka");
    editor.type("x|b");
    expect(editor.row()).toBe("a | x\\|b");
    for (let n = 0; n < 6; n += 1) {
      editor.press("Backspace");
    }
    expect(editor.row()).toMatch(/^a \| *$/);
    editor.type("emu");
    expect(editor.row()).toMatch(/^a \| *emu$/);
  });

  it.each([
    ["|a\\|b|quokka|", ["x"], "", "|a\\|b|x|"],
    ["|quokka|b|", ["a", "\\"], "Delete", "|a\\ |b|"],
    ["|C:\\quokka|b|", [], "Backspace", "|C:\\ |b|"],
    ["|quokka\\|b|c|", ["a", "\\"], "", "|a\\ \\|b|c|"],
    ["|C:\\quokka\\|b|c|", [], "Backspace", "|C:\\ \\|b|c|"],
  ])(
    "leave no backslash to take a pipe of %s",
    async (row, typed, key, left) => {
      const editor = await at("Next", row);
      editor.type(typed.join(""));
      editor.press(key);
      expect(editor.row()).toBe(left);
    },
  );

  it("delete on elsewhere when a cell has no more", async () => {
    const editor = await mount(
      "the quokka\n\n|A|B|\n|-|-|\n|quokka|b|\n\nend\n",
    );
    editor.find("quokka");
    editor.selectAll();
    editor.press("Backspace");
    editor.press("Backspace");
    expect(editor.text()).toBe("the\n\n|A|B|\n|-|-|\n||b|\n\nend\n");
    expect(editor.selected()).toHaveLength(2);
  });

  it("delete in a cell beside one that has no more", async () => {
    const editor = await at("Select all", "|aquokka|quokka|");
    editor.press("Backspace");
    expect(editor.row()).toBe("|a||");
    editor.press("Backspace");
    expect(editor.row()).toBe("|||");
  });

  it.each(ways)(
    "hold after the caret moves in the row, after %s",
    async (way) => {
      const editor = await at(way, "|quokka|b|");
      editor.press("ArrowRight");
      expect(editor.type("s|")).toBe(false);
      expect(editor.row()).toBe("|quokkas\\||b|");
      editor.press("Home");
      editor.press("Backspace");
      editor.press("Enter");
      expect(editor.row()).toBe("|quokkas\\||b|");
    },
  );

  it("hold after undo brings the caret back", async () => {
    const editor = await at("Next", "|quokka|b|");
    editor.type("emu");
    act(() =>
      editor.view.dispatch({
        changes: { from: 0, insert: "x" },
        annotations: isolateHistory.of("full"),
        userEvent: "input",
      }),
    );
    act(() => editor.view.dispatch({ selection: { anchor: 0 } }));
    act(() => void undo(editor.view));
    editor.press("Enter");
    expect(editor.type("s")).toBe(false);
    expect(editor.row()).toBe("|emus|b|");
  });

  it("let go of the table once the caret is out of it", async () => {
    const editor = await at("Next", "|quokka|b|");
    editor.type("emu");
    act(() => editor.view.dispatch({ selection: { anchor: 0 } }));
    const end = editor.text().indexOf("\n\nBelow");
    act(() => editor.view.dispatch({ selection: { anchor: end - 1 } }));
    editor.type("|");
    expect(editor.row()).toBe("|emu|b||");
  });

  it("hold in a row with more cells than columns", async () => {
    const editor = await at("Next", "| [[Home|x]] | quokka |");
    editor.type("emu");
    editor.press("Enter");
    expect(editor.row()).toBe("| [[Home|x]] | emu |");
  });

  it("write no cell where a table is written by hand", async () => {
    for (const note of ["| A | B |\n| - | -", "A | B\n--- | ---\n1 | 2"]) {
      const editor = await mount(note);
      act(() => editor.view.dispatch({ selection: { anchor: note.length } }));
      editor.type(" |");
      expect(editor.text()).toBe(`${note} |`);
      editor.press("Enter");
      expect(editor.view.state.doc.lines).toBe(note.split("\n").length + 1);
      editor.view.destroy();
      document.body.replaceChildren();
    }
  });

  it("replace a selection of more than a row as anywhere else", async () => {
    const table = "| A | B |\n| - | - |\n| 1 | 2 |";
    const editor = await mount(`${table}\n`);
    const all = { anchor: 0, head: table.length };
    act(() => editor.view.dispatch({ selection: all }));
    editor.type("|");
    expect(editor.text()).toBe("|\n");
    act(() => void undo(editor.view));
    editor.press("Enter");
    expect(editor.text()).toBe("\n\n");
  });

  it("paste one line to each when there are as many", async () => {
    const editor = await mount("quokka\n\n|A|B|\n|-|-|\n|quokka|b|\n");
    editor.find("quokka");
    editor.selectAll();
    editor.paste("one\ntwo");
    expect(editor.text()).toBe("one\n\n|A|B|\n|-|-|\n|two|b|\n");
  });

  it("paste as written where no selection is in a table", async () => {
    const editor = await mount("quokka\n\nquokka\n");
    editor.find("quokka");
    editor.selectAll();
    editor.paste("a | b\nc\nd");
    expect(editor.text()).toBe("a | b\nc\nd\n\na | b\nc\nd\n");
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
