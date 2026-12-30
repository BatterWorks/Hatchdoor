import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { Link, MemoryRouter, useLocation, useNavigate } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VaultApp as App } from "./App";
import {
  LAST_NOTE_BY_VAULT_KEY,
  LAST_NOTE_KEY,
  RECENT_NOTES_KEY,
  SCOPE_ZONE_COLLAPSED_KEY,
} from "./app/constants";
import { discoveryResponse, THREE_VAULTS } from "./test/fixtures/vaults";
import { knowPerson } from "./test/knownPerson";

knowPerson();

const [ALPHA, BETA] = THREE_VAULTS;

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

function collectionEnvelope(data: unknown): Response {
  return jsonResponse({
    scope: "all",
    collection_revision: 1,
    partial: false,
    participants: THREE_VAULTS.map((vault) => ({
      vault_id: vault.vault_id,
      vault_name: vault.name,
      state: "fresh",
    })),
    data,
  });
}

/** One note per Vault, named after it: `alpha-home` in Alpha, `beta-home` in
 * Beta, nothing at all in Gamma. Any other slug is not found. */
function mockThreeVaultFetch(
  /** Awaited before a note's read answers. */
  beforeNote?: () => Promise<void> | undefined,
) {
  vi.spyOn(globalThis, "fetch").mockImplementation(
    async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse(THREE_VAULTS));
      }
      if (url.includes("/tree")) {
        return collectionEnvelope(
          THREE_VAULTS.map((vault) => ({
            vault_id: vault.vault_id,
            vault_name: vault.name,
            tree: { name: vault.name, folders: [], notes: [] },
          })),
        );
      }
      if (url.includes("/recent")) {
        return collectionEnvelope([]);
      }
      if (url.includes("/links")) {
        return jsonResponse({ outgoing: [], backlinks: [] });
      }
      if (url.includes("/resolve-batch")) {
        return jsonResponse({ results: [] });
      }
      if (url.includes("/write-capabilities")) {
        return jsonResponse({ enabled: true, warnings: [] });
      }

      const note = /\/vaults\/([^/]+)\/notes\/([^/?]+)/.exec(url);
      if (note && note[2].endsWith("-home")) {
        const [, vaultId, slug] = note;
        if (init?.method === "DELETE") {
          return jsonResponse({
            vault_id: vaultId,
            ok: true,
            slug,
            relative_path: slug,
            content_hash: `hash-${slug}`,
            quality_warnings: [],
            rewritten_notes: 0,
            moved_assets: 0,
            trashed_path: `.hatchdoor-trash/${slug}.md`,
            layer: null,
          });
        }
        await beforeNote?.();
        const title = slug === "alpha-home" ? "Alpha Home" : "Beta Home";
        return jsonResponse({
          vault_id: vaultId,
          note: {
            title,
            slug,
            relative_path: title,
            content: `# ${title}`,
            content_hash: `hash-${slug}`,
            layer: null,
          },
        });
      }

      return jsonResponse({ error: "not found" }, 404);
    },
  );
}

function renderAt(path: string, besideApp?: ReactNode) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      {besideApp}
      <App startupStatus={{ state: "ready" }} onRetryModelSetup={() => {}} />
    </MemoryRouter>,
  );
}

