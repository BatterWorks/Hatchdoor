import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createRef } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { EditorView } from "@codemirror/view";

import { fetchAttachmentMaxBytes } from "../../../api/writeApi";
import { focusField } from "./focusState";
import { LiveEditor, type LiveEditorHandle } from "./LiveEditor";

vi.mock("../../../api/writeApi", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../api/writeApi")>()),
  fetchAttachmentMaxBytes: vi.fn(),
}));

const mockedMaxBytes = vi.mocked(fetchAttachmentMaxBytes);
const MB = 1024 * 1024;

function pdfOfSize(name: string, bytes: number) {
  const file = new File(["%PDF-1.7"], name, { type: "application/pdf" });
  Object.defineProperty(file, "size", { value: bytes });
  return file;
}

beforeEach(() => {
  mockedMaxBytes.mockResolvedValue(10 * MB);
});

function mount(
  overrides: Partial<React.ComponentProps<typeof LiveEditor>> = {},
) {
  const onChange = vi.fn();
  const onCommit = vi.fn();
  const ref = createRef<LiveEditorHandle>();
  const props = {
    value: "# Title\n\nFirst paragraph.\n",
    searchQuery: "",
    touch: false,
    noteCandidates: [
      { vault_id: "vault-1", title: "Home", slug: "home" },
      { vault_id: "vault-1", title: "Other", slug: "other" },
    ],
    formatNoteLink: (note: { title: string }) => `[[${note.title}]]`,
    onOpenNote: vi.fn(),
    resolveNote: async () => ({ label: "Home", missing: false }),
    resolveAssetSrc: (raw: string) => `/assets/${raw}`,
    onChange,
    onCommit,
    ...overrides,
  };
  const utils = render(<LiveEditor ref={ref} {...props} />);
  const content = screen.getByRole("textbox", { name: "Note body" });
  const view = EditorView.findFromDOM(content as HTMLElement);
  if (!view) {
    throw new Error("no editor view mounted");
  }
  return { ...utils, ref, view, content, onChange, onCommit, props };
}

