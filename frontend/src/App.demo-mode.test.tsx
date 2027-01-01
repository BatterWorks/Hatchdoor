import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VaultApp as App } from "./App";
import { sayNothingChanges } from "./lib/nothingChanges";
import { noteVisiting } from "./lib/visiting";
import { lastSignedInAs, readSession } from "./features/signing-in/signInApi";
import { discoveryResponse, healthyVault } from "./test/fixtures/vaults";

const VAULT = healthyVault("Vault");
const VAULT_ID = VAULT.vault_id;

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function collectionEnvelope(data: unknown): Response {
  return jsonResponse({
    scope: "all",
    collection_revision: 1,
    partial: false,
    participants: [
      { vault_id: VAULT_ID, vault_name: VAULT.name, state: "fresh" },
    ],
    data,
  });
}

beforeEach(() => noteVisiting(false));

afterEach(() => {
  cleanup();
  noteVisiting(false);
  window.localStorage.clear();
  vi.restoreAllMocks();
});

function Address() {
  return <p data-testid="address">{useLocation().pathname}</p>;
}

/** A demo instance, matching the real server: `GET .../write-capabilities`
 * carries the same `demo_guard` layer every mutation route does, so it
 * 403s with `demo_read_only` rather than answering `enabled: true`. */
function mockDemoInstance(person?: { sign_in_name: string; admin: boolean }) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      const url = String(input);

      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse([VAULT], true));
      }
      if (url.endsWith("/api/v1/session") && person) {
        return jsonResponse({ state: "visiting", person, sign_in_days: 30 });
      }
      if (url.includes("/write-capabilities")) {
        return jsonResponse(
          {
            code: "demo_read_only",
            message:
              "This is a public read-only demo instance; mutations and Vault-control operations are disabled.",
            retryable: false,
          },
          403,
        );
      }
      if (url.includes("/tree")) {
        return collectionEnvelope([
          {
            vault_id: VAULT_ID,
            vault_name: VAULT.name,
            tree: {
              name: "Vault",
              folders: [],
              notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
            },
          },
        ]);
      }
      if (url.includes("/recent")) {
        return collectionEnvelope([]);
      }
      if (url.includes("/notes/home/links")) {
        return jsonResponse({
          vault_id: VAULT_ID,
          outgoing: [],
          backlinks: [],
        });
      }
      if (url.includes("/notes/home") && !url.includes("?")) {
        return jsonResponse({
          vault_id: VAULT_ID,
          note: {
            title: "Home",
            slug: "home",
            relative_path: "Home",
            content: "# Home",
            content_hash: "hash-1",
            layer: null,
          },
        });
      }
      if (url.includes("/resolve-batch")) {
        return jsonResponse({ vault_id: VAULT_ID, results: [] });
      }
      if (url.includes("/all/stats")) {
        return jsonResponse({ data: [] });
      }
      return new Response("not found", { status: 404 });
    });
}

describe("Demo mode (#152)", () => {
  it("shows no write affordance in demo mode, end to end", async () => {
    mockDemoInstance();

    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { level: 2, name: "Home" });
    expect(
      screen.queryByRole("button", { name: "Source" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Reading" }),
    ).not.toBeInTheDocument();
    expect(document.querySelector(".live-editor")).toBeNull();
    expect(
      screen.queryByRole("button", { name: "New note" }),
    ).not.toBeInTheDocument();
  });

  it.each(["/sign-in", "/setup", "/invite", "/reset", "/auth/callback"])(
    "leads %s to the front page",
    async (path) => {
      mockDemoInstance({ sign_in_name: "nora", admin: true });
      render(
        <MemoryRouter initialEntries={[path]}>
          <App
            startupStatus={{ state: "ready" }}
            onRetryModelSetup={() => {}}
          />
          <Address />
        </MemoryRouter>,
      );
      await waitFor(() =>
        expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/),
      );
    },
  );

  it("redirects /settings to the ordinary workspace, silently, rather than rendering Vault management", async () => {
    mockDemoInstance();

    render(
      <MemoryRouter initialEntries={["/settings"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
        <Address />
      </MemoryRouter>,
    );

    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/),
    );
    expect(screen.queryByText("Vaults")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("heading", { name: /settings/i }),
    ).not.toBeInTheDocument();
  });

  it("says in the corner card that a demo changes nothing, when a page asks for it (#1053)", async () => {
    mockDemoInstance({ sign_in_name: "nora", admin: true });
    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );
    await screen.findByRole("heading", { level: 2, name: "Home" });
    act(() => sayNothingChanges());
    expect(
      screen.getByText("This is a demo. Nothing can be changed here."),
    ).toBeVisible();
  });

  it("opens Settings for a visitor who looks around as somebody, once that is known (#1052)", async () => {
    mockDemoInstance({ sign_in_name: "tomas", admin: false });
    render(
      <MemoryRouter initialEntries={["/settings?page=you"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
        <Address />
      </MemoryRouter>,
    );
    await act(() => readSession());
    expect(lastSignedInAs()).toBeNull();
    await waitFor(() =>
      expect(document.querySelector(".settings-page")).toBeInTheDocument(),
    );
    expect(screen.getByTestId("address")).toHaveTextContent("/settings");
    expect(screen.queryByRole("button", { name: "New note" })).toBeNull();
  });

  it("never mounts SettingsPage while discovery is still resolving demoMode, even for one frame", async () => {
    let resolveDiscovery!: (response: Response) => void;
    const discoveryPromise = new Promise<Response>((resolve) => {
      resolveDiscovery = resolve;
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return discoveryPromise;
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={["/settings"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    // `demoMode` defaults to `false` while this fetch is in flight — the bug
    // this guards against rendered SettingsPage during exactly this window.
    expect(screen.queryByText("Loading settings…")).not.toBeInTheDocument();
    expect(document.querySelector(".settings-page")).not.toBeInTheDocument();

    resolveDiscovery(jsonResponse(discoveryResponse([VAULT], true)));

    await waitFor(() => {
      expect(document.querySelector(".settings-page")).not.toBeInTheDocument();
    });
  });

  it("never renders a clickable sidebar Settings link while discovery is still resolving demoMode (#152)", async () => {
    let resolveDiscovery!: (response: Response) => void;
    const discoveryPromise = new Promise<Response>((resolve) => {
      resolveDiscovery = resolve;
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/v1/vaults")) {
          return discoveryPromise;
        }
        return new Response("not found", { status: 404 });
      },
    );

    render(
      <MemoryRouter initialEntries={["/"]}>
        <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
      </MemoryRouter>,
    );

    // `demoMode` defaults to `false` while this fetch is in flight — the
    // sidebar link must fail closed through that gap, not just once
    // `demoMode` itself resolves to `true`.
    expect(
      screen.queryByRole("link", { name: "Settings" }),
    ).not.toBeInTheDocument();

    resolveDiscovery(jsonResponse(discoveryResponse([VAULT], true)));

    await waitFor(() => {
      expect(
        screen.getByRole("heading", { level: 1, name: "Notes" }),
      ).toBeVisible();
    });
    expect(
      screen.queryByRole("link", { name: "Settings" }),
    ).not.toBeInTheDocument();
  });
});
