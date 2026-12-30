import { act, fireEvent, render, screen } from "@testing-library/react";
import { undo } from "@codemirror/commands";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";
import { lineWithCell, typedInto } from "./tableCells";

describe("a table line with one cell changed (#852)", () => {
  it.each([
    ["keeps the padding", "| one  |   10 |", 0, "one x", "| one x  |   10 |"],
    ["keeps the other cells", "| a | b\\*c |", 0, "x", "| x | b\\*c |"],
    ["needs no outer pipes", "a | b", 1, "c", "a | c"],
    ["fills an empty cell", "| a |    |", 1, "b", "| a | b |"],
    ["fills a cell its row does not have", "| a |", 2, "c", "| a | | c |"],
    ["empties a cell", "| a | b |", 1, "", "| a |  |"],
    ["opens a row whose first cell empties", "a | b", 0, "", "|  | b |"],
    ["closes a row whose last cell empties", "| a | b", 1, "", "| a | |"],
    ["keeps a row that would start a quote", "a | b", 0, ">5", "| >5 | b |"],
    ["keeps a row that would start a list", "a | b |", 0, "- x", "| - x | b |"],
    ["keeps the only cell of a row", "a", 0, "", "| |"],
    ["parts a last backslash from the pipe", "|a|b|", 0, "C:\\", "| C:\\ |b|"],
    ["closes a row ending in a pipe", "a | b", 1, "b\\|", "a | b\\| |"],
  ])("%s", (_name, line, column, text, expected) => {
    expect(lineWithCell(line, column, text)).toBe(expected);
  });
});

describe("what typing makes of a cell's source (#852)", () => {
  it.each([
    ["keeps an escape", "a\\*b", "a*b", "a*b!", "a\\*b!"],
    ["escapes a typed pipe", "a", "a", "a|c", "a\\|c"],
    [
      "keeps the pipe of an alias",
      "[[A\\|b]]",
      "[[A|b]]",
      "[[A|bc]]",
      "[[A\\|bc]]",
    ],
    ["takes an escaped pipe as typed", "a\\", "a\\", "a\\|", "a\\|"],
    [
      "escapes a pipe after an escaped backslash",
      "a",
      "a",
      "a\\\\|b",
      "a\\\\\\|b",
    ],
    [
      "keeps a backslash before a pipe",
      "a\\\\\\|b",
      "a\\|b",
      "a\\|bx",
      "a\\\\\\|bx",
    ],
    [
      "keeps the pipe of an address",
      "[a](b\\|c)",
      "[a](b\\|c)",
      "x[a](b\\|c)",
      "x[a](b\\|c)",
    ],
    [
      "keeps what it cannot place",
      "_a\\_b_",
      "_a\\_b_",
      "x_a\\_b_",
      "x_a\\_b_",
    ],
  ])("%s", (_name, source, before, after, expected) => {
    expect(typedInto(source, before, after)).toBe(expected);
  });
});

const TABLE = [
  "Before.",
  "",
  "| Name | Amount |  Note  |",
  "|:-----|-------:|:------:|",
  "| one  |   10   | a\\*b   |",
  "| two  |   20   |        |",
  "",
  "After.",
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
  const view = EditorView.findFromDOM(content as HTMLElement)!;
  const cell = (index: number) => {
    const source = content.querySelectorAll<HTMLElement>(
      ":is(th, td):not([hidden]) > .cm-atomic-table-cell-source",
    )[index];
    // jsdom gives focus to an editable element only with a tab index.
    source.tabIndex = 0;
    return source;
  };
  return { view, cell, text: () => view.state.doc.toString() };
}

function caretIn(cell: HTMLElement): number {
  const { focusNode, focusOffset } = window.getSelection()!;
  const range = document.createRange();
  range.selectNodeContents(cell);
  range.setEnd(focusNode!, focusOffset);
  return range.toString().length;
}

/** Leave `text` in a cell, as a key pressed in it does. */
async function type(cell: HTMLElement, text: string) {
  await act(async () => {
    cell.focus();
    cell.textContent = text;
    fireEvent.input(cell);
  });
}

