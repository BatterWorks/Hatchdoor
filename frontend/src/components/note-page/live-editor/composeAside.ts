// Text from an input method (a dead key, an accent menu, Chinese or Japanese)
// at selections the browser cannot compose in (#996): several of them, or one
// where a table is drawn in place of its text.
//
// The browser changes the page itself while a text is being composed, at the
// caret, and stops composing when the editor draws that part again. So at such
// selections it composes aside, in an element of its own that the editor does
// not read, laid over the main selection. The composed text goes into the note
// once it is finished, in one change, and a cancelled one leaves the note as
// it was. `compositionstart` cannot be cancelled, but the browser asks where
// the caret is only after it.
//
// Chrome on Android composes in an `EditContext` instead, which holds the
// note's own text. There the main selection takes the text as it is composed
// and the others once it is finished: a change to them meanwhile would break
// off the composing.

import {
  EditorSelection,
  Prec,
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
  type SelectionRange,
  type TransactionSpec,
} from "@codemirror/state";
import {
  Decoration,
  EditorView,
  keymap,
  ViewPlugin,
  WidgetType,
  type ViewUpdate,
} from "@codemirror/view";

import { CELL_SOURCE } from "./tableCells";
import { drawnRectOf } from "./tableSearchHits";

type Options = {
  /** Whether the browser cannot compose at the selection. */
  needed: (state: EditorState) => boolean;
  /** Puts the composed text in the place of each range of `selection`. The
   * caret goes after it, unless it `hasLeft`: by default, when the editor's
   * selection is another one. */
  write: (
    view: EditorView,
    texts: string[],
    spec: TransactionSpec,
    selection: EditorSelection,
    hasLeft?: boolean,
  ) => void;
};

/** Undo joins every change by the second name to the one before it, whatever
 * that was, so the first change of a text goes by the first. */
const FIRST = "input.type.compose.start";
const NEXT = "input.type.compose";

const PLACE = "live-editor-composing";
/** Chrome composes beside an element with no text in it. */
const FILLER = "\u200b";

class PlaceWidget extends WidgetType {
  eq() {
    return true;
  }
  toDOM() {
    const place = document.createElement("div");
    place.className = PLACE;
    place.appendChild(document.createElement("span")).textContent = FILLER;
    return place;
  }
}

type Aside = {
  /** The selections a text is being composed for. */
  selection: EditorSelection;
  /** The end of the line, or of the drawn table, that the main one is in. */
  at: number;
};

const setAside = StateEffect.define<Aside | null>();

const aside = StateField.define<Aside | null>({
  create: () => null,
  update: (value, tr) => {
    for (const effect of tr.effects) {
      if (effect.is(setAside)) {
        return effect.value;
      }
    }
    return value && tr.docChanged
      ? {
          selection: value.selection.map(tr.changes),
          at: tr.changes.mapPos(value.at, 1),
        }
      : value;
  },
  provide: (field) =>
    EditorView.decorations.compute([field], (state) => {
      const at = state.field(field)?.at;
      return at === undefined
        ? Decoration.none
        : Decoration.set(
            Decoration.widget({
              widget: new PlaceWidget(),
              block: true,
              side: 1,
            }).range(at),
          );
    }),
});

type Observer = {
  start(): void;
  stop(): void;
  clear(): void;
  readSelectionRange(): boolean;
};

/** What the editor reads the page with, which CodeMirror does not document. */
const observerOf = (view: EditorView) =>
  (view as unknown as { observer: Observer }).observer;

/** Has the editor read nothing, or it would take the caret for one in the note
 * and put it back among the note's text, at each key. */
function stopReading(view: EditorView) {
  const observer = observerOf(view);
  observer.stop();
  observer.readSelectionRange = () => false;
}

function readAgain(view: EditorView) {
  const observer = observerOf(view);
  // Uncovers the class's own.
  delete (observer as Partial<Observer>).readSelectionRange;
  observer.start();
  // Where the caret is now, but not as something the reader did.
  observer.readSelectionRange();
  observer.clear();
}

