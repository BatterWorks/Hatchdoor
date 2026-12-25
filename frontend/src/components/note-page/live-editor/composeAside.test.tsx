// Text from an input method over the find bar's matches (#996).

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
import { afterEach, describe, expect, it, vi } from "vitest";

import { LiveEditor } from "./LiveEditor";

const ALL_IN_TABLE = "| A | B |\n| - | - |\n| quokka | small quokka |\n";
const NOTE = `a quokka, a Quokka\n\n${ALL_IN_TABLE}\nBelow quokka.\n`;

const soon = () => new Promise((resolve) => setTimeout(resolve, 5));

async function mount(value: string) {
  const onCommit = vi.fn();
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
        onCommit={onCommit}
      />
    </MemoryRouter>,
  );
  await act(async () => {});
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content)!;
  const find = (search: string, how: "Next" | "Select all") => {
    act(() => {
      openSearchPanel(view);
      view.dispatch({
        effects: setSearchQuery.of(new SearchQuery({ search, regexp: true })),
      });
    });
    if (how === "Next") {
      act(() => {
        findNext(view);
        view.focus();
      });
    } else {
      fireEvent.click(screen.getByRole("button", { name: "Select all" }));
    }
  };
  /** Say what the browser says, and change the page where the caret is. */
  const begin = (...steps: string[]) => {
    fireEvent.compositionStart(content);
    for (const step of steps) {
      fireEvent.compositionUpdate(content, { data: step });
      const { focusNode } = window.getSelection()!;
      expect(focusNode?.nodeType).toBe(Node.TEXT_NODE);
      // Not in the note's own text, which the editor reads.
      expect(focusNode?.parentElement?.closest(".cm-line")).toBeNull();
      expect(content).toContainElement(focusNode!.parentElement);
      focusNode!.nodeValue = `\u200b${step}`;
    }
  };
  const compose = async (...steps: string[]) => {
    begin(...steps);
    await act(async () => {
      fireEvent.compositionEnd(content, { data: steps.at(-1) });
      await soon();
    });
  };
  return {
    view,
    content,
    find,
    begin,
    compose,
    onCommit,
    text: () => view.state.doc.toString(),
    selected: () =>
      view.state.selection.ranges.map(({ from, to }) =>
        view.state.sliceDoc(from, to),
      ),
  };
}

