import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { StatsPage } from "./StatsPage";
import { VAULT_SCOPE_KEY } from "../app/constants";
import { refreshVaultCollection } from "../vaults";
import { runEffects } from "../test/timing";
import {
  discoveryResponse,
  EIGHT_VAULTS,
  healthyVault,
  unavailableVault,
} from "../test/fixtures/vaults";
import type {
  CreatedDateStatus,
  MonthActivity,
  VaultStats,
  VaultSummary,
} from "../types";

const FIRST = healthyVault("Notes");
const SECOND = healthyVault("Archive");

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

/**
 * The six-entry activity window the backend now guarantees: oldest first, one
 * entry per calendar month, zeros included.
 */
function activityWindow(counts: number[]): MonthActivity[] {
  const months = [
    "2026-04",
    "2026-05",
    "2026-06",
    "2026-07",
    "2026-08",
    "2026-09",
  ];
  return months.map((month, index) => ({
    month,
    created_count: counts[index],
  }));
}

/** A complete `VaultStats` whose note count identifies which Vault answered. */
function statsWithNoteCount(noteCount: number): VaultStats {
  return {
    note_count: noteCount,
    word_count: 0,
    tag_count: 0,
    link_count: 0,
    image_count: 0,
    top_tags: [],
    most_linked: [],
    activity_by_month: [],
    created_date_status: "complete",
    notes_per_folder: [],
    longest_notes: [],
    shortest_notes: [],
    total_outgoing_links: 0,
    total_backlinks: 0,
    avg_word_count: 0,
    vault_size_bytes: 0,
    modified_this_week: { count: 0, notes: [] },
    modified_this_month: { count: 0, notes: [] },
    orphan_notes: [],
    no_tag_notes: [],
  };
}

/**
 * Serves discovery plus one `stats/detail` per Vault, each answering with a
 * distinct note count so a test can prove *which* Vault's numbers rendered.
 * `failing` names Vaults whose detail read 503s, standing in for a Vault that
 * cannot answer while its neighbours can.
 */
function mockInstance(
  vaults: VaultSummary[],
  counts: Record<string, number>,
  failing: string[] = [],
  activity: MonthActivity[] = [],
  statuses: CreatedDateStatus[] = ["complete"],
) {
  let detailReads = 0;
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      const url = String(input);

      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse(vaults, false));
      }

      const detail = /\/api\/v1\/vaults\/([^/]+)\/stats\/detail/.exec(url);
      if (detail) {
        const vaultId = decodeURIComponent(detail[1]);
        if (failing.includes(vaultId)) {
          return jsonResponse(
            {
              code: "vault_unavailable",
              message: "This Vault is not available.",
              retryable: true,
            },
            503,
          );
        }
        const vault = vaults.find(
          (candidate) => candidate.vault_id === vaultId,
        );
        // Each read takes the next status, and the last one repeats.
        const status = statuses[Math.min(detailReads, statuses.length - 1)];
        detailReads += 1;
        return jsonResponse({
          vault_id: vaultId,
          vault_name: vault?.name ?? "",
          stats: {
            ...statsWithNoteCount(counts[vaultId] ?? 0),
            activity_by_month: activity,
            created_date_status: status,
          },
        });
      }

      throw new Error(`unexpected fetch: ${url}`);
    });
}

function renderStats() {
  return render(
    <MemoryRouter>
      <StatsPage />
    </MemoryRouter>,
  );
}

/**
 * Renders one Vault whose only distinguishing figure is its note count, with
 * the supplied activity window, and waits for that count to appear.
 */