/** Has the browser compose aside, over the main selection. */
function goAside(view: EditorView) {
  const { selection } = view.state;
  const { main } = selection;
  view.dispatch({
    effects: setAside.of({ selection, at: view.lineBlockAt(main.to).to }),
    // Out of sight, it is not in the page.
    scrollIntoView: true,
  });
  const place = view.contentDOM.querySelector<HTMLElement>(`.${PLACE}`);
  const text = place?.querySelector("span");
  if (!place || !text) {
    view.dispatch({ effects: setAside.of(null) });
    return;
  }
  const inTable = drawnRectOf(view, main);
  const rect = inTable ?? view.coordsAtPos(main.from);
  if (rect) {
    const from = place.getBoundingClientRect();
    text.style.left = `${rect.left - from.left}px`;
    text.style.top = `${rect.top - from.top}px`;
  }
  const cell =
    inTable && view.contentDOM.querySelector<HTMLElement>(`td ${CELL_SOURCE}`);
  if (inTable && cell) {
    const { fontFamily, fontSize, lineHeight } = getComputedStyle(cell);
    Object.assign(text.style, { fontFamily, fontSize, lineHeight });
    text.style.minWidth = `${inTable.width}px`;
  }
  stopReading(view);
  // The editor marks every widget as one that is not typed in.
  place.contentEditable = "inherit";
  window.getSelection()?.collapse(text.firstChild, 1);
}

const contextOf = (view: EditorView) =>
  (view.contentDOM as { editContext?: EventTarget }).editContext;

/** What stands in the place where the browser composes. */
const composedAside = (view: EditorView) =>
  view.contentDOM
    .querySelector(`.${PLACE}`)
    ?.textContent?.replaceAll(FILLER, "") ?? "";

const HEARD_FIRST = ["compositionstart", "compositionupdate", "keydown"];

/** Composing in the page, which is every browser but Chrome on Android. */
const inPage = ({ needed, write }: Options): Extension => {
  const plugin = ViewPlugin.fromClass(
    class {
      readonly view: EditorView;
      /** The composed text, once it is finished. */
      text: string | null = null;
      timer = 0;

      constructor(view: EditorView) {
        this.view = view;
        for (const type of HEARD_FIRST) {
          view.dom.addEventListener(type, this.hear, true);
        }
      }

      /** Before the editor does. It would delete selections of several lines
       * as a text begins, and it only leaves the keys to the input method when
       * it reads what is composed: a Backspace would delete every match. */
      hear = (event: Event) => {
        // A cell with the caret in it takes its own text.
        if (event.target !== this.view.contentDOM) {
          return;
        }
        if (event.type === "compositionstart") {
          this.start();
        } else if (event instanceof KeyboardEvent) {
          // 229 is a key the input method took.
          this.finish(!event.isComposing && event.keyCode !== 229);
        }
        if (this.isAside) {
          event.stopPropagation();
        }
      };

      get isAside() {
        return this.view.state.field(aside) !== null;
      }

      start() {
        this.finish();
        if (!contextOf(this.view) && needed(this.view.state)) {
          goAside(this.view);
        }
      }

      end(text: string) {
        if (this.isAside) {
          this.text = text;
          // The browser goes on to place the caret after what it composed.
          this.timer = window.setTimeout(() => this.finish());
        }
      }

      /** Write the text, before anything else that is typed. The browser may
       * not have said that it is finished, when `isOver` says it is. */
      finish(isOver = false) {
        const { view } = this;
        // What changed the note meanwhile moved the selections.
        const selection = view.state.field(aside)?.selection;
        const text = this.text ?? (isOver ? composedAside(view) : null);
        if (!selection || text === null) {
          return;
        }
        this.text = null;
        window.clearTimeout(this.timer);
        readAgain(view);
        const effects = setAside.of(null);
        if (text) {
          write(view, [text], { userEvent: FIRST, effects }, selection);
        } else {
          view.dispatch({ effects });
        }
      }

      destroy() {
        window.clearTimeout(this.timer);
        for (const type of HEARD_FIRST) {
          this.view.dom.removeEventListener(type, this.hear, true);
        }
      }
    },
    {
      eventObservers: {
        beforeinput(event) {
          const { inputType, isComposing } = event;
          const isOver = !isComposing && !/Composition/.test(inputType);
          if (
            isOver &&
            this.isAside &&
            this.text === null &&
            event.getTargetRanges().some((range) => !range.collapsed)
          ) {
            // Safari can end a dead key so: the letter comes as if typed, in
            // the place of the accent.
            this.text = "";
          }
          this.finish(isOver);
        },
        compositionend({ data }) {
          this.end(data);
        },
        // Leaving saves the note.
        blur() {
          this.finish(true);
        },
      },
    },
  );
  return [aside, plugin];
};

