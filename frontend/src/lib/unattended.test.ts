import { afterEach, beforeEach, expect, it, vi } from "vitest";

const MINUTE = 60_000;

/** A page load: the module runs again, and the tab keeps its storage. */
async function loadPage() {
  vi.resetModules();
  return import("./unattended");
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  window.sessionStorage.clear();
});

it("is unattended ten minutes after the last touch", async () => {
  const page = await loadPage();
  vi.advanceTimersByTime(9 * MINUTE);
  window.dispatchEvent(new Event("wheel"));
  vi.advanceTimersByTime(10 * MINUTE);
  expect(page.isUnattended()).toBe(false);
  vi.advanceTimersByTime(1);
  expect(page.isUnattended()).toBe(true);
  window.dispatchEvent(new Event("keydown"));
  expect(page.isUnattended()).toBe(false);
});

it("stays so when the page loads itself again", async () => {
  const first = await loadPage();
  vi.advanceTimersByTime(8 * MINUTE);
  first.noteOwnReload();
  const second = await loadPage();
  expect(second.isUnattended()).toBe(false);
  vi.advanceTimersByTime(3 * MINUTE);
  expect(second.isUnattended()).toBe(true);
  second.noteOwnReload();
  expect((await loadPage()).isUnattended()).toBe(true);
});

it("starts afresh when a person comes back to the tab", async () => {
  const first = await loadPage();
  vi.advanceTimersByTime(20 * MINUTE);
  first.noteOwnReload();
  const second = await loadPage();
  expect(second.isUnattended()).toBe(true);
  // Away to another site and back, by the address bar.
  expect((await loadPage()).isUnattended()).toBe(false);
});