async function renderActivity(
  activity: MonthActivity[],
  statuses: CreatedDateStatus[] = ["complete"],
) {
  window.localStorage.setItem(VAULT_SCOPE_KEY, FIRST.vault_id);
  const fetchMock = mockInstance(
    [FIRST],
    { [FIRST.vault_id]: 11 },
    [],
    activity,
    statuses,
  );

  const rendered = renderStats();
  await waitFor(() => expect(screen.getByText("11")).toBeTruthy());
  return { ...rendered, fetchMock };
}

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("StatsPage honours Vault scope (#102)", () => {
  it("reads the narrowed Vault, not the first enabled one", async () => {
    window.localStorage.setItem(VAULT_SCOPE_KEY, SECOND.vault_id);
    const fetchMock = mockInstance([FIRST, SECOND], {
      [FIRST.vault_id]: 11,
      [SECOND.vault_id]: 22,
    });

    renderStats();

    await waitFor(() => expect(screen.getByText("22")).toBeTruthy());
    expect(screen.queryByText("11")).toBeNull();

    const detailUrls = fetchMock.mock.calls
      .map((call) => String(call[0]))
      .filter((url) => url.includes("/stats/detail"));
    expect(detailUrls).toHaveLength(1);
    expect(detailUrls[0]).toContain(encodeURIComponent(SECOND.vault_id));
  });

  it("renders one titled section per enabled Vault at `all`", async () => {
    window.localStorage.setItem(VAULT_SCOPE_KEY, "all");
    mockInstance([FIRST, SECOND], {
      [FIRST.vault_id]: 11,
      [SECOND.vault_id]: 22,
    });

    renderStats();

    await waitFor(() => expect(screen.getByText("11")).toBeTruthy());
    expect(screen.getByText("22")).toBeTruthy();

    const headings = screen
      .getAllByRole("heading", { level: 2 })
      .map((node) => node.textContent);
    expect(headings).toEqual(["Notes", "Archive"]);
  });

  it("keeps a single-Vault instance free of per-Vault section chrome", async () => {
    window.localStorage.setItem(VAULT_SCOPE_KEY, "all");
    mockInstance([FIRST], { [FIRST.vault_id]: 11 });

    renderStats();

    await waitFor(() => expect(screen.getByText("11")).toBeTruthy());
    expect(screen.queryByRole("heading", { level: 2 })).toBeNull();
  });

  it("states an unavailable Vault while its neighbours still render", async () => {
    window.localStorage.setItem(VAULT_SCOPE_KEY, "all");
    mockInstance(
      [FIRST, SECOND],
      { [FIRST.vault_id]: 11, [SECOND.vault_id]: 22 },
      [SECOND.vault_id],
    );

    renderStats();

    await waitFor(() => expect(screen.getByText("11")).toBeTruthy());
    expect(screen.getByText(/This Vault is not available\./)).toBeTruthy();
    expect(screen.queryByText("22")).toBeNull();
  });
});

