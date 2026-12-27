import {
  useCallback,
  useRef,
  useLayoutEffect,
  useState,
  type RefObject,
} from "react";
import type { NoteHeading } from "../../lib/noteHeadings";

export function scrollElementIntoView(
  element: Element | null,
  options: ScrollIntoViewOptions,
): void {
  if (!element) {
    return;
  }
  const maybeScrollable = element as Element & {
    scrollIntoView?: (opts?: ScrollIntoViewOptions) => void;
  };
  if (typeof maybeScrollable.scrollIntoView === "function") {
    maybeScrollable.scrollIntoView(options);
  }
}

export function jumpToHeading(id: string): void {
  const heading = document.getElementById(id);
  // A reader who asked the system for less motion gets the jump at once: a
  // long note took up to two seconds of gliding (#844).
  const still =
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  scrollElementIntoView(heading, {
    behavior: still ? "auto" : "smooth",
    block: "start",
    inline: "nearest",
  });
}

// The editor keeps only the visible lines mounted. Ask it for the source
// line at the reading edge instead of looking for rendered heading nodes.
export function useCurrentHeading(
  headings: NoteHeading[],
  readingBody: HTMLElement | null,
  editor: RefObject<{ topLine: (edge?: "exact") => number | null } | null>,
  editing: boolean,
  noteKey: string,
) {
  const jumpedLine = useRef<number | undefined>(undefined);
  const requestMeasure = useRef<(() => void) | null>(null);
  const markJump = useCallback((line?: number) => {
    jumpedLine.current = line;
    // A heading already at its landing position triggers no scroll event.
    requestMeasure.current?.();
  }, []);
  const [current, setCurrent] = useState<number>();
  useLayoutEffect(() => {
    jumpedLine.current = undefined;
  }, [noteKey, editing, jumpedLine]);
  useLayoutEffect(() => {
    const pane = document.querySelector<HTMLElement>(".note-pane");
    if (!pane || !headings.length || (!readingBody && !editing)) {
      setCurrent(undefined);
      return;
    }
    let landed: number | undefined;
    function measure() {
      if (!pane) return;
      const remaining = pane.scrollHeight - pane.clientHeight;
      if (
        remaining > 0 &&
        pane.scrollTop >= remaining - 1 &&
        pane.scrollTop > 0
      ) {
        setCurrent(headings.at(-1)?.sourceLine);
        return;
      }
      // Only a deliberate jump leaves a margin above its heading. Counting
      // that margin on ordinary scroll would mark the next section early.
      const target = jumpedLine.current;
      let line: number | undefined;
      if (editing) {
        const edge = editor.current?.topLine("exact") ?? 0;
        line = headings.findLast((h) => h.sourceLine <= edge)?.sourceLine;
        if (
          target &&
          target > edge &&
          target <= (editor.current?.topLine() ?? 0)
        )
          line = target;
      } else if (readingBody) {
        const top = pane.getBoundingClientRect().top;
        const elements = readingBody.querySelectorAll<HTMLElement>(
          "[data-outline-line]",
        );
        for (let i = elements.length - 1; i >= 0; i--) {
          const el = elements[i];
          const sourceLine = Number(el.dataset.outlineLine);
          const margin =
            target === sourceLine
              ? parseFloat(getComputedStyle(el).scrollMarginTop) || 0
              : 0;
          if (el.getBoundingClientRect().top <= top + margin + 1) {
            line = sourceLine;
            break;
          }
        }
      }
      if (target && line === target) landed = target;
      else if (landed && landed === target) {
        jumpedLine.current = undefined;
        landed = undefined;
      }
      setCurrent(line);
    }
    let frame = 0;
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    };
    requestMeasure.current = schedule;
    measure();
    pane.addEventListener("scroll", schedule);
    window.addEventListener("resize", schedule);
    const list = pane.querySelector<HTMLElement>(".note-toc-desktop");
    // The sticky inset starts inside the padded pane. A viewport-sized
    // outline can otherwise hide its last rows below the pane's bottom.
    const fitList = () => {
      if (!list || !list.clientHeight) return;
      const padding = parseFloat(getComputedStyle(pane).paddingTop) || 0;
      const inset = parseFloat(getComputedStyle(list).top) || 0;
      const height = `${Math.max(0, pane.clientHeight - padding - inset - 2)}px`;
      if (list.style.maxHeight === height) return;
      list.style.maxHeight = height;
      revealHeadingRow(list.querySelector('[aria-current="location"]'));
    };
    fitList();
    const observer =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver((entries) => {
            if (entries.some((entry) => entry.target === pane)) fitList();
            schedule();
          });
    observer?.observe(pane);
    const article = pane.querySelector("article");
    if (article) observer?.observe(article);
    return () => {
      requestMeasure.current = null;
      cancelAnimationFrame(frame);
      pane.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      observer?.disconnect();
    };
  }, [headings, readingBody, editor, editing, noteKey, jumpedLine]);
  return { currentHeading: current, markJump };
}

// scrollIntoView would also scroll the note behind the outline.
export function revealHeadingRow(row: HTMLButtonElement | null) {
  const list = row?.closest<HTMLElement>(".note-toc-desktop, .toc-sheet");
  if (!row || !list) return;
  const bounds = list.getBoundingClientRect();
  const item = row.getBoundingClientRect();
  if (item.top < bounds.top) list.scrollTop += item.top - bounds.top;
  else if (item.bottom > bounds.bottom)
    list.scrollTop += item.bottom - bounds.bottom;
}
