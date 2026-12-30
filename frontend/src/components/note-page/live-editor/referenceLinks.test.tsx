import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { LiveEditor } from "./LiveEditor";

function mount(value: string, searchQuery = "") {
  const onOpenNote = vi.fn();
  const { container } = render(
    <MemoryRouter>
      <LiveEditor
        value={value}
        searchQuery={searchQuery}
        touch={false}
        noteCandidates={[]}
        formatNoteLink={(note) => `[[${note.title}]]`}
        onOpenNote={onOpenNote}
        resolveNote={async () => null}
        resolveAssetSrc={(raw) => `/assets/${raw}`}
        onChange={vi.fn()}
        onCommit={vi.fn()}
      />
    </MemoryRouter>,
  );
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content as HTMLElement)!;
  const links = () =>
    Array.from(container.querySelectorAll<HTMLElement>(".cm-atomic-link"));
  /** Clicks the arrow at the end of a link. */
  const open = (link: HTMLElement) => {
    vi.spyOn(link, "getClientRects").mockReturnValue([
      { right: 100, top: 0, bottom: 20 },
    ] as unknown as DOMRectList);
    link.style.fontSize = "16px";
    fireEvent.click(link, { clientX: 99, clientY: 10 });
  };
  return { container, view, content, links, open, onOpenNote };
}

describe("links behind brackets in the editor (#1004)", () => {
  it.each([
    ["with no definition", "A [1][x](Target.md) here.", "A [1]x here.", "x"],
    [
      "with a definition",
      "A [1][x](Target.md) here.\n\n[x]: Other.md",
      "A 1(Target.md) here.",
      "1",
    ],
  ])("draws and opens the link Reading has, %s", (_name, value, line, text) => {
    const { container, links, open, onOpenNote } = mount(value);
    expect(container.querySelector(".cm-line")).toHaveTextContent(line);
    // The address of a definition is drawn as a link of its own.
    expect(links()[0]).toHaveTextContent(text);
    expect(links()[0].closest(".live-editor-note-link")).not.toBeNull();

    open(links()[0]);
    expect(onOpenNote).toHaveBeenCalledExactlyOnceWith({
      form: "markdown",
      target: text === "x" ? "Target.md" : "Other.md",
    });
  });

  it.each(["[Plan][p]", "[p][]", "[p]"])("opens the note of %s", (link) => {
    const { links, open, onOpenNote } = mount(
      `See ${link}.\n\n[p]: <My Plan.md#Goal> "t"`,
    );
    open(links()[0]);
    expect(onOpenNote).toHaveBeenCalledExactlyOnceWith({
      form: "markdown",
      target: "My Plan.md#Goal",
    });
  });

  it("opens nothing for an address a definition should not hold", () => {
    const opened = vi.spyOn(window, "open").mockImplementation(() => null);
    const { links, open, onOpenNote } = mount(
      "[p]\n\n[p]: javascript:alert(1)",
    );
    open(links()[0]);
    expect(opened).not.toHaveBeenCalled();
    expect(onOpenNote).not.toHaveBeenCalled();
    opened.mockRestore();
  });

  it("shows the label while the caret is in the link", async () => {
    const { container, view, content } = mount("A [one][x] here.\n\n[x]: U.md");
    const line = () => container.querySelector(".cm-line")!.textContent;
    expect(line()).toBe("A one here.");
    act(() => {
      content.focus();
      view.dispatch({ selection: { anchor: 5 } });
    });
    await waitFor(() => expect(line()).toBe("A [one][x] here."));
    act(() => view.dispatch({ selection: { anchor: 0 } }));
    await waitFor(() => expect(line()).toBe("A one here."));
  });

  it("marks the whole link when a search finds its label", () => {
    const { container } = mount(
      "A [one][quokka] here.\n\n[quokka]: U.md",
      "quokka",
    );
    expect(container.querySelector(".search-hit")).toHaveTextContent("one");
  });
});
