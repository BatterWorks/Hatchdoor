import { useLayoutEffect, useState } from "react";

/** How much wider than the limit a box has to get before it counts as wide
 * again. A form that is taller can bring up a scrollbar, which takes some 15
 * pixels: with one limit for both ways the two forms could take turns. */
const MARGIN = 1.5;

/** Whether a box is at most `maxWidth` rem wide, for a part whose markup, not
 * only its style, depends on the room it has. The window's width does not tell
 * beside a sidebar; that is `useIsMobile`. In rem, as its text grows with the
 * reader's own size. Put the ref on the box. */
export function useIsNarrow(
  maxWidth: number,
): [(box: HTMLElement | null) => void, boolean] {
  const [box, setBox] = useState<HTMLElement | null>(null);
  const [isNarrow, setIsNarrow] = useState(false);

  // Before the first paint, so the wide form never flashes.
  useLayoutEffect(() => {
    if (!box || typeof ResizeObserver === "undefined") {
      return;
    }
    const measure = () => {
      const width = box.getBoundingClientRect().width;
      const rem =
        parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      // Not drawn: nothing to go by.
      if (width > 0) {
        setIsNarrow((was) => width <= (maxWidth + (was ? MARGIN : 0)) * rem);
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    return () => observer.disconnect();
  }, [box, maxWidth]);

  return [setBox, isNarrow];
}