describe("Statistics while the server or a Vault is away (#845)", () => {
  const AWAY =
    "Could not reach the Hatchdoor server. It may be restarting. Your notes are untouched.";

  /** Discovery answers; each `stats/detail` read asks `detail` what to do. */
  function mockDetails(
    vaults: VaultSummary[],
    detail: (vaultId: string) => Response,
  ) {
    return vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async (input: RequestInfo | URL) => {
        const url = String(input);
        const read = /\/vaults\/([^/]+)\/stats\/detail/.exec(url);
        if (read) return detail(decodeURIComponent(read[1]));
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse(vaults, false));
        }
        return jsonResponse({ data: [], partial: false, participants: [] });
      });
  }

  const answered = (vaultId: string, notes: number) =>
    jsonResponse({
      vault_id: vaultId,
      vault_name: "",
      stats: statsWithNoteCount(notes),
    });

  it("says so once for eight Vaults, and loads them on Try again", async () => {
    let away = true;
    mockDetails(EIGHT_VAULTS, (vaultId) => {
      if (away) throw new TypeError("Failed to fetch");
      return answered(vaultId, 7);
    });
    renderStats();

    expect(await screen.findAllByText(AWAY)).toHaveLength(1);
    expect(screen.queryByText(/Failed to fetch/)).not.toBeInTheDocument();
    expect(screen.queryByText("Vault One")).not.toBeInTheDocument();

    away = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findAllByText("7")).toHaveLength(8);
    expect(screen.queryByText(AWAY)).not.toBeInTheDocument();
  });

  it("keeps the Vaults that answered before the server went away", async () => {
    mockDetails([FIRST, SECOND], (vaultId) => {
      if (vaultId === SECOND.vault_id) throw new TypeError("Failed to fetch");
      return answered(vaultId, 41);
    });
    renderStats();

    expect(await screen.findByText("41")).toBeInTheDocument();
    expect(screen.getAllByText(AWAY)).toHaveLength(1);
    expect(
      screen.getByRole("button", { name: "Try again" }),
    ).toBeInTheDocument();
  });

  it("says a missing folder in the words of the Vault's own condition", async () => {
    const missing: VaultSummary = {
      ...unavailableVault("Gone"),
      source: { type: "local", path: "/srv/notes" },
      activation_error: {
        code: "vault_path_unavailable",
        message: "Vault path '/srv/notes' is unavailable: (os error 2)",
        retryable: true,
      },
    };
    let gone = true;
    mockDetails([FIRST, missing], (vaultId) =>
      gone && vaultId === missing.vault_id
        ? jsonResponse(
            {
              code: "vault_unavailable",
              message:
                "Vault is unavailable: Vault path '/srv/notes' is unavailable: (os error 2)",
              retryable: true,
            },
            503,
          )
        : answered(vaultId, 41),
    );
    renderStats();

    expect(
      await screen.findByText(
        "Hatchdoor can't find this Vault's folder: /srv/notes. Check that it still exists and that the server can reach it, then press Try again.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/os error/)).not.toBeInTheDocument();

    gone = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findAllByText("41")).toHaveLength(2);
  });

  /** An instance whose one Vault answers only once the server has looked at
   * its folder again, as `folder` stands then. Returns every request sent. */
  function mockFolderWatch(
    source: VaultSummary["source"],
    demoMode = false,
  ): { sent: string[]; folder: { present: boolean } } {
    const missing: VaultSummary = {
      ...unavailableVault("Gone"),
      source,
      git: source?.type === "managed_git" ? "ready" : "disabled",
      activation_error: {
        code: "vault_path_unavailable",
        message: "Vault path '/srv/notes' is unavailable: (os error 2)",
        retryable: true,
      },
    };
    const back: VaultSummary = {
      ...SECOND,
      vault_id: missing.vault_id,
      name: "Gone",
      source,
    };
    const folder = { present: false };
    let noticed = false;
    const sent: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        sent.push(`${init?.method ?? "GET"} ${url}`);
        if (init?.method === "POST") {
          noticed = folder.present;
          return jsonResponse({}, noticed ? 202 : 409);
        }
        if (url.includes("/stats/detail")) {
          return noticed
            ? answered(missing.vault_id, 41)
            : jsonResponse(
                {
                  code: "vault_unavailable",
                  message: "Vault is unavailable: (os error 2)",
                  retryable: true,
                },
                503,
              );
        }
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(
            discoveryResponse([noticed ? back : missing], demoMode),
          );
        }
        return jsonResponse({ data: [], partial: false, participants: [] });
      },
    );
    return { sent, folder };
  }

  it("has the server look at the folder before reading again on Try again (#867)", async () => {
    const { sent, folder } = mockFolderWatch({
      type: "local",
      path: "/srv/notes",
    });
    renderStats();
    const button = await screen.findByRole("button", { name: "Try again" });

    fireEvent.click(button);
    expect(
      await screen.findByText(/^Hatchdoor can't find this Vault's folder/),
    ).toBeInTheDocument();

    const reads = () =>
      sent.filter((line) => line.includes("/stats/detail")).length;
    const before = reads();
    folder.present = true;
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByText("41")).toBeInTheDocument();
    expect(reads()).toBe(before + 1);
    expect(sent.filter((line) => line.startsWith("POST"))).toEqual([
      expect.stringMatching(/\/refresh$/),
      expect.stringMatching(/\/refresh$/),
    ]);
  });

  it("asks for a sync where only a sync can bring the folder back (#867)", async () => {
    const { sent } = mockFolderWatch({
      type: "managed_git",
      repository_url: "https://git.example/notes.git",
      vault_subdirectory: "notes",
      mode: "two_way",
      poll_interval_secs: 300,
    });
    renderStats();
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));

    await waitFor(() =>
      expect(sent.filter((line) => line.startsWith("POST"))).toEqual([
        expect.stringMatching(/\/retry$/),
      ]),
    );
  });

  it("reads a Vault again once its first index is published (#867)", async () => {
    // A folder missing since the Vault was added, put back: the Vault answers
    // at once, and has numbers only when it has been indexed.
    let vault = healthyVault("Fresh", { search: "indexing" });
    const { vault_id } = vault;
    let indexed = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/stats/detail")) {
          return indexed
            ? answered(vault_id, 41)
            : jsonResponse(
                {
                  code: "vault_unavailable",
                  message: "No snapshot.",
                  retryable: true,
                },
                503,
              );
        }
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse([vault], false));
        }
        return jsonResponse({ data: [], partial: false, participants: [] });
      },
    );
    renderStats();
    expect(await screen.findByText("No snapshot.")).toBeInTheDocument();

    indexed = true;
    vault = { ...vault, search: "browsable" };
    await act(async () => {
      await refreshVaultCollection();
    });
    expect(await screen.findByText("41")).toBeInTheDocument();

    // It answers now, so a later index turn leaves the page as it is.
    const reads = () =>
      vi
        .mocked(globalThis.fetch)
        .mock.calls.filter(([url]) => String(url).includes("/stats/detail"))
        .length;
    const before = reads();
    for (const search of ["indexing", "browsable"] as const) {
      vault = { ...vault, search };
      await act(async () => {
        await refreshVaultCollection();
      });
      expect(screen.getByText("41")).toBeInTheDocument();
    }
    expect(reads()).toBe(before);
  });

  it("asks about the pressed section's Vault alone (#867)", async () => {
    const [one, two] = ["One", "Two"].map((name): VaultSummary => ({
      ...unavailableVault(name),
      source: { type: "local", path: `/srv/${name}` },
    }));
    const fetched = mockDetails([one, two], () =>
      jsonResponse(
        { code: "vault_unavailable", message: "Gone.", retryable: true },
        503,
      ),
    );
    renderStats();
    const buttons = await screen.findAllByRole("button", { name: "Try again" });
    fireEvent.click(buttons[1]);

    const posts = () =>
      fetched.mock.calls.filter(([, init]) => init?.method === "POST");
    await waitFor(() => expect(posts()).toHaveLength(1));
    await screen.findAllByRole("button", { name: "Try again" });
    expect(posts().map(([url]) => String(url))).toEqual([
      expect.stringContaining(two.vault_id),
    ]);
  });

  it("only reads again on a demo, whose reader may not ask (#867)", async () => {
    const { sent } = mockFolderWatch(undefined, true);
    renderStats();
    const reads = () =>
      sent.filter((line) => line.includes("/stats/detail")).length;
    const button = await screen.findByRole("button", { name: "Try again" });
    const before = reads();
    fireEvent.click(button);

    await waitFor(() => expect(reads()).toBe(before + 1));
    expect(sent.some((line) => line.startsWith("POST"))).toBe(false);
  });

  it("reads a Vault again when its folder comes back, never showing the raw message", async () => {
    const missing: VaultSummary = {
      ...unavailableVault("Gone"),
      source: { type: "local", path: "/srv/notes" },
      activation_error: {
        code: "vault_path_unavailable",
        message: "Vault path '/srv/notes' is unavailable: (os error 2)",
        retryable: true,
      },
    };
    const back: VaultSummary = {
      ...SECOND,
      vault_id: missing.vault_id,
      name: "Gone",
    };
    const vaults = [FIRST, missing];
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let gone = true;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/stats/detail")) {
          if (!url.includes(missing.vault_id)) {
            return answered(FIRST.vault_id, 41);
          }
          if (!gone) {
            await gate;
            return answered(missing.vault_id, 41);
          }
          return jsonResponse(
            {
              code: "vault_unavailable",
              message:
                "Vault is unavailable: Vault path '/srv/notes' is unavailable: (os error 2)",
              retryable: true,
            },
            503,
          );
        }
        if (url.endsWith("/api/v1/vaults")) {
          return jsonResponse(discoveryResponse(vaults, false));
        }
        return jsonResponse({ data: [], partial: false, participants: [] });
      },
    );
    const { container } = renderStats();
    await screen.findByText(/^Hatchdoor can't find this Vault's folder/);

    const seen: string[] = [];
    const observer = new MutationObserver(() =>
      seen.push(container.textContent ?? ""),
    );
    observer.observe(container, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    gone = false;
    vaults[1] = back;
    await act(async () => {
      await refreshVaultCollection();
    });
    await act(async () => {
      release();
      await gate;
    });

    expect(await screen.findAllByText("41")).toHaveLength(2);
    observer.disconnect();
    expect(seen.join()).not.toMatch(/os error/);
  });

  it("offers no Try again where the server says it cannot help", async () => {
    mockDetails([FIRST, SECOND], (vaultId) =>
      vaultId === SECOND.vault_id
        ? jsonResponse(
            {
              code: "vault_scan_config_invalid",
              message: "Bad pattern.",
              retryable: false,
            },
            500,
          )
        : answered(vaultId, 41),
    );
    renderStats();

    expect(await screen.findByText("Bad pattern.")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Try again" }),
    ).not.toBeInTheDocument();
  });

  it.each([
    ["nothing answered", null],
    ["a proxy answered for the server", 502],
  ])("says so when the Vault list failed: %s", async (_, status) => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (status === null) throw new TypeError("Failed to fetch");
      return new Response("<html>Bad gateway</html>", { status });
    });
    renderStats();

    expect(await screen.findAllByText(AWAY)).toHaveLength(1);
    expect(
      screen.getByRole("button", { name: "Try again" }),
    ).toBeInTheDocument();
  });
});