describe("composing over matches (#996)", () => {
  it("replaces the one match of Next in a table, and undo brings it back", async () => {
    const note = `${ALL_IN_TABLE}\nBelow quokka.\n`;
    const editor = await mount(note);
    editor.find("quokka", "Next");
    await editor.compose("´", "é");
    expect(editor.text()).toBe(note.replace("quokka", "é"));
    act(() => void undo(editor.view));
    expect(editor.text()).toBe(note);
  });

  it.each([
    ["all in a table", ALL_IN_TABLE],
    ["in and out of a table, and two on a line", NOTE],
  ])("replaces every match, %s", async (_name, note) => {
    const editor = await mount(note);
    editor.find("quokka", "Select all");
    await editor.compose("n", "ni", "你");
    await editor.compose("h", "好");
    expect(editor.text()).toBe(note.replace(/quokka/gi, "你好"));
    act(() => void undo(editor.view));
    expect(editor.text()).toBe(note);
  });

  it("keeps the row's cells as they were", async () => {
    const editor = await mount("|A|B|\n|-|-|\n|quokka|b|\n");
    editor.find("quokka", "Next");
    await editor.compose("a|b\\");
    expect(editor.text()).toBe("|A|B|\n|-|-|\n|a\\|b\\ |b|\n");
  });

  it("leaves the note as it was when it is cancelled", async () => {
    const editor = await mount(NOTE);
    editor.find("quokka", "Select all");
    const before = editor.selected();
    await editor.compose("n", "");
    expect(editor.text()).toBe(NOTE);
    expect(editor.selected()).toEqual(before);
    await editor.compose("é");
    expect(editor.text()).toBe(NOTE.replace(/quokka/gi, "é"));
  });

  it("writes it before the next key, and before the editor is left", async () => {
    const editor = await mount(ALL_IN_TABLE);
    editor.find("quokka", "Next");
    editor.begin("é");
    act(() => {
      fireEvent.compositionEnd(editor.content, { data: "é" });
      fireEvent(
        editor.content,
        new InputEvent("beforeinput", {
          inputType: "insertText",
          data: "x",
          bubbles: true,
          cancelable: true,
        }),
      );
    });
    expect(editor.text()).toContain("| éx | small quokka |");
    // A browser that does not say that the text is finished.
    editor.begin("ñ");
    act(() => editor.content.blur());
    expect(editor.onCommit).toHaveBeenLastCalledWith(
      expect.stringContaining("| éxñ | small quokka |"),
    );
  });

  it("follows the matches when the note changes meanwhile", async () => {
    const editor = await mount(ALL_IN_TABLE);
    editor.find("quokka", "Select all");
    editor.begin("é");
    act(() =>
      editor.view.dispatch({ changes: { from: 0, insert: "Top.\n\n" } }),
    );
    await act(async () => {
      fireEvent.compositionEnd(editor.content, { data: "é" });
      await soon();
    });
    expect(editor.text()).toBe(
      `Top.\n\n${ALL_IN_TABLE.replaceAll("quokka", "é")}`,
    );
  });

  it("undoes the text alone, not what was typed before", async () => {
    const editor = await mount(ALL_IN_TABLE);
    act(() =>
      editor.view.dispatch({
        changes: { from: 0, insert: "Typed.\n\n" },
        userEvent: "input.type",
      }),
    );
    editor.find("quokka", "Next");
    await editor.compose("´", "é");
    act(() => void undo(editor.view));
    expect(editor.text()).toBe(`Typed.\n\n${ALL_IN_TABLE}`);
  });

  it.each(["Backspace", "Enter", "Escape", "ArrowLeft"])(
    "leaves %s to the input method that takes it",
    async (key) => {
      const editor = await mount(NOTE);
      editor.find("quokka", "Select all");
      const before = editor.selected();
      editor.begin("ni");
      fireEvent.keyDown(editor.content, {
        key,
        keyCode: 229,
        isComposing: true,
      });
      expect(editor.text()).toBe(NOTE);
      expect(editor.selected()).toEqual(before);
      expect(editor.content).toHaveFocus();
      await act(async () => {
        fireEvent.compositionEnd(editor.content, { data: "你" });
        await soon();
      });
      expect(editor.text()).toBe(NOTE.replace(/quokka/gi, "你"));
    },
  );

  it("replaces every match when the caret has left, and lets it be", async () => {
    const note = NOTE.replace("Below quokka.", "End");
    const editor = await mount(note);
    editor.find("quokka", "Select all");
    const long = "a much longer text";
    editor.begin(long);
    const { length } = note;
    act(() => editor.view.dispatch({ selection: { anchor: length } }));
    await act(async () => {
      fireEvent.compositionEnd(editor.content, { data: long });
      await soon();
    });
    const composed = note.replace(/quokka/gi, long);
    expect(editor.text()).toBe(composed);
    expect(editor.view.state.selection.main.head).toBe(composed.length);
  });

  it("keeps matches over several lines when it is cancelled", async () => {
    const note = "foo\nbar\n\nfoo\nbar\n";
    const editor = await mount(note);
    editor.find("foo\\nbar", "Select all");
    expect(editor.selected()).toEqual(["foo\nbar", "foo\nbar"]);
    await editor.compose("n", "");
    expect(editor.text()).toBe(note);
    expect(editor.selected()).toEqual(["foo\nbar", "foo\nbar"]);
  });

  it("takes a text Safari ends with no word of it", async () => {
    const editor = await mount(NOTE);
    editor.find("quokka", "Select all");
    const input = (inputType: string, data: string, isOver = false) => {
      const event = new InputEvent("beforeinput", {
        inputType,
        data,
        bubbles: true,
        cancelable: true,
      });
      // The input goes over what was composed.
      event.getTargetRanges = () =>
        isOver ? [{ collapsed: false } as StaticRange] : [];
      fireEvent(editor.content, event);
    };
    editor.begin("´");
    input("insertCompositionText", "´");
    expect(editor.text()).toBe(NOTE);
    input("insertText", "é", true);
    expect(editor.text()).toBe(NOTE.replace(/quokka/gi, "é"));
  });

  it("leaves a caret in a paragraph and one in a cell to the browser", async () => {
    const editor = await mount(NOTE);
    act(() => editor.view.dispatch({ selection: { anchor: 1 } }));
    fireEvent.compositionStart(editor.content);
    expect(editor.content.querySelector(".live-editor-composing")).toBeNull();
    fireEvent.compositionEnd(editor.content, { data: "" });
    editor.find("quokka", "Next");
    fireEvent.compositionStart(
      editor.content.querySelector(".cm-atomic-table-cell-source")!,
    );
    expect(editor.content.querySelector(".live-editor-composing")).toBeNull();
  });
});

