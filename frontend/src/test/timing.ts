import { render } from "@testing-library/react";
import { vi } from "vitest";

/**
 * Runs the effects of what is already drawn. React can put them off until
 * after a `findBy...` or `waitFor` has answered, and a test that then moves
 * the clock moves it before the page has set its timer (#1065). React runs
 * what it put off before it draws anything else, so this draws nothing.
 */
export function runEffects() {
  render(null);
}

/**
 * Keeps every timer of `delay` ms from running, for a test of something the
 * app would also do by itself after that time: save, or send a failed save
 * again. A wait can outlast that, and then passes without what it tests
 * (#1065). Answers with a mock called for each timer kept back: expect it to
 * have been called, or a changed delay goes unnoticed. `vi.restoreAllMocks()`
 * ends it. One call to a test: a second would take the place of the first.
 */
export function withoutTimer(delay: number) {
  const kept = vi.fn();
  const setTimer = window.setTimeout;
  vi.spyOn(window, "setTimeout").mockImplementation(((
    run: () => void,
    ms?: number,
  ) => {
    if (ms === delay) {
      kept();
      return 0;
    }
    return setTimer(run, ms);
  }) as typeof window.setTimeout);
  return kept;
}