describe("Notes created reads as a calendar (#298)", () => {
  it("draws the supplied window in order and averages over six months", async () => {
    const { container } = await renderActivity(
      activityWindow([0, 0, 1, 0, 2, 3]),
    );

    const labels = Array.from(
      container.querySelectorAll(".stats-act-month"),
    ).map((node) => node.textContent);
    expect(labels).toEqual(["Apr", "May", "Jun", "Jul", "Aug", "Sep"]);

    // Three of the six months are empty and still hold a column of their own,
    // so the axis stays a timeline rather than a list of months with notes.
    const counts = Array.from(
      container.querySelectorAll(".stats-act-count"),
    ).map((node) => node.textContent);
    expect(counts).toEqual(["0", "0", "1", "0", "2", "3"]);

    expect(screen.getByText("Avg: 1.0 / month")).toBeTruthy();
    expect(screen.getByText(/Peak: Sep · 3 new notes/)).toBeTruthy();
  });

  it("says one new note, not one new notes", async () => {
    await renderActivity(activityWindow([0, 0, 1, 0, 0, 0]));

    expect(screen.getByText(/Peak: Jun · 1 new note$/)).toBeTruthy();
  });

  it("draws finite bars and names no peak for a window nobody wrote in", async () => {
    const { container } = await renderActivity(
      activityWindow([0, 0, 0, 0, 0, 0]),
    );

    const bars = Array.from(
      container.querySelectorAll<HTMLElement>(".stats-act-bar"),
    );
    expect(bars).toHaveLength(6);
    // Scaling against a zero maximum would ask for a NaN height.
    expect(bars.map((bar) => bar.style.height)).toEqual(Array(6).fill("2px"));
    // An empty month is no peak (#844).
    expect(screen.queryByText(/Peak:/)).toBeNull();
    expect(screen.getByText("No new notes in these months")).toBeTruthy();
    expect(screen.getByText("Avg: 0.0 / month")).toBeTruthy();
  });

  it("averages over the window rather than over the bars it received", async () => {
    const { container } = await renderActivity([
      { month: "2026-08", created_count: 6 },
      { month: "2026-09", created_count: 6 },
    ]);

    expect(container.querySelectorAll(".stats-act-col")).toHaveLength(2);
    // Twelve notes over a six-month window is 2.0, not 6.0 over two bars.
    expect(screen.getByText("Avg: 2.0 / month")).toBeTruthy();
  });
});