describe("typing in a table (#852)", () => {
  it("writes the cell and leaves the rest of the table as it was", async () => {
    const { cell, text } = await mount(TABLE);
    await type(cell(3), "once");
    expect(text()).toBe(TABLE.replace("| one ", "| once "));
  });

  it("keeps a space typed between two words", async () => {
    const { cell, text } = await mount(TABLE);
    await type(cell(3), "one ");
    expect(cell(3).textContent).toBe("one ");
    expect(text()).toBe(TABLE);
    await type(cell(3), "one m");
    expect(text()).toBe(TABLE.replace("| one  ", "| one m  "));
  });

  it("writes a word composed after a space", async () => {
    const { cell, text } = await mount(TABLE);
    await act(async () => {
      cell(3).focus();
      fireEvent.compositionStart(cell(3));
      cell(3).textContent = "one 日本";
      fireEvent.input(cell(3), { isComposing: true });
    });
    expect(text()).toBe(TABLE);
    await act(async () => {
      fireEvent.compositionEnd(cell(3));
    });
    expect(text()).toBe(TABLE.replace("| one  ", "| one 日本  "));
  });

  it("shows an undo, and does not put the undone text back", async () => {
    const { view, cell, text } = await mount(TABLE);
    await type(cell(3), "once");
    await act(async () => {
      undo(view);
    });
    expect(cell(3).textContent).toBe("one");
    await type(cell(4), "11");
    expect(text()).toBe(TABLE.replace(" 10 ", " 11 "));
  });

  it("shows a change made elsewhere, and keeps it", async () => {
    const { view, cell, text } = await mount(TABLE);
    await act(async () => {
      const from = TABLE.indexOf("one");
      view.dispatch({ changes: { from, to: from + 3, insert: "uno" } });
    });
    expect(cell(3).textContent).toBe("uno");
    await type(cell(4), "11");
    expect(text()).toBe(TABLE.replace("one", "uno").replace(" 10 ", " 11 "));
  });

  it("writes in a table inside a quote", async () => {
    const quoted = "> | a | b |\n> | - | - |\n> | c | d |\n> 1 | 2\n";
    const { cell, text } = await mount(quoted);
    expect(cell(3).textContent).toBe("d");
    await type(cell(3), "de");
    expect(text()).toBe(quoted.replace("| d |", "| de |"));
    // A row without a pipe in front: the mark is no part of its first cell.
    expect(cell(4).textContent).toBe("1");
    await type(cell(4), "> 12");
    expect(text()).toBe(
      quoted.replace("| d |", "| de |").replace("> 1 | 2", "> | > 12 | 2 |"),
    );
  });

  it("adds a row on Enter in the last cell, and nothing else", async () => {
    const { cell, text } = await mount(TABLE);
    await type(cell(5), "a*b!");
    await act(async () => {
      cell(8).focus();
      fireEvent.keyDown(cell(8), { key: "Enter" });
    });
    const last = "| two  |   20   |        |";
    expect(text()).toBe(
      TABLE.replace("a\\*b", "a\\*b!").replace(last, `${last}\n|  |  |  |`),
    );
  });

  it.each([
    ["C:\\\\_tmp", "C:\\\\_tmpxyz"],
    ["2 \\* 3 \\* 4", "2 \\* 3 \\* 4xyz"],
    ["`\\\\.`", "`\\\\.`xyz"],
    ["a\\\\\\|b", "a\\\\\\|bxyz"],
  ])("keeps the backslashes of %s key after key", async (source, expected) => {
    const { cell, text } = await mount(`| a |\n| - |\n| ${source} |\n`);
    for (const key of ["x", "y", "z"]) {
      await type(cell(1), cell(1).textContent + key);
    }
    expect(text()).toBe(`| a |\n| - |\n| ${expected} |\n`);
    expect(cell(1).querySelector(".cm-atomic-em")).toBeNull();
  });

  it("keeps the caret at the very start of a table without pipes", async () => {
    const { cell, text } = await mount("a | b\n--- | ---\nc | d\n");
    const first = cell(0);
    await act(async () => {
      first.focus();
      first.textContent = "xa";
      window.getSelection()!.collapse(first.firstChild, 1);
      fireEvent.input(first);
    });
    expect(text()).toBe("xa | b\n--- | ---\nc | d\n");
    expect(document.activeElement).toBe(first);
    expect(caretIn(first)).toBe(1);
  });

  it("writes what is pasted into a word in bold", async () => {
    const { cell, text } = await mount("| a |\n| - |\n| **bold** |\n");
    const word = cell(1).querySelector(".cm-atomic-strong")!;
    await act(async () => {
      cell(1).focus();
      window.getSelection()!.collapse(word.firstChild, 2);
      fireEvent.paste(word, { clipboardData: { getData: () => "p|q\nr" } });
    });
    expect(text()).toBe("| a |\n| - |\n| **bop\\|q rld** |\n");
    const caret = window.getSelection()!;
    expect(caret.focusNode!.textContent!.slice(caret.focusOffset)).toBe("ld");
  });

  it("does not write a composed word over a row that moved", async () => {
    const { view, cell, text } = await mount(TABLE);
    const moved = TABLE.replace("| one ", "| zero").replace("| two ", "| one ");
    await act(async () => {
      cell(3).focus();
      fireEvent.compositionStart(cell(3));
      cell(3).textContent = "one日本";
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: moved },
      });
    });
    await act(async () => {
      fireEvent.compositionEnd(cell(3));
    });
    expect(text()).toBe(moved);
    expect(cell(3).textContent).toBe("zero");
  });

  it("writes on after a composition whose cell went away", async () => {
    const { view, cell, text } = await mount(TABLE);
    await act(async () => {
      cell(3).focus();
      fireEvent.compositionStart(cell(3));
      const at = TABLE.indexOf("\n\nAfter");
      view.dispatch({ changes: { from: at, insert: "\n| new | 1 | x |" } });
    });
    await type(cell(4), "11");
    expect(text()).toContain("|   11   |");
  });

  it("writes text dropped on a cell that never had the caret", async () => {
    const { cell, text } = await mount(TABLE);
    await act(async () => {
      cell(5).textContent = "a*b dropped";
      fireEvent.input(cell(5));
    });
    expect(text()).toBe(TABLE.replace("a\\*b ", "a\\*b dropped "));
  });

  it("leaves the caret at the end when the note shortens the cell", async () => {
    const { view, cell } = await mount(TABLE);
    await act(async () => {
      cell(3).focus();
      window.getSelection()!.collapse(cell(3).firstChild, 3);
      const from = TABLE.indexOf("one");
      view.dispatch({ changes: { from, to: from + 3, insert: "1a" } });
    });
    expect(cell(3).textContent).toBe("1a");
    expect(caretIn(cell(3))).toBe(2);
  });

  it("changes nothing when a cell is entered and left", async () => {
    const { cell, text } = await mount(TABLE);
    for (const index of [3, 5, 8]) {
      await act(async () => cell(index).focus());
      await act(async () => cell(index).blur());
    }
    expect(text()).toBe(TABLE);
  });

  it("aligns the columns as they are written", async () => {
    const { cell } = await mount(TABLE);
    const aligned = [3, 4, 5].map(
      (index) => cell(index).parentElement!.style.textAlign,
    );
    expect(aligned).toEqual(["", "right", "center"]);
  });
});

