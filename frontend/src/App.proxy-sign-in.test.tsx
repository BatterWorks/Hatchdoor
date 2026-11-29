import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// A sign-in proxy in front of Hatchdoor whose session has expired (#812).

const mocks = vi.hoisted(() => ({
  acceptGemma: vi.fn(),
  startProxySignIn: vi.fn(),
  useVaultCollection: vi.fn(),
}));

vi.mock("./vaults", () => ({
  useVaultCollection: mocks.useVaultCollection,
  useVaultProjection: () => ({
    slotFor: () => ({ kind: "count", count: 0 }),
    describeScope: () => null,
  }),
}));

vi.mock("./startup/useStartupStatus", () => ({
  useStartupStatus: () => ({
    status: { state: "terms_required" },
    connectionIssue: false,
    hasSteppedPastGate: false,
    acceptGemma: mocks.acceptGemma,
    declineGemma: vi.fn(),
    retryModelSetup: vi.fn(),
  }),
}));

// Leaving the page is the browser's business; everything else is real.
vi.mock("./api/proxySignIn", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./api/proxySignIn")>()),
  startProxySignIn: mocks.startProxySignIn,
}));

import { App } from "./App";
import { apiFetch, clearToken } from "./api/api";
import { resetProxySignIn, takeSignInMarker } from "./api/proxySignIn";
import { holdAppReload, resetAppReloadHolds } from "./lib/reloadGuard";

beforeEach(() => {
  mocks.useVaultCollection.mockReturnValue({
    vaults: [{ enabled: true }],
    demoMode: false,
    loading: false,
    error: null,
    recovery: null,
    allVaults: [{ enabled: true }],
    registryRevision: 0,
    revision: null,
    noteCounts: {},
    refresh: vi.fn(),
  });
  // Two requests, both refused by the proxy, as when the app opens.
  mocks.acceptGemma.mockImplementation(async () => {
    await Promise.all([
      apiFetch("/api/v1/vaults"),
      apiFetch("/api/v1/startup"),
    ]);
  });
  vi.spyOn(globalThis, "fetch").mockImplementation(
    async () =>
      new Response('{"error":"invalid_token"}', {
        status: 401,
        headers: { "WWW-Authenticate": 'Bearer realm="OAuth"' },
      }),
  );
});

afterEach(() => {
  cleanup();
  clearToken();
  resetProxySignIn();
  resetAppReloadHolds();
  window.history.replaceState(null, "", "/");
  vi.restoreAllMocks();
  mocks.acceptGemma.mockReset();
  mocks.startProxySignIn.mockReset();
  mocks.useVaultCollection.mockReset();
});

async function refuse() {
  render(
    <MemoryRouter>
      <App />
    </MemoryRouter>,
  );
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Accept terms and set up Gemma",
    }),
  );
}

it("goes to the proxy once to sign in, and never asks for the web token", async () => {
  await refuse();

  await vi.waitFor(() => expect(mocks.startProxySignIn).toHaveBeenCalled());
  expect(mocks.startProxySignIn).toHaveBeenCalledOnce();
  expect(
    screen.queryByRole("dialog", { name: "Access token required" }),
  ).toBeNull();
});

it("asks before going again when the proxy still refuses after a trip", async () => {
  window.history.replaceState(null, "", "/?hatchdoor-sign-in=1");
  takeSignInMarker();

  await refuse();

  const prompt = await screen.findByRole("dialog", {
    name: "Sign-in may be required",
  });
  expect(mocks.startProxySignIn).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Try sign-in again" }));
  expect(mocks.startProxySignIn).toHaveBeenCalledOnce();
  expect(prompt).toBeVisible();
});

it("still lets the reader enter the web token from the sign-in prompt", async () => {
  window.history.replaceState(null, "", "/?hatchdoor-sign-in=1");
  takeSignInMarker();

  await refuse();
  fireEvent.click(
    await screen.findByRole("button", { name: "Enter web token" }),
  );

  expect(
    await screen.findByRole("dialog", { name: "Access token required" }),
  ).toBeVisible();
  expect(
    screen.queryByRole("dialog", { name: "Sign-in may be required" }),
  ).toBeNull();
});

it("does not leave the page over an unsaved edit", async () => {
  holdAppReload("editor", true);

  await refuse();

  expect(
    await screen.findByRole("dialog", { name: "Sign-in may be required" }),
  ).toBeVisible();
  expect(mocks.startProxySignIn).not.toHaveBeenCalled();
});
