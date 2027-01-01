import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { resetAppPerson } from "../lib/appPerson";
import { runEffects } from "../test/timing";
import { knowPerson } from "../test/knownPerson";
import { READ_ONLY_VAULT_MESSAGE, useWriteMode } from "./useWriteMode";

beforeEach(knowPerson);

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

function mockCapabilities(
  warnings = ["Unauthenticated writes", "File swap unavailable"],
  swapIndex: number | null = 1,
) {
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const vaultId = String(input).split("/").at(-2);
    return new Response(
      JSON.stringify({
        vault_id: vaultId,
        enabled: true,
        atomic_compare_and_swap: false,
        ...(swapIndex === null ? {} : { atomic_swap_warning_index: swapIndex }),
        warnings,
      }),
    );
  });
}

it("lets nobody type before it is known whose text it would be (#1062)", async () => {
  window.localStorage.clear();
  resetAppPerson();
  mockCapabilities();
  const { result } = renderHook(() => useWriteMode("vault-a"));
  await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
  expect(result.current.writeEnabled).toBe(false);
  expect(result.current.writeRefused).toBe(false);
  act(knowPerson);
  await waitFor(() => expect(result.current.writeEnabled).toBe(true));
});

it("stops writing when the Vault is no longer shared, and not for a passing fault", async () => {
  const fetching = mockCapabilities();
  const { result, rerender } = renderHook(
    ({ revision }) => useWriteMode("vault-a", { revision }),
    { initialProps: { revision: 1 } },
  );
  await waitFor(() => expect(result.current.writeEnabled).toBe(true));

  const answers = async (status: number, code: string, revision: number) => {
    const before = fetching.mock.calls.length;
    fetching.mockImplementation(
      async () =>
        new Response(JSON.stringify({ code, message: "No." }), { status }),
    );
    rerender({ revision });
    await waitFor(() =>
      expect(fetching.mock.calls.length).toBeGreaterThan(before),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
    // `renderHook` hands over each result in an effect.
    runEffects();
  };
  await answers(503, "vault_unavailable", 2);
  expect(result.current.writeEnabled).toBe(true);
  await answers(404, "vault_not_found", 3);
  expect(result.current.writeEnabled).toBe(false);
});

it("remembers only the swap warning for the Vault across reloads", async () => {
  mockCapabilities();
  const first = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(first.result.current.writeWarnings).toEqual([
      "Unauthenticated writes",
      "File swap unavailable",
    ]),
  );
  act(() => first.result.current.dismissWarnings());
  expect(first.result.current.writeWarnings).toEqual([]);
  first.unmount();

  const second = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(second.result.current.writeWarnings).toEqual([
      "Unauthenticated writes",
    ]),
  );
});

it("handles an index of zero and shows all warnings from an older server", async () => {
  mockCapabilities(["File swap unavailable"], 0);
  const first = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(first.result.current.writeWarnings).toEqual([
      "File swap unavailable",
    ]),
  );
  act(() => first.result.current.dismissWarnings());
  first.unmount();

  mockCapabilities(["File swap unavailable", "Other warning"], 0);
  const second = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(second.result.current.writeWarnings).toEqual(["Other warning"]),
  );
  mockCapabilities(["File swap unavailable", "Other warning"], null);
  act(() => second.result.current.recheck());
  await waitFor(() =>
    expect(second.result.current.writeWarnings).toEqual([
      "File swap unavailable",
      "Other warning",
    ]),
  );
});

it("keeps the dismissal across revisions and Vault switches, even after rewording", async () => {
  mockCapabilities();
  const { result, rerender } = renderHook(
    ({ vaultId, revision }) => useWriteMode(vaultId, { revision }),
    { initialProps: { vaultId: "vault-a", revision: 1 } },
  );
  await waitFor(() =>
    expect(result.current.writeWarnings).toContain("File swap unavailable"),
  );
  act(() => result.current.dismissWarnings());

  mockCapabilities(["Other warning", "Reworded swap warning"]);
  rerender({ vaultId: "vault-a", revision: 2 });
  await waitFor(() =>
    expect(result.current.writeWarnings).toEqual(["Other warning"]),
  );

  rerender({ vaultId: "vault-b", revision: 2 });
  await waitFor(() =>
    expect(result.current.writeWarnings).toEqual([
      "Other warning",
      "Reworded swap warning",
    ]),
  );
  rerender({ vaultId: "vault-a", revision: 2 });
  await waitFor(() =>
    expect(result.current.writeWarnings).toEqual(["Other warning"]),
  );
});

it("dismisses for the visit when storage is blocked and shows the warning next load", async () => {
  mockCapabilities();
  const storage = vi
    .spyOn(window, "localStorage", "get")
    .mockImplementation(() => {
      throw new DOMException("Blocked", "SecurityError");
    });
  const first = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(first.result.current.writeWarnings).toContain(
      "File swap unavailable",
    ),
  );
  act(() => first.result.current.dismissWarnings());
  expect(first.result.current.writeWarnings).toEqual([]);
  act(() => first.result.current.recheck());
  await waitFor(() =>
    expect(first.result.current.writeWarnings).toEqual([
      "Unauthenticated writes",
    ]),
  );
  first.unmount();

  const second = renderHook(() => useWriteMode("vault-a"));
  await waitFor(() =>
    expect(second.result.current.writeWarnings).toContain(
      "File swap unavailable",
    ),
  );
  storage.mockRestore();
});

it("keeps a dismissed warning away on a Vault that takes no writes, and says the Vault refused", async () => {
  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(
    async () =>
      new Response(
        JSON.stringify({
          vault_id: "vault-a",
          enabled: false,
          warnings: ["Vault path is not writable"],
        }),
      ),
  );
  const { result } = renderHook(() => useWriteMode("vault-a"));
  // The server's sentence is replaced by a plain one.
  await waitFor(() =>
    expect(result.current.writeWarnings).toEqual([READ_ONLY_VAULT_MESSAGE]),
  );
  expect(result.current.writeRefused).toBe(true);
  const calls = fetchSpy.mock.calls.length;
  act(() => result.current.dismissWarnings());
  act(() => result.current.recheck());
  await waitFor(() =>
    expect(fetchSpy.mock.calls.length).toBeGreaterThan(calls),
  );
  await act(async () => {
    await Promise.resolve();
  });
  expect(result.current.writeWarnings).toEqual([]);
  expect(result.current.writeRefused).toBe(true);
});
