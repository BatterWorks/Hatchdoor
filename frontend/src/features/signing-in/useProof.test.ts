import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { stopTheClock } from "../../test/ownPageServer";
import type { OwnPage } from "./ownPage";
import { useProof } from "./useProof";

beforeEach(() => {
  stopTheClock();
});
afterEach(() => {
  vi.useRealTimers();
});

const pageWith = (proved_until: string | null) =>
  ({
    password: null,
    authenticator: null,
    tie: { service: "Pocket ID", account: "nora", waiting: false },
    proved_until,
  }) as OwnPage;

it.each([
  ["counts", "2026-12-30T10:15:00Z", false],
  ["ran out", "2026-12-30T09:00:00Z", true],
  ["was never given", null, true],
])(
  "knows a proof that %s once the page is read after the question opened",
  (_, provedUntil, needed) => {
    const { result, rerender } = renderHook(
      ({ page }: { page: OwnPage | null }) => useProof(page),
      { initialProps: { page: null as OwnPage | null } },
    );
    expect(result.current.needed).toBe(true);
    act(() => rerender({ page: pageWith(provedUntil) }));
    expect(result.current.needed).toBe(needed);
    expect(result.current.by).toBe("service");
  },
);
