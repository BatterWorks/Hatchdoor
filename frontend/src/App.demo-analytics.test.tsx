import { cleanup, render, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ useVaultCollection: vi.fn() }));

vi.mock("./vaults", () => ({
  useVaultCollection: mocks.useVaultCollection,
  useVaultProjection: () => ({
    slotFor: () => ({ kind: "count", count: 0 }),
    describeScope: () => null,
  }),
}));
vi.mock("./startup/useStartupStatus", () => ({
  useStartupStatus: () => ({
    status: { state: "ready" },
    connectionIssue: false,
    hasSteppedPastGate: true,
    acceptGemma: vi.fn(),
    declineGemma: vi.fn(),
    retryModelSetup: vi.fn(),
  }),
}));

import { App } from "./App";
import { DEMO_ANALYTICS_PATH, resetDemoAnalytics } from "./app/demoAnalytics";

const SCRIPT = "https://counter.example.com/script.js";

function collection(demoMode: boolean) {
  return {
    vaults: [],
    demoMode,
    loading: false,
    error: null,
    recovery: null,
    allVaults: [],
    unreadableVaults: [],
    listedForAdmin: false,
    registryRevision: 0,
    revision: null,
    noteCounts: {},
    readState: "ready",
    refresh: vi.fn(),
  };
}

function mockServer() {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      if (String(input) === DEMO_ANALYTICS_PATH) {
        return new Response(
          JSON.stringify({
            umami: {
              script: SCRIPT,
              website_id: "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b",
            },
          }),
          { status: 200 },
        );
      }
      return new Response("not found", { status: 404 });
    });
}

function asked(fetchSpy: ReturnType<typeof mockServer>): boolean {
  return fetchSpy.mock.calls.some(
    ([input]) => String(input) === DEMO_ANALYTICS_PATH,
  );
}

afterEach(() => {
  cleanup();
  resetDemoAnalytics();
  document.head.querySelectorAll(`script[src="${SCRIPT}"]`).forEach((tag) => {
    tag.remove();
  });
  vi.restoreAllMocks();
  mocks.useVaultCollection.mockReset();
});

it("a demo loads the Umami script its server names (ADR-55)", async () => {
  mocks.useVaultCollection.mockReturnValue(collection(true));
  const fetchSpy = mockServer();

  render(
    <MemoryRouter>
      <App />
    </MemoryRouter>,
  );

  await waitFor(() => {
    expect(
      document.head.querySelectorAll(`script[src="${SCRIPT}"]`),
    ).toHaveLength(1);
  });
  expect(asked(fetchSpy)).toBe(true);
});

it("a regular install never asks for a counter and loads no script", async () => {
  mocks.useVaultCollection.mockReturnValue(collection(false));
  const fetchSpy = mockServer();

  render(
    <MemoryRouter>
      <App />
    </MemoryRouter>,
  );

  // Let the app's startup effects run before checking nothing was asked.
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(asked(fetchSpy)).toBe(false);
  expect(
    document.head.querySelectorAll(`script[src="${SCRIPT}"]`),
  ).toHaveLength(0);
});