describe("Notes created says when its dates are estimates (#300)", () => {
  it("names what it counts and shows no notice when every date is sound", async () => {
    await renderActivity(activityWindow([0, 0, 1, 0, 2, 3]));

    expect(screen.getByText("Notes created, last 6 months")).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("says so when a repository's history is incomplete", async () => {
    await renderActivity(activityWindow([0, 0, 1, 0, 2, 3]), ["estimated"]);

    expect(screen.getByRole("status").textContent).toBe(
      "Some dates are estimated: this repository's history is incomplete.",
    );
  });

  it("asks again while history is being read, then drops the notice", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { fetchMock } = await renderActivity(
        activityWindow([0, 0, 1, 0, 2, 3]),
        ["reading", "complete"],
      );
      expect(screen.getByRole("status").textContent).toBe("Reading history…");

      runEffects();
      await vi.advanceTimersByTimeAsync(3000);

      await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
      const detailReads = fetchMock.mock.calls.filter((call) =>
        String(call[0]).includes("/stats/detail"),
      );
      expect(detailReads).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("stops asking again after a bounded number of tries", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { fetchMock } = await renderActivity(
        activityWindow([0, 0, 1, 0, 2, 3]),
        ["reading"],
      );

      // Each retry waits for its fetch to settle before the next is timed, so
      // tick well past the limit; an uncapped poll would keep going. `act`
      // runs the effect that times the next one before the clock moves again.
      runEffects();
      for (let tick = 0; tick < 80; tick += 1) {
        await act(() => vi.advanceTimersByTimeAsync(3000));
      }

      const detailReads = fetchMock.mock.calls.filter((call) =>
        String(call[0]).includes("/stats/detail"),
      );
      // The first read plus twenty retries, and the notice stays up.
      expect(detailReads).toHaveLength(21);
      expect(screen.getByRole("status").textContent).toBe("Reading history…");
    } finally {
      vi.useRealTimers();
    }
  });
});