// The Scope zone starts folded (#530); these tests drive its rows directly.
beforeEach(() => {
  window.localStorage.setItem(SCOPE_ZONE_COLLAPSED_KEY, "0");
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("switching the browsing scope restores that Vault's own note", () => {
  it("opens the note the picked Vault was last left on", async () => {
    window.localStorage.setItem(
      LAST_NOTE_BY_VAULT_KEY,
      JSON.stringify({
        [ALPHA.vault_id]: "alpha-home",
        [BETA.vault_id]: "beta-home",
      }),
    );
    mockThreeVaultFetch();

    renderAt(`/v/${ALPHA.vault_id}/n/alpha-home`);
    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });

    fireEvent.click(await screen.findByRole("radio", { name: /^Beta/ }));

    expect(
      await screen.findByRole("heading", { level: 2, name: "Beta Home" }),
    ).toBeInTheDocument();
  });

  it("lands on the empty state when the picked Vault has no remembered note", async () => {
    window.localStorage.setItem(
      LAST_NOTE_BY_VAULT_KEY,
      JSON.stringify({ [ALPHA.vault_id]: "alpha-home" }),
    );
    // The landing note the redirect reads: it would otherwise restore Alpha's
    // note the instant the switch puts the reader on "/", and again on the
    // next reload, undoing the switch both times.
    window.localStorage.setItem(
      LAST_NOTE_KEY,
      JSON.stringify({ vaultId: ALPHA.vault_id, slug: "alpha-home" }),
    );
    mockThreeVaultFetch();

    renderAt(`/v/${ALPHA.vault_id}/n/alpha-home`);
    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });

    fireEvent.click(await screen.findByRole("radio", { name: /^Gamma/ }));

    await waitFor(() =>
      expect(
        screen.queryByRole("heading", { level: 2, name: "Alpha Home" }),
      ).not.toBeInTheDocument(),
    );
    // Give the landing redirect a turn to fire before trusting the result.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(
      screen.queryByRole("heading", { level: 2, name: "Alpha Home" }),
    ).not.toBeInTheDocument();
    // And nothing is left for a reload to restore, which would put Alpha's
    // note back under a selector reading Gamma.
    expect(window.localStorage.getItem(LAST_NOTE_KEY)).toBeNull();
  });

  it("leaves a reader who is not on a note page where they are", async () => {
    window.localStorage.setItem(
      LAST_NOTE_BY_VAULT_KEY,
      JSON.stringify({ [BETA.vault_id]: "beta-home" }),
    );
    mockThreeVaultFetch();

    renderAt("/stats");
    await screen.findByRole("radio", { name: /^Beta/ });

    fireEvent.click(screen.getByRole("radio", { name: /^Beta/ }));

    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(
      screen.queryByRole("heading", { level: 2, name: "Beta Home" }),
    ).not.toBeInTheDocument();
    expect(
      (await screen.findAllByText("Stats Unavailable")).length,
    ).toBeGreaterThan(0);
  });

  it("records the open note against its own Vault as it is read", async () => {
    mockThreeVaultFetch();

    renderAt(`/v/${BETA.vault_id}/n/beta-home`);
    await screen.findByRole("heading", { level: 2, name: "Beta Home" });

    await waitFor(() =>
      expect(
        JSON.parse(window.localStorage.getItem(LAST_NOTE_BY_VAULT_KEY) ?? "{}"),
      ).toEqual({ [BETA.vault_id]: "beta-home" }),
    );
  });

  it("forgets the remembered note of a Vault that has left the collection", async () => {
    window.localStorage.setItem(
      LAST_NOTE_BY_VAULT_KEY,
      JSON.stringify({
        [ALPHA.vault_id]: "alpha-home",
        "departed-vault": "gone",
      }),
    );
    mockThreeVaultFetch();

    renderAt(`/v/${ALPHA.vault_id}/n/alpha-home`);
    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });

    await waitFor(() =>
      expect(
        JSON.parse(window.localStorage.getItem(LAST_NOTE_BY_VAULT_KEY) ?? "{}"),
      ).toEqual({ [ALPHA.vault_id]: "alpha-home" }),
    );
  });
});

