import { afterEach, expect, it, vi } from "vitest";

import { createQueue } from "./inTurn";

afterEach(() => vi.useRealTimers());

it("runs one after the other, also after one that failed", async () => {
  const inTurn = createQueue();
  const seen: string[] = [];
  let fail: (why: Error) => void = () => {};
  const first = inTurn(() => {
    seen.push("first");
    return new Promise((_, reject) => (fail = reject));
  });
  const second = inTurn(async () => {
    seen.push("second");
    return 2;
  });
  await Promise.resolve();
  await Promise.resolve();
  expect(seen).toEqual(["first"]);
  fail(new Error("no"));
  await expect(first).rejects.toThrow("no");
  expect(await second).toBe(2);
});

it("does not wait for ever for one that never ends", async () => {
  vi.useFakeTimers();
  const inTurn = createQueue();
  void inTurn(() => new Promise(() => {}));
  const next = vi.fn(async () => {});
  void inTurn(next);
  await vi.advanceTimersByTimeAsync(29_000);
  expect(next).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(2_000);
  expect(next).toHaveBeenCalledOnce();
});