/** The text being composed at the main selection. */
type Composed = {
  from: number;
  to: number;
  /** What stood there, and the selection of it. */
  replaced: string;
  selected: SelectionRange;
  others: SelectionRange[];
  hasChanged: boolean;
};

/** Composing in an `EditContext`. */
const inEditContext = ({ needed, write }: Options): Extension => {
  const plugin = ViewPlugin.fromClass(
    class {
      readonly view: EditorView;
      context: EventTarget | undefined;
      composed: Composed | null = null;

      constructor(view: EditorView) {
        this.view = view;
        // The editor makes it after its plugins.
        queueMicrotask(() => {
          this.context = contextOf(view);
          this.context?.addEventListener("compositionstart", this.onStart);
          this.context?.addEventListener("compositionend", this.onEnd);
        });
      }

      onStart = () => {
        // The browser does not always say that the one before is over.
        this.onEnd();
        const { state } = this.view;
        if (needed(state)) {
          const { main } = state.selection;
          this.composed = {
            from: main.from,
            to: main.to,
            replaced: state.sliceDoc(main.from, main.to),
            selected: main,
            others: state.selection.ranges.filter((range) => range !== main),
            hasChanged: false,
          };
        }
      };

      /** Put a text at the main selection, and let the others be. */
      compose = (from: number, to: number, insert: string): boolean => {
        const { composed, view } = this;
        if (!composed || from < composed.from || to > composed.to) {
          return false;
        }
        const { state } = view;
        const changes = state.changes({ from, to, insert });
        const userEvent = composed.hasChanged ? NEXT : FIRST;
        composed.to += insert.length - (to - from);
        composed.hasChanged = true;
        view.dispatch({
          changes,
          selection: state.selection
            .map(changes)
            .replaceRange(EditorSelection.cursor(from + insert.length)),
          userEvent,
          scrollIntoView: true,
        });
        return true;
      };

      onEnd = () => {
        const { composed, view } = this;
        this.composed = null;
        if (!composed?.hasChanged) {
          return;
        }
        const { from, to, replaced, selected, others } = composed;
        const { selection } = view.state;
        const hasLeft = selection.main.head !== to;
        /** The main selection and, though the caret may have left them, the
         * others. */
        const all = (main: SelectionRange, rest = others) =>
          EditorSelection.create([main, ...rest], 0);
        if (from < to) {
          write(
            view,
            [view.state.sliceDoc(from, to)],
            { userEvent: NEXT },
            all(EditorSelection.range(from, to)),
            hasLeft,
          );
        } else if (replaced) {
          // Cancelled.
          const changes = view.state.changes({ from, insert: replaced });
          const main = EditorSelection.range(
            from + selected.anchor - selected.from,
            from + selected.head - selected.from,
          );
          view.dispatch({
            changes,
            selection: hasLeft
              ? selection.map(changes)
              : all(
                  main,
                  others.map((range) => range.map(changes)),
                ),
            userEvent: NEXT,
          });
        }
      };

      update({ docChanged, transactions, changes }: ViewUpdate) {
        const { composed } = this;
        if (!composed || !docChanged) {
          return;
        }
        composed.others = composed.others.map((range) => range.map(changes));
        if (!transactions.some((tr) => tr.isUserEvent(NEXT))) {
          composed.from = changes.mapPos(composed.from, -1);
          composed.to = changes.mapPos(composed.to, 1);
        }
      }

      destroy() {
        this.context?.removeEventListener("compositionstart", this.onStart);
        this.context?.removeEventListener("compositionend", this.onEnd);
      }
    },
    {
      eventObservers: {
        // Leaving saves the note, and the browser may say nothing.
        blur() {
          this.onEnd();
        },
      },
    },
  );
  return [
    plugin,
    // The editor takes a last composed letter that goes for a Backspace, which
    // would delete the other selections too.
    Prec.highest(
      keymap.of([
        {
          key: "Backspace",
          run: (view) => {
            const { head } = view.state.selection.main;
            const { composed, compose } = view.plugin(plugin) ?? {};
            return !!composed?.hasChanged && !!compose?.(head - 1, head, "");
          },
        },
      ]),
    ),
    EditorView.inputHandler.of(
      (view, from, to, text) =>
        view.plugin(plugin)?.compose(from, to, text) ?? false,
    ),
  ];
};

export const composeAside = (options: Options): Extension => [
  inPage(options),
  inEditContext(options),
];