describe("a note is recorded only with the Vault it was read from (#871)", () => {
  const ALPHA_HOME = { vaultId: ALPHA.vault_id, slug: "alpha-home" };
  const BETA_HOME = { vaultId: BETA.vault_id, slug: "beta-home" };

  function stored(key: string) {
    return JSON.parse(window.localStorage.getItem(key) ?? "null");
  }

  function recentlyViewed() {
    return (stored(RECENT_NOTES_KEY) as (typeof ALPHA_HOME)[]).map(
      ({ vaultId, slug }) => ({ vaultId, slug }),
    );
  }

  /** Alpha's note open, and every later note read held until released. */
  async function openAlphaThenHoldReads() {
    let holding = false;
    let release = () => {};
    mockThreeVaultFetch(() =>
      holding
        ? new Promise<void>((resolve) => {
            release = resolve;
          })
        : undefined,
    );
    let navigate: ReturnType<typeof useNavigate> = () => {};
    function Navigator() {
      navigate = useNavigate();
      return null;
    }
    renderAt(`/v/${ALPHA.vault_id}/n/alpha-home`, <Navigator />);
    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });
    await waitFor(() => expect(recentlyViewed()).toEqual([ALPHA_HOME]));
    holding = true;
    return {
      openBeta: () =>
        act(async () => navigate(`/v/${BETA.vault_id}/n/beta-home`)),
      goBack: () => act(async () => navigate(-1)),
      release: () => act(async () => release()),
    };
  }

  it("records nothing for the new Vault while its note is still loading", async () => {
    const { openBeta, release } = await openAlphaThenHoldReads();

    await openBeta();

    expect(
      screen.queryByRole("heading", { level: 2, name: "Alpha Home" }),
    ).not.toBeInTheDocument();
    expect(recentlyViewed()).toEqual([ALPHA_HOME]);
    expect(stored(LAST_NOTE_KEY)).toEqual(ALPHA_HOME);
    expect(stored(LAST_NOTE_BY_VAULT_KEY)).toEqual({
      [ALPHA.vault_id]: "alpha-home",
    });

    await release();

    await screen.findByRole("heading", { level: 2, name: "Beta Home" });
    expect(recentlyViewed()).toEqual([BETA_HOME, ALPHA_HOME]);
    expect(stored(LAST_NOTE_KEY)).toEqual(BETA_HOME);
    expect(stored(LAST_NOTE_BY_VAULT_KEY)).toEqual({
      [ALPHA.vault_id]: "alpha-home",
      [BETA.vault_id]: "beta-home",
    });
  });

  it("records only the two notes opened after going Back", async () => {
    const { openBeta, goBack, release } = await openAlphaThenHoldReads();
    await openBeta();
    await release();
    await screen.findByRole("heading", { level: 2, name: "Beta Home" });

    await goBack();

    expect(recentlyViewed()).toEqual([BETA_HOME, ALPHA_HOME]);
    expect(stored(LAST_NOTE_KEY)).toEqual(BETA_HOME);

    await release();

    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });
    expect(recentlyViewed()).toEqual([ALPHA_HOME, BETA_HOME]);
    expect(stored(LAST_NOTE_BY_VAULT_KEY)).toEqual({
      [ALPHA.vault_id]: "alpha-home",
      [BETA.vault_id]: "beta-home",
    });
  });
});

describe("a scope pick never leaves the note being opened or opens a deleted one (#902)", () => {
  function Address() {
    return <output data-testid="address">{useLocation().pathname}</output>;
  }

  /** An older note of Beta, which a scope switch would otherwise open. */
  function rememberOlderBetaNote() {
    window.localStorage.setItem(
      LAST_NOTE_BY_VAULT_KEY,
      JSON.stringify({ [BETA.vault_id]: "older-home" }),
    );
  }

  it("stays on a note that is still loading, and opens it", async () => {
    rememberOlderBetaNote();
    let release = () => {};
    mockThreeVaultFetch(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    renderAt(`/v/${BETA.vault_id}/n/beta-home`, <Address />);

    fireEvent.click(await screen.findByRole("radio", { name: /^Beta/ }));

    expect(screen.getByTestId("address")).toHaveTextContent(
      `/v/${BETA.vault_id}/n/beta-home`,
    );
    await act(async () => release());
    expect(
      await screen.findByRole("heading", { level: 2, name: "Beta Home" }),
    ).toBeInTheDocument();
  });

  it("stays on a note that could not be read", async () => {
    rememberOlderBetaNote();
    mockThreeVaultFetch();
    renderAt(`/v/${BETA.vault_id}/n/missing`, <Address />);
    await screen.findAllByText("Note Unavailable");

    fireEvent.click(await screen.findByRole("radio", { name: /^Beta/ }));

    expect(screen.getByTestId("address")).toHaveTextContent(
      `/v/${BETA.vault_id}/n/missing`,
    );
  });

  it("does not lead back to a note deleted in the app (#902)", async () => {
    mockThreeVaultFetch();
    renderAt(
      `/v/${ALPHA.vault_id}/n/alpha-home`,
      <>
        <Address />
        <Link to={`/v/${BETA.vault_id}/n/beta-home`}>Open Beta's note</Link>
      </>,
    );
    await screen.findByRole("heading", { level: 2, name: "Alpha Home" });
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Delete note" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() =>
      expect(screen.getByTestId("address").textContent).toBe("/"),
    );
    fireEvent.click(screen.getByRole("link", { name: "Open Beta's note" }));
    await screen.findByRole("heading", { level: 2, name: "Beta Home" });

    fireEvent.click(screen.getByRole("radio", { name: /^Alpha/ }));

    expect(screen.getByTestId("address").textContent).toBe("/");
  });
});
