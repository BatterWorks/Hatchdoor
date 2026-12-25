// Draws `[[Note]]` and `[[Note|text]]` in the text of the editor and opens them
// (#1004).
//
// The editor's library does this too, but it looks for the links itself: it
// reads code one line at a time, so it drew a link in code that began a line
// earlier, and of `[[a and [[Note]]` it made one link. Here the links are those
// Reading has. The names of the classes are the library's, whose style sheet
// draws them.

import type { EditorState, Extension, Range } from "@codemirror/state";
import { Prec, StateEffect, StateField } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  keymap,
  ViewPlugin,
  WidgetType,
  type DecorationSet,
  type ViewUpdate,
} from "@codemirror/view";

import { parseWikilinkTarget, WIKILINK_OPEN } from "../../../lib/markdown";
import { inCodeOrHtml, treeGrew, treeSoFar } from "./focusState";

/** What a target names: the text its link shows, and whether it is there. */
export type ResolvedNote = { label: string; missing: boolean } | null;

type Wikilink = {
  from: number;
  to: number;
  target: string;
  /** Where the text of its own stands, for a link that has one. */
  text: { from: number; to: number } | null;
};

const WIKILINK = new RegExp(`${WIKILINK_OPEN}([^\\]]+)\\]\\]`, "g");

/** The wikilinks and embeds of a note, as Reading has them: none in code
 * or HTML. */
export function wikilinksIn(state: EditorState): Wikilink[] {
  const written = state.doc.toString();
  if (!written.includes("[[")) {
    return [];
  }
  const tree = treeSoFar(state);
  const found: Wikilink[] = [];
  for (const { 0: whole, 1: body, index: from } of written.matchAll(WIKILINK)) {
    const { target } = parseWikilinkTarget(body);
    if (!target || inCodeOrHtml(tree.resolveInner(from, 1))) {
      continue;
    }
    const bar = body.indexOf("|");
    const label = body.slice(bar + 1);
    const at = from + 2 + bar + 1 + label.length - label.trimStart().length;
    found.push({
      from,
      to: from + whole.length,
      target,
      text:
        bar >= 0 && label.trim()
          ? { from: at, to: at + label.trim().length }
          : null,
    });
  }
  return found;
}

const LINK_CLASS = "cm-atomic-wiki-link";
const LINK_SELECTOR = "[data-wiki-link-target]";
const AS_WRITTEN = Decoration.mark({ class: `${LINK_CLASS}-active` });
const HIDDEN = Decoration.mark({ class: `${LINK_CLASS}-hidden-syntax` });

/** The title of the note a `[[Note]]` leads to, in the link's place. */
class TitleWidget extends WidgetType {
  readonly target: string;
  readonly title: string;
  readonly status: string;

  constructor(target: string, title: string, status: string) {
    super();
    this.target = target;
    this.title = title;
    this.status = status;
  }

  eq(other: TitleWidget) {
    return (
      this.target === other.target &&
      this.title === other.title &&
      this.status === other.status
    );
  }

  toDOM() {
    const span = document.createElement("span");
    span.className = `${LINK_CLASS} ${LINK_CLASS}-${this.status}`;
    span.dataset.wikiLinkTarget = this.target;
    span.textContent = this.title;
    return span;
  }

  ignoreEvent() {
    return false;
  }
}

const noteResolved = StateEffect.define<{
  target: string;
  note: ResolvedNote;
}>();

/** Whether the caret is in the link, or a selection reaches into it. */
const isEdited = (state: EditorState, { from, to }: Wikilink) =>
  state.selection.ranges.some((range) => range.from < to && range.to > from);

type Drawn = {
  links: Wikilink[];
  resolved: ReadonlyMap<string, ResolvedNote>;
  decorations: DecorationSet;
};

