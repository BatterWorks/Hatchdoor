/** Whether a page of Settings stands under the list of pages, not beside it.
 * Read from where the two are drawn: the width of the window does not tell,
 * since the sidebar takes its own share of it (#1095). The list is the element
 * right before the page. */
export function isUnderIndex(page: Element | null | undefined): boolean {
  const index = page?.previousElementSibling;
  return Boolean(
    page &&
    index &&
    page.getBoundingClientRect().top > index.getBoundingClientRect().bottom,
  );
}
