/** Every row of the sidebar's folder tree, folders, notes and files alike. A
 * closed folder renders none of its own, so document order is the order the
 * reader sees. */
export const TREE_ROW = '[role="treeitem"]';

/** The open note's row, when its Vault and folders are open to show it. */
export function openNoteRow(container: Element): HTMLElement | null {
  return container.querySelector<HTMLElement>(
    `${TREE_ROW}[aria-current="page"]`,
  );
}

/**
 * Scrolls the sidebar so `row` is in view, and only when it is not already.
 * `nearest` moves as little as it can, for stepping through rows; `middle`
 * leaves rows above and below, for a jump to a place the reader was not
 * looking at.
 *
 * The scroll position is set by hand because `scrollIntoView` scrolls every
 * ancestor it can. On a phone the closed drawer sits off the screen, and the
 * page itself would move sideways to reach it.
 */
export function scrollRowIntoView(row: Element, place: "nearest" | "middle") {
  const nav = row.closest(".explorer-nav");
  if (!nav) {
    return;
  }
  // A head pinned over the top of the list covers the rows under it.
  const pinned = nav.querySelector(":scope > .side-head.is-pinned");
  const top =
    nav.getBoundingClientRect().top +
    (pinned?.getBoundingClientRect().height ?? 0);
  const bottom = nav.getBoundingClientRect().top + nav.clientHeight;
  const box = row.getBoundingClientRect();
  if (box.top >= top && box.bottom <= bottom) {
    return;
  }
  if (place === "middle") {
    nav.scrollTop += (box.top + box.bottom) / 2 - (top + bottom) / 2;
  } else {
    nav.scrollTop += box.top < top ? box.top - top : box.bottom - bottom;
  }
}