export function noteWikilinks(options: {
  /** Whether a target names a note. A file is drawn by its own widget. */
  isNote: (target: string) => boolean;
  resolve: (target: string) => Promise<ResolvedNote>;
  onOpen: (target: string) => void;
}): Extension {
  const draw = (
    state: EditorState,
    links: Wikilink[],
    resolved: Drawn["resolved"],
  ): Drawn => {
    const marks: Range<Decoration>[] = [];
    for (const link of links) {
      const { from, to, target, text } = link;
      if (isEdited(state, link)) {
        marks.push(AS_WRITTEN.range(from, to));
      } else if (text) {
        marks.push(
          HIDDEN.range(from, text.from),
          Decoration.mark({
            class: `${LINK_CLASS} ${LINK_CLASS}-resolved`,
            attributes: { "data-wiki-link-target": target },
          }).range(text.from, text.to),
          HIDDEN.range(text.to, to),
        );
      } else if (options.isNote(target)) {
        const note = resolved.get(target);
        const title =
          note === undefined
            ? "Wiki link"
            : note?.label.trim() || "Missing link";
        const status =
          note === undefined
            ? "loading"
            : note && !note.missing
              ? "resolved"
              : "missing";
        marks.push(
          HIDDEN.range(from, to),
          Decoration.widget({
            widget: new TitleWidget(target, title, status),
            side: -1,
          }).range(to),
        );
      }
    }
    return { links, resolved, decorations: Decoration.set(marks, true) };
  };

  const field = StateField.define<Drawn>({
    create: (state) => draw(state, wikilinksIn(state), new Map()),
    update: (value, tr) => {
      const answers = tr.effects.filter((effect) => effect.is(noteResolved));
      const refind = tr.docChanged || treeGrew(tr);
      if (!refind && !tr.selection && answers.length === 0) {
        return value;
      }
      const resolved =
        answers.length === 0
          ? value.resolved
          : new Map([
              ...value.resolved,
              ...answers.map(
                ({ value: { target, note } }) => [target, note] as const,
              ),
            ]);
      return draw(
        tr.state,
        refind ? wikilinksIn(tr.state) : value.links,
        resolved,
      );
    },
    provide: (self) =>
      EditorView.decorations.from(self, ({ decorations }) => decorations),
  });

  /** Asks for the notes of the links in view, each one once. */
  const resolver = ViewPlugin.fromClass(
    class {
      readonly view: EditorView;
      readonly asked = new Set<string>();
      destroyed = false;

      constructor(view: EditorView) {
        this.view = view;
        this.resolveVisible();
      }

      update(update: ViewUpdate) {
        if (
          update.docChanged ||
          update.viewportChanged ||
          update.selectionSet ||
          update.transactions.some(treeGrew)
        ) {
          this.resolveVisible();
        }
      }

      resolveVisible() {
        const { state, visibleRanges } = this.view;
        for (const link of state.field(field).links) {
          if (
            !link.text &&
            !this.asked.has(link.target) &&
            visibleRanges.some(
              ({ from, to }) => link.from <= to && link.to >= from,
            ) &&
            options.isNote(link.target) &&
            !isEdited(state, link)
          ) {
            this.asked.add(link.target);
            void this.resolve(link.target);
          }
        }
      }

      async resolve(target: string) {
        const note = await options.resolve(target).catch(() => null);
        if (!this.destroyed) {
          this.view.dispatch({ effects: noteResolved.of({ target, note }) });
        }
      }

      destroy() {
        this.destroyed = true;
      }
    },
  );

  const linkOf = (event: MouseEvent): HTMLElement | null =>
    event.button === 0 &&
    !event.shiftKey &&
    !event.altKey &&
    event.target instanceof Element
      ? event.target.closest<HTMLElement>(LINK_SELECTOR)
      : null;

  /** Pressing a link opens it. The caret stays where it is, or the link would
   * show as written before the click comes. */
  const pressGuard = ViewPlugin.fromClass(
    class {
      readonly view: EditorView;

      constructor(view: EditorView) {
        this.view = view;
        view.dom.addEventListener("pointerdown", this.onPointerDown, true);
      }

      onPointerDown = (event: PointerEvent) => {
        const link = linkOf(event);
        if (link && this.view.contentDOM.contains(link)) {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
      };

      destroy() {
        this.view.dom.removeEventListener(
          "pointerdown",
          this.onPointerDown,
          true,
        );
      }
    },
  );

  /** Backspace right behind a title goes into the link instead of taking out
   * a bracket nobody sees. */
  const revealBefore = (view: EditorView): boolean => {
    const { main } = view.state.selection;
    const link = view.state
      .field(field)
      .links.find(({ to, text }) => to === main.head && !text);
    if (!main.empty || !link) {
      return false;
    }
    view.dispatch({
      selection: { anchor: link.to - 2 },
      scrollIntoView: true,
    });
    return true;
  };

  return [
    field,
    resolver,
    pressGuard,
    Prec.highest(keymap.of([{ key: "Backspace", run: revealBefore }])),
    EditorView.domEventHandlers({
      click: (event) => {
        const target = linkOf(event)?.dataset.wikiLinkTarget;
        if (!target) {
          return false;
        }
        event.preventDefault();
        event.stopPropagation();
        options.onOpen(target);
        return true;
      },
    }),
  ];
}