describe("LiveEditor", () => {
  it("holds the body and reports every change, then commits on blur", () => {
    const { view, content, onChange, onCommit } = mount();
    expect(view.state.doc.toString()).toBe("# Title\n\nFirst paragraph.\n");

    act(() => {
      view.dispatch({
        changes: { from: view.state.doc.length, insert: "More." },
      });
    });
    expect(onChange).toHaveBeenCalledWith("# Title\n\nFirst paragraph.\nMore.");
    expect(onCommit).not.toHaveBeenCalled();

    fireEvent.blur(content);
    expect(onCommit).toHaveBeenCalledWith("# Title\n\nFirst paragraph.\nMore.");

    // Nothing changed since: leaving again commits nothing.
    fireEvent.blur(content);
    expect(onCommit).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["javascript:alert(1)", false],
    ["JaVaScRiPt:alert(1)", false],
    ["data:text/html,hello", false],
    ["vbscript:msgbox(1)", false],
    ["https://example.org/report", true],
    ["http://example.org/report", true],
    ["mailto:reader@example.org", true],
  ])("opens only allowed external link targets: %s", (url, allowed) => {
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    const { container } = mount({ value: `Intro\n\n[x](${url})\n` });
    const link = container.querySelector<HTMLElement>(".cm-atomic-link");
    expect(link).not.toBeNull();
    vi.spyOn(link!, "getClientRects").mockReturnValue([
      { right: 100, top: 0, bottom: 20 },
    ] as unknown as DOMRectList);
    link!.style.fontSize = "16px";
    fireEvent.click(link!, { clientX: 99, clientY: 10 });
    if (allowed)
      expect(open).toHaveBeenCalledWith(url, "_blank", "noopener,noreferrer");
    else expect(open).not.toHaveBeenCalled();
    open.mockRestore();
  });

  it("takes a new value from outside without reporting it as a change", () => {
    const { view, onChange, rerender, props } = mount();
    // An expression, not an attribute string: in JSX `"\n"` is two characters.
    rerender(<LiveEditor {...props} value={"Replaced from disk.\n"} />);
    expect(view.state.doc.toString()).toBe("Replaced from disk.\n");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("marks the search query and scrolls to a hit on request", () => {
    const onSearchHits = vi.fn();
    const { view, ref } = mount({
      value: "alpha beta\nalpha again\n",
      searchQuery: "alpha",
      onSearchHits,
    });
    expect(onSearchHits).toHaveBeenLastCalledWith(2);
    act(() => ref.current?.scrollToHit(1));
    // The caret comes along, but nothing is selected (#855).
    expect(view.state.selection.main.empty).toBe(true);
    expect(view.state.selection.main.from).toBe("alpha beta\n".length);
  });

  describe("stepping through the matches of a search (#855)", () => {
    const value = [
      "Intro.",
      "",
      "A [[Backup Runbook|quokka words]] link.",
      "",
      "A [[Quokka Target]] link.",
      "",
      "A [quokka page](Home.md) link.",
      "",
      "A [page](quokka.md) link.",
      "",
      "Some **bold quokka** text.",
      "",
    ].join("\n");

    /** Steps to a match the way the page does: marks it, then goes there. */
    function mountSearch() {
      const mounted = mount({ value, searchQuery: "quokka" });
      const step = (index: number) => {
        mounted.rerender(
          <LiveEditor
            ref={mounted.ref}
            {...mounted.props}
            currentHit={index}
          />,
        );
        act(() => mounted.ref.current?.scrollToHit(index));
      };
      const current = () =>
        Array.from(
          mounted.container.querySelectorAll(".search-hit.active-hit"),
          (hit) => hit.textContent,
        );
      return { ...mounted, step, current };
    }

    it("keeps every link drawn as a link and tells the current match apart", async () => {
      const { container, step, current, onChange, onCommit } = mountSearch();
      await act(async () => {});
      expect(current()).toEqual(["quokka"]);

      for (const index of [0, 1, 2, 3, 4]) {
        step(index);
        expect(
          container.querySelector(".cm-atomic-wiki-link-active"),
        ).toBeNull();
        expect(current().length).toBeGreaterThan(0);
        expect(
          container.querySelectorAll(".search-hit").length,
        ).toBeGreaterThan(current().length);
      }
      expect(onChange).not.toHaveBeenCalled();
      expect(onCommit).not.toHaveBeenCalled();
    });

    it("does not cut a link in two at the match", async () => {
      const { container } = mountSearch();
      await act(async () => {});
      const aliased = container.querySelectorAll(
        '[data-wiki-link-target="Backup Runbook"]',
      );
      expect(Array.from(aliased, (link) => link.textContent)).toEqual([
        "quokka words",
      ]);
      const markdown = Array.from(
        container.querySelectorAll(".cm-atomic-link"),
        (link) => link.textContent,
      ).filter((text) => /page/.test(text ?? ""));
      expect(markdown).toEqual(["quokka page", "page"]);
    });

    it("marks the whole link when the match is in a part it does not show", async () => {
      const { container, step, current } = mountSearch();
      await act(async () => {});
      step(1);
      // The drawn title is inside the mark, not beside it.
      expect(
        container.querySelector(".active-hit [data-wiki-link-target]")
          ?.textContent,
      ).toContain("Home");
      step(3);
      expect(current()[0]).toContain("page");
    });

    it.each([
      ["a two-word search for a title", "[[Backup Runbook]]", "backup runbook"],
      ["two matches in a hidden target", "[[a/quokka/quokka|x]]", "quokka"],
      ["two matches in an address", "[x](quokka/quokka.md)", "quokka"],
    ])(
      "shows the current colour on both steps of %s",
      async (_name, link, query) => {
        const text = `A ${link} here.`;
        const { container, rerender, props } = mount({
          value: text,
          searchQuery: query,
        });
        await act(async () => {});
        for (const index of [0, 1]) {
          rerender(<LiveEditor {...props} currentHit={index} />);
          const drawn = container.querySelector(
            "[data-wiki-link-target], .cm-atomic-link",
          );
          // The nearest mark around what is drawn is the one that shows.
          expect(drawn?.closest(".search-hit")).toHaveClass("active-hit");
        }
      },
    );

    it.each([
      ["a file with its own text", "[[quokka.pdf|Q3 report]]"],
      ["a note with an empty text", "[[Quokka|]]"],
    ])("marks the link to %s", async (_name, link) => {
      const { container } = mount({
        value: `A ${link} here.`,
        searchQuery: "quokka",
      });
      await act(async () => {});
      expect(
        container.querySelector(".active-hit [data-wiki-link-target]"),
      ).not.toBeNull();
    });

    it("keeps the mark while the caret is beside a link that stays drawn", async () => {
      const { container, view, content } = mount({
        value: "[[Quokka Target]] first.",
        searchQuery: "quokka",
      });
      await act(async () => {});
      act(() => view.focus());
      fireEvent.focus(content);
      // The library tells its extensions of a focus a moment later.
      await act(() => new Promise((resolve) => setTimeout(resolve, 30)));
      expect(view.state.field(focusField)).toBe(true);
      expect(
        container.querySelector(".active-hit [data-wiki-link-target]"),
      ).not.toBeNull();
    });

    it("draws a link again that the caret was left in", async () => {
      const { container, view, step } = mountSearch();
      await act(async () => {});
      act(() =>
        view.dispatch({ selection: { anchor: value.indexOf("words") } }),
      );
      expect(
        container.querySelector(".cm-atomic-wiki-link-active"),
      ).not.toBeNull();
      step(4);
      expect(container.querySelector(".cm-atomic-wiki-link-active")).toBeNull();
    });
  });

  describe("Enter and the list of suggestions (#855)", () => {
    const press = (content: HTMLElement) =>
      act(() => {
        fireEvent.keyDown(content, { key: "Enter", keyCode: 13 });
      });
    const type = (view: EditorView, text: string) =>
      act(() => {
        const at = view.state.selection.main.head;
        view.dispatch({
          changes: { from: at, insert: text },
          selection: { anchor: at + text.length },
          userEvent: "input.type",
        });
      });
    function mountAtEnd(value: string) {
      const mounted = mount({ value });
      act(() => {
        mounted.view.dispatch({ selection: { anchor: value.length } });
      });
      return mounted;
    }
    const listOpen = () =>
      waitFor(async () => {
        expect(
          document.querySelector(".cm-tooltip-autocomplete li"),
        ).not.toBeNull();
      });
    it.each([
      ["a paragraph", "word "],
      ["a bullet", "- item "],
      ["a numbered item", "1. item "],
      ["a task", "- [ ] item "],
      ["a quote", "> item "],
    ])("takes the suggestion in %s", async (_name, before) => {
      const { view, content } = mountAtEnd(before);
      type(view, "[[Hom");
      await listOpen();
      // One more letter with no pause before Enter.
      type(view, "e");
      press(content);
      expect(view.state.doc.toString()).toBe(`${before}[[Home]]`);
    });

    it("writes a link in place of an embed when no wikilink fits (#982)", async () => {
      const { view, content } = mount({
        value: "",
        formatNoteLink: () => "[C# tips](C%23%20tips.md)",
      });
      type(view, "![[Hom");
      await listOpen();
      press(content);
      expect(view.state.doc.toString()).toBe("[C# tips](C%23%20tips.md)");
    });

    it("takes a command of the slash menu", async () => {
      const { view, content } = mountAtEnd("- item\n");
      type(view, "/quo");
      await listOpen();
      press(content);
      expect(view.state.doc.toString()).toBe("- item\n> ");
    });

    it.each([
      ["leaves a paragraph", "word", "word\n"],
      ["continues a bullet", "- item", "- item\n- "],
      ["continues a numbered list", "1. item", "1. item\n2. "],
      ["continues a task list", "- [ ] item", "- [ ] item\n- [ ] "],
      ["ends a list on an empty bullet", "- item\n- ", "- item\n"],
    ])("%s with no list of suggestions open", (_name, before, after) => {
      const { view, content } = mountAtEnd(before);
      press(content);
      expect(view.state.doc.toString()).toBe(after);
    });
  });

  it("raises the floating toolbar over a one-line selection on desktop", () => {
    const { view } = mount();
    expect(document.querySelector(".live-editor-toolbar")).toBeNull();
    act(() => {
      view.dispatch({ selection: { anchor: 2, head: 7 } });
    });
    expect(document.querySelector(".live-editor-toolbar")).not.toBeNull();
    expect(
      screen.getByRole("button", { name: "Bold (Ctrl+B)" }),
    ).toBeInTheDocument();
    // Across lines it is a cut or a move, not a format.
    act(() => {
      view.dispatch({ selection: { anchor: 2, head: 12 } });
    });
    expect(document.querySelector(".live-editor-toolbar")).toBeNull();
  });

  it("shows the keyboard bar on touch while focused, and no floating toolbar", () => {
    const { view, content } = mount({ touch: true });
    act(() => {
      view.dispatch({ selection: { anchor: 2, head: 7 } });
    });
    expect(document.querySelector(".live-editor-toolbar")).toBeNull();
    expect(screen.queryByRole("toolbar", { name: "Formatting" })).toBeNull();
    fireEvent.focus(content);
    expect(
      screen.getByRole("toolbar", { name: "Formatting" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Bold" })).toBeInTheDocument();
    fireEvent.blur(content);
    expect(screen.queryByRole("toolbar", { name: "Formatting" })).toBeNull();
  });

  it("inserts an uploaded attachment on its own line after the caret's", async () => {
    const onUploadAttachment = vi
      .fn()
      .mockResolvedValue({ path: "Media/a.png", embed: "![[Media/a.png]]" });
    const { view, content, onChange } = mount({ onUploadAttachment });
    const file = new File(["png"], "a.png", { type: "image/png" });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { files: [file], items: [] } });
      await Promise.resolve();
    });
    expect(onUploadAttachment).toHaveBeenCalledWith(file);
    // The caret sits on the title line, so the embed goes on the line after it.
    expect(view.state.doc.toString()).toBe(
      "# Title\n![[Media/a.png]]\n\nFirst paragraph.\n",
    );
    expect(onChange).toHaveBeenLastCalledWith(
      "# Title\n![[Media/a.png]]\n\nFirst paragraph.\n",
    );
  });

  it("refuses a file that is not an attachment, with the reason", async () => {
    const onUploadAttachment = vi.fn();
    const onUploadNotice = vi.fn();
    const { content } = mount({ onUploadAttachment, onUploadNotice });
    const file = new File(["x"], "script.exe", {
      type: "application/x-msdownload",
    });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { files: [file], items: [] } });
    });
    expect(onUploadAttachment).not.toHaveBeenCalled();
    expect(onUploadNotice).toHaveBeenCalledTimes(1);
  });

  it("uploads a file over the default limit when the configured limit allows it (#558)", async () => {
    mockedMaxBytes.mockResolvedValue(20 * MB);
    const onUploadAttachment = vi
      .fn()
      .mockResolvedValue({ path: "big.pdf", embed: "![[big.pdf]]" });
    const onUploadNotice = vi.fn();
    const { content } = mount({ onUploadAttachment, onUploadNotice });
    const file = pdfOfSize("big.pdf", 15 * MB);
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { files: [file], items: [] } });
    });
    expect(onUploadAttachment).toHaveBeenCalledWith(file);
    expect(onUploadNotice).not.toHaveBeenCalled();
  });

  it("refuses a file over the configured limit before uploading, quoting that limit (#558)", async () => {
    mockedMaxBytes.mockResolvedValue(20 * MB);
    const onUploadAttachment = vi.fn();
    const onUploadNotice = vi.fn();
    const { content } = mount({ onUploadAttachment, onUploadNotice });
    await act(async () => {
      fireEvent.paste(content, {
        clipboardData: { files: [pdfOfSize("huge.pdf", 25 * MB)], items: [] },
      });
    });
    expect(onUploadAttachment).not.toHaveBeenCalled();
    expect(onUploadNotice).toHaveBeenCalledWith(
      "That file is 25 MB. The limit is 20 MB.",
    );
  });

  it("sends an oversized file and hands on the server's refusal when the limit is unknown (#558)", async () => {
    mockedMaxBytes.mockResolvedValue(null);
    const refusal = new Error("The file is larger than the upload limit.");
    const onUploadAttachment = vi.fn().mockRejectedValue(refusal);
    const onUploadError = vi.fn();
    const { content } = mount({ onUploadAttachment, onUploadError });
    const file = pdfOfSize("huge.pdf", 25 * MB);
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { files: [file], items: [] } });
    });
    expect(onUploadAttachment).toHaveBeenCalledWith(file);
    expect(onUploadError).toHaveBeenCalledWith(refusal);
  });
});
