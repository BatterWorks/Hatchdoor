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