/** Choose an action from the menu of a cell. */
async function choose(cell: HTMLElement, action: string) {
  await act(async () => {
    fireEvent.contextMenu(cell);
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: action }));
  });
}

describe("a table's menu (#971)", () => {
  const rows = {
    header: "| Name | Amount |  Note  |",
    dashes: "|:-----|-------:|:------:|",
    one: "| one  |   10   | a\\*b   |",
    two: "| two  |   20   |        |",
  };
  const table = (...lines: string[]) =>
    ["Before.", "", ...lines, "", "After.", ""].join("\n");

  it.each([
    [
      "Insert row above",
      [rows.header, rows.dashes, "|  |  |  |", rows.one, rows.two],
    ],
    [
      "Insert row below",
      [rows.header, rows.dashes, rows.one, "|  |  |  |", rows.two],
    ],
    ["Delete row", [rows.header, rows.dashes, rows.two]],
    [
      "Insert column left",
      [
        "| Name |  | Amount |  Note  |",
        "|:-----| --- |-------:|:------:|",
        "| one  |  |   10   | a\\*b   |",
        "| two  |  |   20   |        |",
      ],
    ],
    [
      "Insert column right",
      [
        "| Name | Amount |  |  Note  |",
        "|:-----|-------:| --- |:------:|",
        "| one  |   10   |  | a\\*b   |",
        "| two  |   20   |  |        |",
      ],
    ],
    [
      "Delete column",
      [
        "| Name |  Note  |",
        "|:-----|:------:|",
        "| one  | a\\*b   |",
        "| two  |        |",
      ],
    ],
  ])("%s changes that alone", async (action, expected) => {
    const { cell, text } = await mount(TABLE);
    await choose(cell(4), action);
    expect(text()).toBe(table(...expected));
    expect(screen.queryByRole("button", { name: action })).toBeNull();
  });

  it("undoes an action in one step", async () => {
    const { view, cell, text } = await mount(TABLE);
    await choose(cell(4), "Delete column");
    await act(async () => {
      undo(view);
    });
    expect(text()).toBe(TABLE);
  });

  it.each([
    // Between two empty columns, the text does not say which one is new.
    [
      "Insert column left",
      1,
      "|  |  |\n|:-|-:|\n",
      "|  |  |  |\n|:-| --- |-:|\n",
    ],
    [
      "Insert column right",
      0,
      "|  |  |\n|:-|-:|\n",
      "|  |  |  |\n|:-| --- |-:|\n",
    ],
    ["Delete column", 1, "|  |  |\n|:-|-:|\n", "|  |\n|:-|\n"],
    ["Insert column left", 0, "a | b\n-:|---\n", "|  |a | b\n| --- |-:|---\n"],
    [
      "Insert column right",
      1,
      "a | b\n-:|---\n",
      "a | b |  |\n-:|--- | --- |\n",
    ],
    // One column left is a table only with its pipes.
    ["Delete column", 1, "a | b\n-:|---\n", "| a |\n| -: |\n"],
    ["Delete column", 0, "a | b\n-:|---\n", "| b |\n| --- |\n"],
    // What was a cell must not become a list.
    [
      "Delete column",
      0,
      "a | b | c\n-|-|-\nd | - e | f\n",
      "b | c\n-|-\n| - e | f |\n",
    ],
    // A row shorter or longer than its header.
    [
      "Delete column",
      1,
      "| a | b |\n|-:|-|\n| c |\n| d | e | f |\n",
      "| a |\n|-:|\n| c |\n| d | f |\n",
    ],
    [
      "Insert column right",
      1,
      "| a | b |\n|-:|-|\n| c |\n| d | e | f |\n",
      "| a | b |  |\n|-:|-| --- |\n| c |\n| d | e |  | f |\n",
    ],
    ["Delete column", 0, "| a | b |\n|-|-:|\n| c |\n", "| b |\n|-:|\n|  |\n"],
    ["Delete row", 2, "| a | b |\n|-|-:|\n| c |", "| a | b |\n|-|-:|"],
  ])("%s on cell %i of %j", async (action, index, source, expected) => {
    const { cell, text } = await mount(source);
    await choose(cell(index), action);
    expect(text()).toBe(expected);
  });

  it("keeps the last column, and then adds a row as asked", async () => {
    const { cell, text } = await mount("| a |\n|--:|\n| b |\n");
    await choose(cell(1), "Delete column");
    expect(text()).toBe("| a |\n|--:|\n| b |\n");
    await act(async () => {
      cell(1).focus();
      fireEvent.keyDown(cell(1), { key: "Enter" });
    });
    expect(text()).toBe("| a |\n|--:|\n| b |\n|  |\n");
  });
});