describe("composing over matches in an EditContext, as on Android (#996)", () => {
  const context = new EventTarget();

  afterEach(() => {
    delete (HTMLElement.prototype as { editContext?: EventTarget }).editContext;
  });

  async function onAndroid(
    note: string,
    how: "Next" | "Select all" = "Select all",
  ) {
    Object.defineProperty(HTMLElement.prototype, "editContext", {
      value: context,
      configurable: true,
    });
    const editor = await mount(note);
    const { view } = editor;
    editor.find("quokka", how);
    /** The browser changes the text at the main selection, as it composes. */
    const change = (insert: string, length: number) => {
      const { from, to, empty } = view.state.selection.main;
      act(() => {
        const isTaken = view.state
          .facet(EditorView.inputHandler)
          .some((handle) =>
            handle(view, empty ? to - length : from, to, insert, () => {
              throw new Error("left to the editor");
            }),
          );
        expect(isTaken).toBe(true);
      });
    };
    const say = (type: string) =>
      act(() => void context.dispatchEvent(new Event(type)));
    return { ...editor, change, say };
  }

  it.each([
    ["in and out of a table", NOTE, "Select all"],
    ["all in a table", ALL_IN_TABLE, "Select all"],
    ["one in a table", ALL_IN_TABLE, "Next"],
  ] as const)(
    "replaces the matches once it is finished, %s",
    async (_name, note, how) => {
      const editor = await onAndroid(note, how);
      const typed = `Typed.\n\n${note}`;
      act(() =>
        editor.view.dispatch({
          changes: { from: 0, insert: "Typed.\n\n" },
          userEvent: "input.type",
        }),
      );
      editor.say("compositionstart");
      editor.change("n", 0);
      editor.change("ni", 1);
      editor.change("你", 2);
      expect(editor.text()).toBe(typed.replace("quokka", "你"));
      editor.say("compositionend");
      expect(editor.text()).toBe(
        typed.replace(how === "Next" ? "quokka" : /quokka/gi, "你"),
      );
      act(() => void undo(editor.view));
      expect(editor.text()).toBe(typed);
    },
  );

  it.each(["compositionend", "blur"])(
    "leaves the note as it was when it is cancelled, by %s",
    async (end) => {
      const editor = await onAndroid(NOTE);
      const before = editor.selected();
      editor.say("compositionstart");
      editor.change("n", 0);
      // The editor takes the end of the last letter for a Backspace.
      act(() => {
        const key = new KeyboardEvent("keydown", { key: "Backspace" });
        expect(runScopeHandlers(editor.view, key, "editor")).toBe(true);
      });
      if (end === "blur") {
        act(() => editor.content.blur());
        expect(editor.onCommit.mock.lastCall?.[0] ?? NOTE).toBe(NOTE);
      } else {
        editor.say(end);
      }
      expect(editor.text()).toBe(NOTE);
      expect(editor.selected()).toEqual(before);
    },
  );

  it("replaces every match when the caret has left", async () => {
    const editor = await onAndroid(NOTE);
    editor.say("compositionstart");
    editor.change("你", 0);
    act(() => editor.view.dispatch({ selection: { anchor: 0 } }));
    editor.say("compositionend");
    expect(editor.text()).toBe(NOTE.replace(/quokka/gi, "你"));
    expect(editor.view.state.selection.main.head).toBe(0);
  });
});
