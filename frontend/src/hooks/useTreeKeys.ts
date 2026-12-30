import {
  useCallback,
  useLayoutEffect,
  useRef,
  type FocusEvent,
  type KeyboardEvent,
} from "react";

import type { TreeMemory } from "./useTreeMemory";
import { openNoteRow, scrollRowIntoView, TREE_ROW } from "../lib/treeRows";

function rowOf(target: EventTarget | null): HTMLElement | null {
  return target instanceof Element
    ? target.closest<HTMLElement>(TREE_ROW)
    : null;
}

/** Puts a row, and the button a folder row carries, in or out of the Tab
 * order. */
function setTabbable(row: HTMLElement | null, tabbable: boolean) {
  if (!row) {
    return;
  }
  for (const element of [row, row.querySelector("button")]) {
    if (element) {
      element.tabIndex = tabbable ? 0 : -1;
    }
  }
}

/**
 * The keyboard of the sidebar's folder tree (#847). Spread the result on the
 * `role="tree"` element.
 *
 * Every row renders with `tabIndex={-1}`, and this hook gives one of them the
 * Tab stop straight on the element instead of through a prop. A key press then
 * renders nothing, so moving stays instant however many rows are open.
 *
 * `label` is the tree's name, which `lastRowsRef` keeps the last row used
 * under.
 */
export function useTreeKeys(
  label: string,
  lastRowsRef: TreeMemory["lastRowsRef"],
) {
  const ref = useRef<HTMLUListElement | null>(null);
  const tabStopRef = useRef<HTMLElement | null>(null);

  // The row in use while focus is in the tree; otherwise where Tab should
  // enter it: the open note, else the last row used, else the first.
  const placeTabStop = useCallback(() => {
    const tree = ref.current;
    if (!tree) {
      return;
    }
    const next =
      (tree.contains(document.activeElement)
        ? rowOf(document.activeElement)
        : null) ??
      openNoteRow(tree) ??
      [...tree.querySelectorAll<HTMLElement>(TREE_ROW)].find(
        (row) => row.dataset.rowKey === lastRowsRef.current.get(label),
      ) ??
      tree.querySelector<HTMLElement>(TREE_ROW);
    if (next !== tabStopRef.current) {
      setTabbable(tabStopRef.current, false);
    }
    setTabbable(next, true);
    tabStopRef.current = next;
  }, [label, lastRowsRef]);

  // After every render: rows come and go with folders, trees and the open
  // note, and any of them can take the Tab stop away or claim it.
  useLayoutEffect(placeTabStop);

  const onFocus = (event: FocusEvent) => {
    const key = rowOf(event.target)?.dataset.rowKey;
    if (key) {
      lastRowsRef.current.set(label, key);
    }
    placeTabStop();
  };

  const onBlur = (event: FocusEvent) => {
    if (!ref.current?.contains(event.relatedTarget)) {
      placeTabStop();
    }
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const row = rowOf(event.target);
    // With a modifier the key is the browser's: Alt+Left is Back.
    if (
      !row ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      event.shiftKey
    ) {
      return;
    }
    const expanded = row.getAttribute("aria-expanded");
    const goTo = (next: Element | null | undefined) => {
      event.preventDefault();
      if (next instanceof HTMLElement) {
        next.focus({ preventScroll: true });
        scrollRowIntoView(next, "nearest");
      }
    };
    const toggle = () => {
      event.preventDefault();
      row.click();
    };
    const rows = () => [
      ...(ref.current?.querySelectorAll<HTMLElement>(TREE_ROW) ?? []),
    ];

    switch (event.key) {
      case "ArrowDown": {
        const all = rows();
        goTo(all[all.indexOf(row) + 1]);
        break;
      }
      case "ArrowUp": {
        const all = rows();
        goTo(all[all.indexOf(row) - 1]);
        break;
      }
      case "Home":
        goTo(rows()[0]);
        break;
      case "End":
        goTo(rows().at(-1));
        break;
      case "ArrowRight":
        if (expanded === "false") {
          toggle();
        } else {
          // A folder's rows follow it; a note or a file has none.
          goTo(row.nextElementSibling?.querySelector(TREE_ROW));
        }
        break;
      case "ArrowLeft":
        if (expanded === "true") {
          toggle();
        } else {
          goTo(row.closest('[role="group"]')?.previousElementSibling);
        }
        break;
      case "Enter":
      case " ":
        // A note and a file are links, and the folder's own button is a
        // button: the browser already does what the key means there.
        if (expanded !== null && event.target === row) {
          toggle();
        }
        break;
    }
  };

  return { ref, onFocus, onBlur, onKeyDown };
}