describe("a click on a Markdown link in a cell (#971)", () => {
  const LINKED =
    "See [web](https://a.example).\n\n| a |\n| - |\n| [site](https://b.example) |\n";

  /** Press on the last pixels of a link's text, which end at x = 100. */
  function pressEnd(link: HTMLElement) {
    link.style.fontSize = "16px";
    const rects = [new DOMRect(78, 0, 22, 20)];
    link.getClientRects = () => rects as unknown as DOMRectList;
    return fireEvent.pointerDown(link, { button: 0, clientX: 98, clientY: 10 });
  }

  it("places the caret at the end of the text too", async () => {
    const { cell } = await mount(LINKED);
    // `false` is a press the browser places no caret for.
    expect(
      pressEnd(cell(1).querySelector<HTMLElement>(".cm-atomic-link")!),
    ).toBe(true);
  });

  it("opens from the arrow", async () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    const { cell } = await mount(LINKED);
    const arrow = cell(1).querySelector(".cm-atomic-link-icon")!;
    expect(fireEvent.pointerDown(arrow, { button: 0 })).toBe(false);
    fireEvent.click(arrow);
    expect(open.mock.calls.map(([url]) => url)).toEqual(["https://b.example"]);
    open.mockRestore();
  });

  it("leaves a link in a paragraph as it was", async () => {
    const { view } = await mount(LINKED);
    const link = view.contentDOM.querySelector<HTMLElement>(
      ".cm-line .cm-atomic-link",
    )!;
    // The arrow is part of the text's element there.
    expect(pressEnd(link)).toBe(false);
  });
});

