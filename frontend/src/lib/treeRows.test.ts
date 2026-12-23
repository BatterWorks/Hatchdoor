import { afterEach, describe, expect, it } from "vitest";

import { scrollRowIntoView } from "./treeRows";

/** A sidebar 300px tall from y=100, holding one 20px row at `rowTop` in its
 * content, and a pinned head of `pinned` px when one is asked for. jsdom lays
 * nothing out, so the boxes are the ones a browser would measure. */
function sidebar(rowTop: number, scrollTop: number, pinned = 0) {
  document.body.innerHTML = `<div class="explorer-nav">
    ${pinned ? '<div class="side-head is-pinned"></div>' : ""}
    <ul role="tree"><li role="none"><a role="treeitem"></a></li></ul></div>`;
  const nav = document.querySelector(".explorer-nav") as HTMLElement;
  const row = document.querySelector("a") as HTMLElement;
  nav.scrollTop = scrollTop;
  Object.defineProperty(nav, "clientHeight", { value: 300 });
  nav.getBoundingClientRect = () => new DOMRect(0, 100, 200, 300);
  row.getBoundingClientRect = () =>
    new DOMRect(0, 100 + rowTop - nav.scrollTop, 200, 20);
  const head = document.querySelector(".is-pinned");
  if (head) {
    head.getBoundingClientRect = () => new DOMRect(0, 100, 200, pinned);
  }
  return { nav, row };
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("scrollRowIntoView (#847)", () => {
  it("leaves the sidebar alone when the row is already in view", () => {
    for (const rowTop of [50, 200, 330]) {
      const { nav, row } = sidebar(rowTop, 50);
      scrollRowIntoView(row, "middle");
      expect(nav.scrollTop).toBe(50);
    }
  });

  it("puts a row out of view in the middle", () => {
    const { nav, row } = sidebar(1000, 0);
    scrollRowIntoView(row, "middle");
    expect(nav.scrollTop).toBe(860);
  });

  it("moves only as far as the nearest edge when stepping", () => {
    const below = sidebar(300, 0);
    scrollRowIntoView(below.row, "nearest");
    expect(below.nav.scrollTop).toBe(20);
    const above = sidebar(180, 200);
    scrollRowIntoView(above.row, "nearest");
    expect(above.nav.scrollTop).toBe(180);
  });

  it("counts a row under the pinned head as out of view", () => {
    const { nav, row } = sidebar(210, 200, 25);
    scrollRowIntoView(row, "nearest");
    expect(nav.scrollTop).toBe(185);
  });
});
