// Writing a table by hand in the editor, and typing where one is drawn (#996).

import { act, fireEvent, render, screen } from "@testing-library/react";
import { undo } from "@codemirror/commands";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { LiveEditor } from "./LiveEditor";

const TABLE = "| C | D |\n| - | - |\n| 1 | 2 |";

/** The editor on `value`, with the focus, and the caret where `¦` is. */
async function mount(value: string) {
  const anchor = value.indexOf("¦");
  render(
    <MemoryRouter>
      <LiveEditor
        value={value.replace("¦", "")}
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
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content)!;
  await act(async () => {
    view.focus();
    view.dispatch({ selection: { anchor } });
    // The editor hears of its focus a moment later.
    await new Promise((resolve) => setTimeout(resolve, 20));
  });

  const press = (key: string) =>
    act(() => {
      runScopeHandlers(view, new KeyboardEvent("keydown", { key }), "editor");
    });
  /** One key, which the browser types where the caret's text is on the page. */
  const typeKey = (data: string) => {
    if (data === "\n") {
      press("Enter");
      return;
    }
    const isLeft = fireEvent(
      content,
      new InputEvent("beforeinput", {
        inputType: "insertText",
        data,
        bubbles: true,
        cancelable: true,
      }),
    );
    if (isLeft) {
      const { head } = view.state.selection.main;
      const { node } = view.domAtPos(head);
      const line = (
        node instanceof Element ? node : node.parentElement
      )?.closest(".cm-line");
      // An empty note shows a placeholder.
      expect(line?.textContent).toContain(view.state.doc.lineAt(head).text);
      act(() =>
        view.dispatch(view.state.replaceSelection(data), {
          userEvent: "input.type",
        }),
      );
    }
  };
  return {
    view,
    content,
    press,
    type: (keys: string) => [...keys].forEach(typeKey),
    text: () => view.state.doc.toString(),
    drawn: () => content.querySelectorAll(".cm-atomic-table").length,
    moveTo: (anchor: number) =>
      act(() => view.dispatch({ selection: { anchor }, userEvent: "select" })),
  };
}

describe("a table written by hand (#996)", () => {
  it.each([
    ["with outer pipes", TABLE],
    ["without outer pipes", "C | D\n--- | ---\n1 | 2"],
  ])("holds what was typed, %s", async (_name, table) => {
    const editor = await mount("End.¦");
    editor.type(`\n\n${table}`);
    expect(editor.text()).toBe(`End.\n\n${table}`);
    expect(editor.drawn()).toBe(0);
  });

  it("holds it above other text, and is drawn once the caret leaves", async () => {
    const editor = await mount("Top.\n\n¦\n\nEnd.");
    editor.type(TABLE);
    expect(editor.text()).toBe(`Top.\n\n${TABLE}\n\nEnd.`);
    expect(editor.drawn()).toBe(0);
    editor.moveTo(`Top.\n\n${TABLE}\n`.length);
    expect(editor.drawn()).toBe(1);
  });

  it("holds it in a quote", async () => {
    const editor = await mount("> x\n>\n> ¦");
    editor.type(TABLE);
    expect(editor.text()).toBe(`> x\n>\n> ${TABLE.replaceAll("\n", "\n> ")}`);
  });

  it("stays as written on the empty line for its next row", async () => {
    const editor = await mount("¦");
    editor.type(`${TABLE}\n`);
    expect(editor.drawn()).toBe(0);
    editor.type("\n");
    expect(editor.drawn()).toBe(1);
  });

  it("stays as written with the caret anywhere in it", async () => {
    const editor = await mount("¦");
    editor.type(TABLE);
    editor.moveTo(0);
    editor.moveTo(12);
    expect(editor.drawn()).toBe(0);
    act(() => editor.view.dispatch({ selection: { anchor: 0, head: 5 } }));
    expect(editor.drawn()).toBe(0);
    editor.type("| x");
    expect(editor.text()).toBe(`| x${TABLE.slice(5)}`);
  });

  it("is drawn while the editor is left, and shows as written again after", async () => {
    const editor = await mount("¦");
    editor.type(TABLE);
    const wait = () => new Promise((resolve) => setTimeout(resolve, 20));
    await act(async () => {
      editor.content.blur();
      await wait();
    });
    expect(editor.drawn()).toBe(1);
    await act(async () => {
      editor.view.focus();
      await wait();
    });
    expect(editor.drawn()).toBe(0);
  });

  it("loses one character to Backspace, or its last line break", async () => {
    const editor = await mount("¦");
    editor.type(`${TABLE}x`);
    editor.press("Backspace");
    editor.press("Backspace");
    expect(editor.text()).toBe(TABLE.slice(0, -1));
    editor.type("|\n");
    editor.press("Backspace");
    expect(editor.text()).toBe(TABLE);
  });

  it("lets the browser compose in it", async () => {
    const editor = await mount("¦");
    editor.type(TABLE);
    fireEvent.compositionStart(editor.content);
    expect(editor.content.querySelector(".live-editor-composing")).toBeNull();
  });

  it("comes back as text when undo puts the caret in it", async () => {
    const editor = await mount("¦\n\nEnd.");
    editor.type(TABLE);
    editor.moveTo(editor.text().length);
    expect(editor.drawn()).toBe(1);
    act(() => void undo(editor.view));
    expect(editor.drawn()).toBe(0);
  });
});

describe("typing where a table is drawn (#996)", () => {
  it("adds a row on the line under it", async () => {
    const editor = await mount(`${TABLE}\n¦\n`);
    expect(editor.drawn()).toBe(1);
    editor.type("| 3 | 4 |");
    expect(editor.text()).toBe(`${TABLE}\n| 3 | 4 |\n`);
  });

  it.each([
    ["before it", `¦${TABLE}\n\nEnd`],
    ["at its end", `${TABLE}¦\n\nEnd`],
  ])("puts the text at the caret %s", async (_name, note) => {
    const editor = await mount(note);
    expect(editor.drawn()).toBe(1);
    editor.type("x|y");
    expect(editor.text()).toBe(note.replace("¦", "x|y"));
  });

  it("leaves a table drawn that came whole, as from the menu", async () => {
    const editor = await mount("End.\n\n¦");
    act(() =>
      editor.view.dispatch({
        changes: { from: 6, insert: `${TABLE}\n` },
        selection: { anchor: 8 },
        userEvent: "input",
      }),
    );
    expect(editor.drawn()).toBe(1);
    editor.type("x");
    expect(editor.text()).toBe(`End.\n\n| x${TABLE.slice(2)}\n`);
    // From here on it is written by hand.
    expect(editor.drawn()).toBe(0);
  });

  it("leaves it drawn when a line is put in above it", async () => {
    const editor = await mount(`¦${TABLE}\n`);
    editor.type("\n");
    expect(editor.text()).toBe(`\n${TABLE}\n`);
    expect(editor.drawn()).toBe(1);
  });
});