describe("a table in a quote, a list or after spaces (#981)", () => {
  const ROWS = {
    header: "| q | r |",
    dashes: "| - | -: |",
    s: "| s  | t\\*u |",
    v: "v | w",
  };
  const PLAIN = Object.values(ROWS);

  /** `rows` as they are written after `first`, and then after `rest`. */
  const marked = (first: string, rest: string, rows: string[]) =>
    rows.map((row, index) => (index ? rest : first) + row).join("\n") + "\n";

  const places: Array<[string, string, string]> = [
    ["a quote", "> ", "> "],
    ["a quote without a space", ">", ">"],
    ["a callout", "> [!note] Title\n>\n> ", "> "],
    ["a quote in a quote", "> > ", "> > "],
    ["a list", "- ", "  "],
    ["a list with a tab", "-\t", "\t"],
    ["a numbered list, under its text", "1. One\n\n   ", "   "],
    ["a quote in a list", "- > ", "  > "],
    ["spaces", "  ", "  "],
  ];

  const actions: Array<[string, number, string[]]> = [
    [
      "Insert row above",
      3,
      [ROWS.header, ROWS.dashes, "|  |  |", ROWS.s, ROWS.v],
    ],
    [
      "Insert row below",
      3,
      [ROWS.header, ROWS.dashes, ROWS.s, "|  |  |", ROWS.v],
    ],
    ["Delete row", 5, [ROWS.header, ROWS.dashes, ROWS.s]],
    [
      "Insert column left",
      0,
      ["|  | q | r |", "| --- | - | -: |", "|  | s  | t\\*u |", "|  |v | w"],
    ],
    [
      "Insert column right",
      5,
      ["| q | r |  |", "| - | -: | --- |", "| s  | t\\*u |  |", "v | w |  |"],
    ],
    ["Delete column", 0, ["| r |", "| -: |", "| t\\*u |", "| w |"]],
  ];

  describe.each(places)("%s", (_name, first, rest) => {
    it("draws the rows without the mark", async () => {
      const { view, cell } = await mount(marked(first, rest, PLAIN));
      expect(
        [0, 1, 2, 3, 4, 5].map((index) => cell(index).textContent),
      ).toEqual(["q", "r", "s", "t*u", "v", "w"]);
      expect(cell(3).parentElement!.style.textAlign).toBe("right");
      expect(
        view.contentDOM.querySelectorAll(":is(th, td):not([hidden])"),
      ).toHaveLength(6);
    });

    it.each(actions)("%s", async (action, index, expected) => {
      const { cell, text } = await mount(marked(first, rest, PLAIN));
      await choose(cell(index), action);
      expect(text()).toBe(marked(first, rest, expected));
      expect(screen.queryByRole("button", { name: action })).toBeNull();
    });

    it.each(["Tab", "Enter"])("adds a row on %s", async (key) => {
      const { view, cell, text } = await mount(marked(first, rest, PLAIN));
      await act(async () => {
        cell(5).focus();
        fireEvent.keyDown(cell(5), { key });
      });
      expect(text()).toBe(marked(first, rest, [...PLAIN, "|  |  |"]));
      // The caret is in the new row's first cell, which shows no mark.
      expect(cell(6).textContent).toBe("");
      expect(cell(6).contains(window.getSelection()!.focusNode)).toBe(true);
      await act(async () => {
        undo(view);
      });
      expect(text()).toBe(marked(first, rest, PLAIN));
    });
  });

  it.each([
    ["", "> |  | r |", "", 0],
    ["- ", "> | - | r |", "- ", 2],
    ["> 5", "> | > 5 | r |", "> 5", 3],
  ])(
    "keeps the caret when %j needs a pipe in front of the header",
    async (typed, header, shown, at) => {
      const { cell, text } = await mount("> q | r\n> ---|---\n> s | t\n");
      const old = cell(0);
      // jsdom gives focus to an editable element only with a tab index, and the
      // cell drawn in its place has none.
      const { focus } = HTMLElement.prototype;
      const focusing = vi
        .spyOn(HTMLElement.prototype, "focus")
        .mockImplementation(function (this: HTMLElement) {
          this.tabIndex = 0;
          focus.call(this);
        });
      await act(async () => {
        old.focus();
        old.textContent = typed;
        window.getSelection()!.selectAllChildren(old);
        window.getSelection()!.collapseToEnd();
        fireEvent.input(old);
      });
      expect(text()).toBe(`${header}\n> ---|---\n> s | t\n`);
      expect(old.isConnected).toBe(false);
      expect(cell(0).textContent).toBe(shown);
      expect(document.activeElement).toBe(cell(0));
      expect(caretIn(cell(0))).toBe(at);
      focusing.mockRestore();
    },
  );

  it("shows the marks around the caret in a header drawn anew", async () => {
    const { cell } = await mount("> q | r\n> ---|---\n> s | t\n");
    await act(async () => {
      cell(0).focus();
      window.getSelection()!.selectAllChildren(cell(0));
      fireEvent.paste(cell(0), {
        clipboardData: { getData: () => "> **b**" },
      });
    });
    expect(cell(0).textContent).toBe("> **b**");
    expect(cell(0).querySelector(".cm-atomic-strong-wrap")).toHaveClass(
      "active",
    );
  });

  it("goes from cell to cell and back", async () => {
    const { cell } = await mount(marked("- ", "  ", PLAIN));
    // jsdom gives focus to an editable element only with a tab index.
    [0, 1, 2].forEach(cell);
    cell(1).focus();
    fireEvent.keyDown(cell(1), { key: "Tab" });
    expect(document.activeElement).toBe(cell(2));
    fireEvent.keyDown(cell(2), { key: "Enter", shiftKey: true });
    expect(document.activeElement).toBe(cell(1));
    cell(0).focus();
    fireEvent.keyDown(cell(0), { key: "Tab", shiftKey: true });
    expect(document.activeElement).not.toBe(cell(0));
  });

  it("leaves Enter to an input method that ends a word with it", async () => {
    const { cell, text } = await mount(marked("> ", "> ", PLAIN));
    await act(async () => cell(5).focus());
    // `true`: the key is not held back.
    expect(
      fireEvent.keyDown(cell(5), { key: "Enter", isComposing: true }),
    ).toBe(true);
    expect(text()).toBe(marked("> ", "> ", PLAIN));
    expect(document.activeElement).toBe(cell(5));
  });

  it("keeps the last column", async () => {
    const one = marked("> ", "> ", ["| q |", "| - |", "| s |"]);
    const { cell, text } = await mount(one);
    await choose(cell(1), "Delete column");
    expect(text()).toBe(one);
    expect(screen.queryByRole("button", { name: "Delete column" })).toBeNull();
  });
});
