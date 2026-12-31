import { useEffect, useState } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { CHANGES_COLLAPSED_KEY } from "./constants";
import { ExplorerPane } from "./ExplorerPane";
import { getStoredUnfoldedVault } from "./vaultAccordion";
import { readSession } from "../features/signing-in/signInApi";
import {
  conflictVault,
  EIGHT_VAULTS,
  healthyVault,
  staleVault,
  syncFailedVault,
  THREE_VAULTS,
  unavailableVault,
} from "../test/fixtures/vaults";
import { fakeSecurity } from "../test/securityServer";
import type {
  ExplorerFolder,
  ModifiedNote,
  RecentNote,
  VaultSummary,
  VaultTree,
} from "../types";

const VAULT_ID = "vault-1";

const TREE: ExplorerFolder = {
  name: "Vault",
  folders: [
    {
      name: "10-topics",
      folders: [],
      notes: [{ vault_id: VAULT_ID, title: "Finance", slug: "finance" }],
    },
  ],
  notes: [{ vault_id: VAULT_ID, title: "Home", slug: "home" }],
};

const RECENT: RecentNote[] = [
  {
    vaultId: VAULT_ID,
    title: "Home",
    slug: "home",
    relativePath: "Home",
    viewedAt: 1,
  },
];

const MODIFIED: ModifiedNote[] = [
  {
    vault_id: VAULT_ID,
    title: "Finance",
    slug: "finance",
    relative_path: "10-topics/Finance",
    mtime_ns: 2,
  },
];

function defaultPaneProps(): Parameters<typeof ExplorerPane>[0] {
  return {
    explorerScrollRef: { current: null },
    drawerOpen: false,
    isMobile: false,
    writeEnabled: true,
    settingsEnabled: true,
    onCreateNoteInFolder: vi.fn(),
    locationPathname: `/v/${VAULT_ID}/n/home`,
    recentNotes: RECENT,
    modifiedNotes: MODIFIED,
    modifiedNotesTotal: MODIFIED.length,
    moreModifiedNotesLinkState: { changedRows: 31, era: "now" },
    modifiedNotesPartial: false,
    modifiedNotesMissingVaults: [],
    modifiedNotesError: null,
    onRetryModifiedNotes: vi.fn(),
    loadingTree: false,
    treeError: null,
    treePartial: false,
    treeMissingVaults: [],
    tree: TREE,
    vaultTrees: [],
    expandedFolders: {},
    recentCollapsed: false,
    onRecentCollapsedChange: vi.fn(),
    onExpandedFoldersChange: vi.fn(),
    onCloseDrawer: vi.fn(),
    onRefreshTree: vi.fn(),
    onScrollTopChange: vi.fn(),
    vaults: [],
    scope: "all" as const,
    onScopeChange: vi.fn(),
    viewingVaultId: undefined,
    vaultNoteCounts: {},
    scopeZoneCollapsed: false,
    onScopeZoneCollapsedChange: vi.fn(),
    scopeFocusRequestId: 0,
    onRestoreScopeFocus: vi.fn(),
  };
}

function renderPane(
  overrides: Partial<Parameters<typeof ExplorerPane>[0]> = {},
) {
  const props = {
    ...defaultPaneProps(),
    ...(overrides.modifiedNotes
      ? { modifiedNotesTotal: overrides.modifiedNotes.length }
      : {}),
    ...overrides,
  };

  render(
    <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
      <ExplorerPane {...props} />
    </MemoryRouter>,
  );

  return props;
}

/** A vault's own tree (#142), grouped rather than merged, as `useVaultTree`
 * now exposes it. Every fixture Vault gets an identically-named top folder
 * so tests can prove per-Vault folder-open memory doesn't leak across it. */
function vaultTreeFor(vault: VaultSummary, folderName = "Journal"): VaultTree {
  return {
    vault_id: vault.vault_id,
    vault_name: vault.name,
    tree: {
      name: vault.name,
      folders: [
        {
          name: folderName,
          folders: [],
          notes: [
            {
              vault_id: vault.vault_id,
              title: `${vault.name} entry`,
              slug: `${vault.vault_id}-entry`,
            },
          ],
        },
      ],
      notes: [],
    },
  };
}

function accordionHeads() {
  // A button, or a link for a Vault with nothing to unfold (#844).
  return Array.from(
    document.querySelectorAll<HTMLElement>(".vault-accordion-head"),
  );
}

/** The accordion head for a given Vault name — never the Scope zone's row of
 * the same name, which renders every enabled Vault right alongside it. */
function headFor(name: string): HTMLElement {
  const head = accordionHeads().find((button) =>
    button.querySelector(".side-label")?.textContent?.includes(name),
  );
  if (!head) {
    throw new Error(`No accordion head found for "${name}"`);
  }
  return head;
}

/** Renders `ExplorerPane` with `scope` and `expandedFolders` as real,
 * round-tripping state — needed for the narrow/widen and per-Vault
 * folder-memory tests, which must observe state ExplorerPane itself owns
 * (`unfoldedVaultId`) surviving a controlled prop change. `vaultTrees` gets a
 * fresh array reference on every scope change too (#147): production
 * `useVaultTree` never reuses a reference across two different scopes' own
 * fetches, and ExplorerPane's own scope-change content-hold logic keys off
 * exactly that signal — a `vaultTrees` prop held constant across a scope
 * change, unlike the real hook, would never look "answered" to it. */
function renderStatefulPane(
  overrides: Partial<Parameters<typeof ExplorerPane>[0]> = {},
) {
  function Wrapper() {
    const initial = { ...defaultPaneProps(), ...overrides };
    const [scope, setScope] = useState(initial.scope);
    const [expandedFolders, setExpandedFolders] = useState(
      initial.expandedFolders,
    );
    const [vaultTrees, setVaultTrees] = useState(initial.vaultTrees);
    useEffect(() => {
      setVaultTrees([...initial.vaultTrees]);
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [scope]);
    return (
      <ExplorerPane
        {...initial}
        scope={scope}
        onScopeChange={setScope}
        expandedFolders={expandedFolders}
        onExpandedFoldersChange={setExpandedFolders}
        vaultTrees={vaultTrees}
      />
    );
  }

  render(
    <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
      <Wrapper />
    </MemoryRouter>,
  );
}

/** Unfolds Changed on disk (#530). The fold is remembered in storage, which
 * outlives a test, so this only clicks when the section is folded. */
function openChanges() {
  const head = screen.getByRole("button", { name: /^Changed on disk/ });
  if (head.getAttribute("aria-expanded") !== "true") {
    fireEvent.click(head);
  }
}

describe("ExplorerPane", () => {
  afterEach(cleanup);

  it("renders every rail destination", () => {
    renderPane();

    expect(screen.getByRole("link", { name: "Stats" })).toHaveAttribute(
      "href",
      "/stats",
    );
    expect(screen.getByRole("link", { name: "Graph" })).toHaveAttribute(
      "href",
      "/graph",
    );
    const settings = screen.getByRole("link", { name: "Settings" });
    expect(settings).toHaveAttribute("href", "/settings");
    expect(settings).toHaveClass("explorer-rail-settings");
    // The rail is destinations only (#530): Changed on disk is a section of
    // the list, and Help sits here on the phone alone.
    expect(
      screen.queryByRole("button", { name: "Recently changed notes" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Help" }),
    ).not.toBeInTheDocument();
  });

  it("marks Settings for an admin with news, and leads to Security", async () => {
    fakeSecurity({
      events: [
        {
          at: "2026-12-29T10:00:00Z",
          what: "admin_made",
          by: "nora",
          person: "ines",
          is_new: true,
        },
      ],
    });
    await act(async () => void (await readSession()));
    renderPane();
    const settings = await screen.findByRole("link", {
      name: "Settings, something new",
    });
    expect(settings).toHaveAttribute("href", "/settings?page=security");
    expect(settings.querySelector(".security-dot")).not.toBeNull();
    vi.restoreAllMocks();
  });

  it("carries Help in the rail on the phone, as its last item (#530)", () => {
    const onToggleHelp = vi.fn();
    renderPane({ isMobile: true, onToggleHelp });

    const items = Array.from(
      document.querySelectorAll<HTMLElement>(
        ".explorer-footer .explorer-rail .explorer-rail-item",
      ),
    );
    expect(items[items.length - 1]).toHaveAccessibleName("Help");
    fireEvent.click(items[items.length - 1]);
    expect(onToggleHelp).toHaveBeenCalledTimes(1);
  });

  it("hides the footer create action when write mode is off", () => {
    renderPane({ writeEnabled: false });

    expect(
      screen.queryByRole("button", { name: "New note" }),
    ).not.toBeInTheDocument();
  });

  it("highlights the active note in the tree but not in recently viewed", () => {
    renderPane();

    // The multi-highlight bug in issue #12 was every list applying this at
    // once. The tree is the single canonical place for it.
    const recent = screen.getByTestId("recent-notes");
    expect(within(recent).getByRole("link", { name: "Home" })).not.toHaveClass(
      "active-note",
    );

    const links = screen.getAllByRole("treeitem", { name: "Home" });
    const active = links.filter((link) =>
      link.className.includes("active-note"),
    );
    expect(active).toHaveLength(1);
  });

  it("unfolds Changed on disk from its own head, folded by default (#530)", () => {
    window.localStorage.removeItem(CHANGES_COLLAPSED_KEY);
    renderPane();

    const region = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(region).queryByRole("link", { name: "Finance" }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^Changed on disk/ }),
    ).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(screen.getByRole("button", { name: /^Changed on disk/ }));

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(panel).getByRole("link", { name: "Finance" }),
    ).toBeInTheDocument();
  });

  it("shows fifteen changed notes and links to the rest (#341, #850)", () => {
    const modifiedNotes: ModifiedNote[] = Array.from(
      { length: 25 },
      (_, index) => ({
        vault_id: VAULT_ID,
        title: `Changed ${index}`,
        slug: `changed-${index}`,
        relative_path: `changed-${index}`,
        mtime_ns: 100 - index,
      }),
    );
    // More are loaded than shown, as when Home's list was grown, and the
    // total counts what neither holds.
    const { onCloseDrawer } = renderPane({
      modifiedNotes,
      modifiedNotesTotal: 162,
    });

    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(within(panel).getAllByRole("listitem")).toHaveLength(15);
    expect(within(panel).getByText("Changed 14")).toBeInTheDocument();
    expect(within(panel).queryByText("Changed 15")).not.toBeInTheDocument();
    expect(within(panel).getByText("162")).toBeInTheDocument();
    const more = within(panel).getByRole("link", { name: "and 147 more" });
    expect(more).toHaveAttribute("href", "/");
    fireEvent.click(more);
    expect(onCloseDrawer).toHaveBeenCalled();
  });
});

/** Scopes a query to the Scope zone alone: with the accordion (#142) also
 * rendered under `all` at more than one Vault, a Vault's name now appears
 * twice on screen by design — once as a Scope zone row, once as an
 * accordion head — so an unscoped query is ambiguous. */
function scopeZone() {
  return within(document.querySelector(".scope-zone") as HTMLElement);
}

describe("ExplorerPane Scope zone", () => {
  afterEach(cleanup);

  it("is absent at one enabled Vault", () => {
    renderPane({ vaults: [THREE_VAULTS[0]] });

    expect(screen.queryByText("Scope")).not.toBeInTheDocument();
  });

  it("keeps the one-Vault Scope zone visible while startup work needs its progress slot (#150)", () => {
    renderPane({
      vaults: [THREE_VAULTS[0]],
      startupProgress: { label: "Indexing 42%", percent: 42, eta: null },
    });

    expect(screen.getByText("Scope")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveAttribute(
      "aria-label",
      "Indexing 42%",
    );
  });

  it("is absent on mobile", () => {
    renderPane({ vaults: THREE_VAULTS, isMobile: true });

    expect(screen.queryByText("Scope")).not.toBeInTheDocument();
  });

  it("renders at zero enabled Vaults, reading All Vaults with no rows beneath it, in neutral ink (#150)", () => {
    renderPane({ vaults: [] });

    expect(screen.getByText("Scope")).toBeInTheDocument();
    const rows = screen
      .getAllByRole("radio")
      .filter((button) => button.className.includes("scope-row"));
    expect(
      rows.map((row) => row.querySelector(".scope-row-label")?.textContent),
    ).toEqual(["All Vaults"]);
    // Neutral ink: the All Vaults row's slot reads a plain "0" count, not a
    // shortfall badge.
    expect(
      scopeZone().getByRole("radio", { name: /^All Vaults/ }),
    ).toHaveTextContent("0");
    cleanup();

    // Same neutral ink collapsed, where the head itself names the scope.
    renderPane({ vaults: [], scopeZoneCollapsed: true });
    const head = document.querySelector(".scope-zone-head") as HTMLElement;
    expect(within(head).getByText("All Vaults")).toHaveClass(
      "scope-zone-current",
    );
    expect(within(head).getByText("All Vaults").className).not.toMatch(
      /vault-tier-/,
    );
  });

  it("renders identically for a brand-new install and a just-emptied instance (#150)", () => {
    renderPane({ vaults: [] });
    const freshHtml = document.querySelector(".scope-zone")?.outerHTML;
    cleanup();

    renderPane({ vaults: [] });
    expect(document.querySelector(".scope-zone")?.outerHTML).toBe(freshHtml);
  });

  it("shows the shrunk startup gate's progress in its own slot instead of the aggregate (#150)", () => {
    renderPane({
      vaults: THREE_VAULTS,
      startupProgress: { label: "Indexing 42%", percent: 42, eta: null },
    });

    expect(
      scopeZone().getByRole("radio", { name: /^All Vaults/ }),
    ).toHaveTextContent("42%");
    cleanup();

    renderPane({
      vaults: THREE_VAULTS,
      scopeZoneCollapsed: true,
      startupProgress: { label: "Indexing 42%", percent: 42, eta: null },
    });
    const head = document.querySelector(".scope-zone-head") as HTMLElement;
    expect(within(head).getByRole("status")).toHaveAttribute(
      "aria-label",
      "Indexing 42%",
    );
    expect(within(head).getByText("42%")).toBeInTheDocument();
  });

  it("alternates the startup slot between the percent and the time left", () => {
    vi.useFakeTimers();
    try {
      renderPane({
        vaults: THREE_VAULTS,
        startupProgress: {
          label: "Indexing 42%, 3m left",
          percent: 42,
          eta: "3m left",
        },
      });

      const slot = scopeZone().getByRole("radio", { name: /^All Vaults/ });
      expect(slot).toHaveTextContent("42%");
      act(() => {
        vi.advanceTimersByTime(3_000);
      });
      expect(slot).toHaveTextContent("3m left");
      act(() => {
        vi.advanceTimersByTime(3_000);
      });
      expect(slot).toHaveTextContent("42%");
    } finally {
      vi.useRealTimers();
    }
  });

  it("holds on the percent while no time estimate exists", () => {
    vi.useFakeTimers();
    try {
      renderPane({
        vaults: THREE_VAULTS,
        startupProgress: { label: "Indexing 42%", percent: 42, eta: null },
      });

      const slot = scopeZone().getByRole("radio", { name: /^All Vaults/ });
      act(() => {
        vi.advanceTimersByTime(9_000);
      });
      expect(slot).toHaveTextContent("42%");
    } finally {
      vi.useRealTimers();
    }
  });

  it("lists All Vaults plus every enabled Vault in Vault-management order", () => {
    renderPane({ vaults: THREE_VAULTS });

    const rows = screen
      .getAllByRole("radio")
      .filter((button) => button.className.includes("scope-row"));
    expect(
      rows.map((row) => row.querySelector(".scope-row-label")?.textContent),
    ).toEqual(["All Vaults", "Alpha", "Beta", "Gamma"]);
  });

  it("gives the current scope the active treatment", () => {
    renderPane({ vaults: THREE_VAULTS, scope: THREE_VAULTS[1].vault_id });

    const selected = screen.getByRole("radio", { name: /^Beta/ });
    expect(selected).toHaveClass("is-selected");
    expect(screen.getByRole("radio", { name: /^All Vaults/ })).not.toHaveClass(
      "is-selected",
    );
  });

  it("picking a row changes scope and nothing else", () => {
    const onScopeChange = vi.fn();
    renderPane({ vaults: THREE_VAULTS, onScopeChange });

    fireEvent.click(scopeZone().getByRole("radio", { name: /^Beta/ }));

    expect(onScopeChange).toHaveBeenCalledExactlyOnceWith(
      THREE_VAULTS[1].vault_id,
    );
  });

  it("folds and unfolds, calling back with the next collapsed state", () => {
    const onScopeZoneCollapsedChange = vi.fn();
    renderPane({ vaults: THREE_VAULTS, onScopeZoneCollapsedChange });

    fireEvent.click(screen.getByRole("button", { name: /Scope/ }));

    expect(onScopeZoneCollapsedChange).toHaveBeenCalledExactlyOnceWith(true);
  });

  it("defaults to expanded", () => {
    renderPane({ vaults: THREE_VAULTS });

    expect(screen.getByRole("button", { name: /Scope/ })).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    expect(screen.getByRole("radio", { name: /^All Vaults/ })).toBeVisible();
  });

  it("collapsed head names the current scope in place of the count", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[1].vault_id,
      scopeZoneCollapsed: true,
    });

    const head = screen.getByRole("button", { name: /Scope/ });
    expect(head).toHaveTextContent("Beta");
    expect(
      screen.queryByRole("radio", { name: "All Vaults" }),
    ).not.toBeInTheDocument();
  });

  it("marks the open note's Vault with the viewing marker when expanded", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: "all",
      viewingVaultId: THREE_VAULTS[2].vault_id,
    });

    const row = scopeZone().getByRole("radio", { name: /Gamma/ });
    expect(within(row).getByText("viewing")).toBeInTheDocument();
  });

  it("names the viewed Vault on a second line when collapsed, even when it is also the selected scope", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[2].vault_id,
      viewingVaultId: THREE_VAULTS[2].vault_id,
      scopeZoneCollapsed: true,
    });

    expect(screen.getByText("viewing Gamma")).toBeInTheDocument();
  });

  it("does not show a viewing line when no note is open", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scopeZoneCollapsed: true,
      viewingVaultId: undefined,
    });

    expect(screen.queryByText(/^viewing /)).not.toBeInTheDocument();
  });

  it("wires each row's note count from vaultNoteCounts (#139)", () => {
    // THREE_VAULTS[0] (Alpha) is the fixture set's healthy Vault; Beta is
    // indexing and Gamma is stale, so only Alpha's row shows a count.
    renderPane({
      vaults: THREE_VAULTS,
      vaultNoteCounts: { [THREE_VAULTS[0].vault_id]: 42 },
    });

    const row = scopeZone().getByRole("radio", { name: /^Alpha/ });
    expect(within(row).getByText("42")).toBeInTheDocument();
  });

  it("wires a Vault's condition word into its row from live status fields", () => {
    renderPane({
      vaults: [
        THREE_VAULTS[0],
        { ...THREE_VAULTS[1], activation: "unavailable" as const },
        THREE_VAULTS[2],
      ],
    });

    const row = scopeZone().getByRole("radio", { name: /^Beta/ });
    expect(within(row).getByText("unavailable")).toHaveClass(
      "vault-tier-error",
    );
  });

  it("clamps a Vault row's condition to the amber tier in demo mode (#152)", () => {
    renderPane({
      vaults: [
        THREE_VAULTS[0],
        { ...THREE_VAULTS[1], activation: "unavailable" as const },
        THREE_VAULTS[2],
      ],
      demoMode: true,
    });

    const row = scopeZone().getByRole("radio", { name: /^Beta/ });
    const slot = within(row).getByText("unavailable");
    expect(slot).toHaveClass("vault-tier-warn");
    expect(slot).not.toHaveClass("vault-tier-error");
  });

  it("gives the collapsed head the worst ink present and the same aggregate as the All Vaults row", () => {
    renderPane({
      vaults: [
        THREE_VAULTS[0],
        { ...THREE_VAULTS[1], activation: "unavailable" as const },
        THREE_VAULTS[2],
      ],
      scopeZoneCollapsed: true,
    });

    const head = screen.getByRole("button", { name: /Scope/ });
    expect(within(head).getByText("All Vaults")).toHaveClass(
      "vault-tier-error",
    );
    // The folded head has no room for the word (#530): the compact reading,
    // with the full sentence as its name.
    const slot = head.querySelector(".vault-slot-shortfall")!;
    expect(slot).toHaveTextContent("1 of 3 answering");
    expect(slot.querySelector(".visually-hidden")).toHaveTextContent(
      "answering",
    );
  });

  it("clamps the collapsed head's aggregate to the amber tier in demo mode (#152)", () => {
    renderPane({
      vaults: [
        THREE_VAULTS[0],
        { ...THREE_VAULTS[1], activation: "unavailable" as const },
        THREE_VAULTS[2],
      ],
      scopeZoneCollapsed: true,
      demoMode: true,
    });

    const head = screen.getByRole("button", { name: /Scope/ });
    const current = within(head).getByText("All Vaults");
    expect(current).toHaveClass("vault-tier-warn");
    expect(current).not.toHaveClass("vault-tier-error");
  });

  it("carries a `V` keycap after the label, hidden from the accessibility tree", () => {
    renderPane({ vaults: THREE_VAULTS });

    const keycap = document.querySelector(".scope-zone-keycap");
    expect(keycap).toHaveTextContent("V");
    expect(keycap).toHaveAttribute("aria-hidden", "true");
  });

  it("is a pick-exactly-one radiogroup — one tab stop for the whole group", () => {
    renderPane({ vaults: THREE_VAULTS, scope: THREE_VAULTS[1].vault_id });

    const rows = scopeZone().getAllByRole("radio");
    expect(rows.map((row) => row.getAttribute("tabindex"))).toEqual([
      "-1",
      "-1",
      "0",
      "-1",
    ]);
    expect(rows[2]).toHaveAttribute("aria-checked", "true");
  });

  it("moves focus between rows with the arrow keys", () => {
    renderPane({ vaults: THREE_VAULTS });

    const allVaultsRow = scopeZone().getByRole("radio", {
      name: /^All Vaults/,
    });
    allVaultsRow.focus();

    fireEvent.keyDown(allVaultsRow, { key: "ArrowDown" });
    const alphaRow = scopeZone().getByRole("radio", { name: /^Alpha/ });
    expect(alphaRow).toHaveFocus();

    fireEvent.keyDown(alphaRow, { key: "ArrowUp" });
    expect(allVaultsRow).toHaveFocus();
  });

  it("wraps from the last row back to the first", () => {
    renderPane({ vaults: THREE_VAULTS });

    const gammaRow = scopeZone().getByRole("radio", { name: /^Gamma/ });
    gammaRow.focus();

    fireEvent.keyDown(gammaRow, { key: "ArrowDown" });
    expect(
      scopeZone().getByRole("radio", { name: /^All Vaults/ }),
    ).toHaveFocus();
  });

  it("Escape on a row asks the shell to restore focus to where `v` was pressed", () => {
    const onRestoreScopeFocus = vi.fn();
    renderPane({ vaults: THREE_VAULTS, onRestoreScopeFocus });

    const allVaultsRow = scopeZone().getByRole("radio", {
      name: /^All Vaults/,
    });
    allVaultsRow.focus();
    fireEvent.keyDown(allVaultsRow, { key: "Escape" });

    expect(onRestoreScopeFocus).toHaveBeenCalledTimes(1);
  });

  it("a bumped scopeFocusRequestId focuses the current row", () => {
    const props = {
      ...defaultPaneProps(),
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[1].vault_id,
      scopeFocusRequestId: 0,
    };
    const { rerender } = render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <ExplorerPane {...props} />
      </MemoryRouter>,
    );

    rerender(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <ExplorerPane {...props} scopeFocusRequestId={1} />
      </MemoryRouter>,
    );

    expect(scopeZone().getByRole("radio", { name: /^Beta/ })).toHaveFocus();
  });
});

describe("Vault provenance on Recently viewed and Changed on disk (#140)", () => {
  afterEach(cleanup);

  const recentAcrossVaults: RecentNote[] = [
    {
      vaultId: THREE_VAULTS[1].vault_id,
      title: "Beta note",
      slug: "beta-note",
      relativePath: "Beta note",
      viewedAt: 1,
    },
  ];

  const modifiedAcrossVaults: ModifiedNote[] = [
    {
      vault_id: THREE_VAULTS[2].vault_id,
      title: "Gamma note",
      slug: "gamma-note",
      relative_path: "Gamma note",
      mtime_ns: 1,
    },
  ];

  it("shows the Vault prefix on Recently viewed when scope is all and multiple Vaults are enabled", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: "all",
      recentNotes: recentAcrossVaults,
    });

    const recent = screen.getByTestId("recent-notes");
    expect(within(recent).getByText("Beta")).toBeInTheDocument();
  });

  it("drops a Recently viewed note whose Vault has left the collection", () => {
    const departed: RecentNote[] = [
      ...recentAcrossVaults,
      {
        vaultId: "11111111-1111-4111-8111-111111111111",
        title: "Orphaned note",
        slug: "orphaned-note",
        relativePath: "Orphaned note",
        viewedAt: 2,
      },
    ];

    renderPane({ vaults: THREE_VAULTS, scope: "all", recentNotes: departed });

    const recent = screen.getByTestId("recent-notes");
    // Its link would resolve to "Vault definition was not found", and with no
    // Vault to name it the prefix fell back to the raw UUID.
    expect(within(recent).queryByText("Orphaned note")).not.toBeInTheDocument();
    expect(
      within(recent).queryByText(/11111111-1111-4111-8111-111111111111/),
    ).not.toBeInTheDocument();
    expect(within(recent).getByText("Beta note")).toBeInTheDocument();
  });

  it("keeps the Vault prefix on Recently viewed once scope is narrowed, since the history still spans Vaults (#334)", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[0].vault_id,
      recentNotes: recentAcrossVaults,
    });

    const recent = screen.getByTestId("recent-notes");
    expect(within(recent).getByText("Beta")).toBeInTheDocument();
  });

  it("keys Recently viewed rows by Vault plus slug, so two Vaults' same-slug notes each keep their own row (#334)", () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const twins: RecentNote[] = [THREE_VAULTS[0], THREE_VAULTS[1]].map(
      (vault, index) => ({
        vaultId: vault.vault_id,
        title: `${vault.name} index`,
        slug: "index",
        relativePath: "index",
        viewedAt: index,
      }),
    );

    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[0].vault_id,
      recentNotes: twins,
    });

    const links = within(screen.getByTestId("recent-notes")).getAllByRole(
      "link",
    );
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      `/v/${THREE_VAULTS[0].vault_id}/n/index`,
      `/v/${THREE_VAULTS[1].vault_id}/n/index`,
    ]);
    expect(links[1]).toHaveTextContent("Beta");
    expect(
      errorSpy.mock.calls.some((call) => String(call[0]).includes("same key")),
    ).toBe(false);
    errorSpy.mockRestore();
  });

  it("hides the Vault prefix on Recently viewed at one enabled Vault", () => {
    renderPane({
      vaults: [THREE_VAULTS[1]],
      scope: "all",
      recentNotes: recentAcrossVaults,
    });

    const recent = screen.getByTestId("recent-notes");
    expect(within(recent).queryByText("Beta")).not.toBeInTheDocument();
  });

  it("shows the Vault prefix on Changed on disk when scope is all and multiple Vaults are enabled", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: "all",
      modifiedNotes: modifiedAcrossVaults,
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(within(panel).getByText("Gamma")).toBeInTheDocument();
  });

  it("hides the Vault prefix on Changed on disk once scope is narrowed", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[2].vault_id,
      modifiedNotes: modifiedAcrossVaults,
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(within(panel).queryByText("Gamma")).not.toBeInTheDocument();
  });
});

describe("Changed on disk tells the truth about a partial read (#141)", () => {
  afterEach(cleanup);

  it("names only the missing Vaults in a trailing warn-ink line, at three Vaults, without changing ranking", () => {
    const missing = [THREE_VAULTS[2].name];
    renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: MODIFIED,
      modifiedNotesPartial: true,
      modifiedNotesMissingVaults: missing,
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(panel).getByText(`${missing[0]} did not answer.`),
    ).toHaveClass("explorer-changes-partial");
    // The note row itself is still there, in the API's own order.
    expect(
      within(panel).getByRole("link", { name: /Finance/ }),
    ).toBeInTheDocument();
  });

  it("names every missing Vault in a trailing line, at eight Vaults", () => {
    const missing = EIGHT_VAULTS.slice(6).map((vault) => vault.name);
    renderPane({
      vaults: EIGHT_VAULTS,
      modifiedNotes: MODIFIED,
      modifiedNotesPartial: true,
      modifiedNotesMissingVaults: missing,
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(panel).getByText(
        `${missing[0]} and ${missing[1]} did not answer.`,
      ),
    ).toBeInTheDocument();
  });

  it("replaces the empty state with the documented error block when nothing is usable", () => {
    const missing = [THREE_VAULTS[0].name, THREE_VAULTS[1].name];
    renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: [],
      modifiedNotesPartial: true,
      modifiedNotesMissingVaults: missing,
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(panel).queryByText("Nothing has changed on disk yet."),
    ).not.toBeInTheDocument();
    expect(document.querySelector(".state-block.error")).not.toBeNull();
    expect(
      within(panel).getByText(
        `${missing[0]} and ${missing[1]} did not answer.`,
      ),
    ).toBeInTheDocument();
  });

  // A stale Vault answered from its previous index generation; its own
  // status line already says "stale" (#585).
  it("shows the plain empty state, not the error block, when the only non-fresh Vault is stale", () => {
    renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: [],
      modifiedNotesPartial: true,
      modifiedNotesMissingVaults: [],
    });
    openChanges();

    expect(document.querySelector(".state-block.error")).toBeNull();
    expect(
      screen.getByText("Nothing has changed on disk yet."),
    ).toBeInTheDocument();
  });

  it("adds no trailing partial line under the rows when the only non-fresh Vault is stale", () => {
    renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: MODIFIED,
      modifiedNotesPartial: true,
      modifiedNotesMissingVaults: [],
    });
    openChanges();

    expect(document.querySelector(".explorer-changes-partial")).toBeNull();
  });

  it("shows the plain empty state, not the error block, when the read is not partial", () => {
    renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: [],
      modifiedNotesPartial: false,
      modifiedNotesMissingVaults: [],
    });
    openChanges();

    expect(document.querySelector(".state-block.error")).toBeNull();
    expect(
      screen.getByText("Nothing has changed on disk yet."),
    ).toBeInTheDocument();
  });
});

describe("ExplorerPane accordion (#142)", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => {
    cleanup();
    localStorage.clear();
  });

  it("shows every Vault a one-line head in Vault-management order, and exactly one tree", () => {
    const vaultTrees = EIGHT_VAULTS.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults: EIGHT_VAULTS,
      vaultTrees,
      scope: "all",
      locationPathname: `/v/${EIGHT_VAULTS[0].vault_id}/n/x`,
    });

    const heads = accordionHeads();
    expect(
      heads.map((head) => head.querySelector(".side-label")?.textContent),
    ).toEqual(EIGHT_VAULTS.map((vault) => vault.name));
    expect(
      heads.filter((head) => head.getAttribute("data-open") === "true"),
    ).toHaveLength(1);
    expect(
      document.querySelectorAll(".explorer-nav > .tree.root-tree"),
    ).toHaveLength(1);
  });

  it("carries the Vault name and the count-or-condition slot on each head", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      vaultNoteCounts: { [THREE_VAULTS[0].vault_id]: 7 },
      scope: "all",
      locationPathname: "/",
    });

    expect(within(headFor("Alpha")).getByText("7")).toBeInTheDocument();
    expect(within(headFor("Gamma")).getByText("stale")).toBeInTheDocument();
  });

  it("unfolding a head never calls onScopeChange", () => {
    const onScopeChange = vi.fn();
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      onScopeChange,
      locationPathname: "/",
    });

    fireEvent.click(accordionHeads()[1]);

    expect(onScopeChange).not.toHaveBeenCalled();
  });

  it("clicking a head unfolds it and folds whichever was open", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      locationPathname: `/v/${THREE_VAULTS[0].vault_id}/n/x`,
    });

    expect(accordionHeads()[0]).toHaveAttribute("data-open", "true");

    fireEvent.click(accordionHeads()[2]);

    const heads = accordionHeads();
    expect(heads[0]).toHaveAttribute("data-open", "false");
    expect(heads[2]).toHaveAttribute("data-open", "true");
    expect(
      document.querySelectorAll(".explorer-nav > .tree.root-tree"),
    ).toHaveLength(1);
  });

  it("clicking the unfolded head folds it, leaving no Vault unfolded", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      locationPathname: `/v/${THREE_VAULTS[0].vault_id}/n/x`,
    });

    expect(accordionHeads()[0]).toHaveAttribute("data-open", "true");

    fireEvent.click(accordionHeads()[0]);

    for (const head of accordionHeads()) {
      expect(head).toHaveAttribute("data-open", "false");
    }
    expect(
      document.querySelectorAll(".explorer-nav > .tree.root-tree"),
    ).toHaveLength(0);
    // The folded state is the remembered one, so a reload keeps it.
    expect(getStoredUnfoldedVault()).toBeNull();
  });

  it("sends an unavailable Vault's head to that Vault's Settings page (#844)", () => {
    const down = unavailableVault("Down");
    const vaults = [THREE_VAULTS[0], down, THREE_VAULTS[2]];
    const vaultTrees = vaults.map((vault) => vaultTreeFor(vault));
    renderPane({ vaults, vaultTrees, scope: "all", locationPathname: "/" });

    const head = headFor("Down");
    expect(head.tagName).toBe("A");
    expect(head).toHaveAttribute("href", `/settings?vault=${down.vault_id}`);
    expect(head).not.toHaveAttribute("aria-disabled");
  });

  it("marks an unavailable Vault's head aria-disabled where there is no Settings page, and refuses to unfold it", () => {
    const vaults = [THREE_VAULTS[0], unavailableVault("Down"), THREE_VAULTS[2]];
    const vaultTrees = vaults.map((vault) => vaultTreeFor(vault));
    renderPane({
      vaults,
      vaultTrees,
      scope: "all",
      locationPathname: "/",
      settingsEnabled: false,
    });

    const head = headFor("Down");
    expect(head).toHaveAttribute("aria-disabled", "true");

    fireEvent.click(head);

    expect(head).toHaveAttribute("data-open", "false");
    expect(
      document.querySelectorAll(".explorer-nav > .tree.root-tree"),
    ).toHaveLength(0);
  });

  describe("landing defaults", () => {
    it("unfolds the open note's own Vault", () => {
      const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
      renderPane({
        vaults: THREE_VAULTS,
        vaultTrees,
        scope: "all",
        locationPathname: `/v/${THREE_VAULTS[2].vault_id}/n/some-note`,
      });

      expect(headFor("Gamma")).toHaveAttribute("data-open", "true");
    });

    it("falls back to the last persisted Vault when landing at the root with no note open", () => {
      localStorage.setItem(
        "hatchdoor.lastUnfoldedVault",
        THREE_VAULTS[1].vault_id,
      );
      const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
      renderPane({
        vaults: THREE_VAULTS,
        vaultTrees,
        scope: "all",
        locationPathname: "/",
      });

      expect(headFor("Beta")).toHaveAttribute("data-open", "true");
    });

    it("unfolds nothing when landing at the root with neither a note nor a persisted Vault", () => {
      const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
      renderPane({
        vaults: THREE_VAULTS,
        vaultTrees,
        scope: "all",
        locationPathname: "/",
      });

      expect(
        accordionHeads().every(
          (head) => head.getAttribute("data-open") === "false",
        ),
      ).toBe(true);
      expect(
        document.querySelectorAll(".explorer-nav > .tree.root-tree"),
      ).toHaveLength(0);
    });
  });

  it("remembers folder-open state per Vault across unfolding another Vault and back", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderStatefulPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      locationPathname: `/v/${THREE_VAULTS[0].vault_id}/n/x`,
    });

    // Alpha starts unfolded; open its "Journal" folder.
    fireEvent.click(screen.getByTitle("Journal"));
    expect(screen.getByTitle("Journal")).toHaveAttribute(
      "aria-expanded",
      "true",
    );

    // Switch to Gamma, whose own "Journal" starts closed (not shared).
    fireEvent.click(accordionHeads()[2]);
    expect(screen.getByTitle("Journal")).toHaveAttribute(
      "aria-expanded",
      "false",
    );

    // Back to Alpha: its folder is still open.
    fireEvent.click(accordionHeads()[0]);
    expect(screen.getByTitle("Journal")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
  });

  it("opens nested folders three deep inside an unfolded Vault and keeps them open across unfolding another Vault (#305)", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => {
      const entry = vaultTreeFor(vault);
      entry.tree.folders[0].folders = [
        {
          name: "Hosts",
          folders: [
            {
              name: "Rack",
              folders: [],
              notes: [
                {
                  vault_id: vault.vault_id,
                  title: `${vault.name} rack`,
                  slug: `${vault.vault_id}-rack`,
                },
              ],
            },
          ],
          notes: [
            {
              vault_id: vault.vault_id,
              title: `${vault.name} host`,
              slug: `${vault.vault_id}-host`,
            },
          ],
        },
      ];
      return entry;
    });
    renderStatefulPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      locationPathname: `/v/${THREE_VAULTS[0].vault_id}/n/x`,
    });

    // Alpha starts unfolded.
    fireEvent.click(screen.getByTitle("Journal"));
    fireEvent.click(screen.getByTitle("Journal/Hosts"));
    fireEvent.click(screen.getByTitle("Journal/Hosts/Rack"));
    expect(screen.getByText("Alpha host")).toBeInTheDocument();
    expect(screen.getByText("Alpha rack")).toBeInTheDocument();

    fireEvent.click(headFor("Gamma"));
    fireEvent.click(headFor("Alpha"));

    expect(screen.getByTitle("Journal/Hosts")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    expect(screen.getByText("Alpha rack")).toBeInTheDocument();
  });

  it("shows the open note's folders without saving them, and saves the reader's close under the Vault's key (#365)", async () => {
    const alpha = THREE_VAULTS[0];
    const vaultTrees = THREE_VAULTS.map((vault) => {
      const entry = vaultTreeFor(vault);
      entry.tree.folders[0].folders = [
        {
          name: "Hosts",
          folders: [],
          notes: [
            {
              vault_id: vault.vault_id,
              title: `${vault.name} host`,
              slug: `${vault.vault_id}-host`,
            },
          ],
        },
      ];
      return entry;
    });
    let record: Record<string, boolean> = {};
    function Wrapper({ path }: { path: string }) {
      const [expandedFolders, setExpandedFolders] = useState<
        Record<string, boolean>
      >({});
      record = expandedFolders;
      return (
        <ExplorerPane
          {...defaultPaneProps()}
          vaults={THREE_VAULTS}
          vaultTrees={vaultTrees}
          scope="all"
          locationPathname={path}
          expandedFolders={expandedFolders}
          onExpandedFoldersChange={setExpandedFolders}
        />
      );
    }
    const at = (slug: string) => (
      <MemoryRouter>
        <Wrapper path={`/v/${alpha.vault_id}/n/${slug}`} />
      </MemoryRouter>
    );
    const settle = () =>
      act(() => new Promise((resolve) => setTimeout(resolve, 0)));
    const isOpen = (path: string) =>
      screen.getByTitle(path).getAttribute("aria-expanded") === "true";

    const { rerender } = render(at(`${alpha.vault_id}-host`));
    await settle();

    expect(isOpen("Journal")).toBe(true);
    expect(isOpen("Journal/Hosts")).toBe(true);
    expect(record).toEqual({});

    fireEvent.click(screen.getByTitle("Journal/Hosts"));
    await settle();
    rerender(at(`${alpha.vault_id}-host`));
    await settle();

    expect(isOpen("Journal/Hosts")).toBe(false);
    expect(record).toEqual({
      [`${alpha.vault_id}\u0001Journal/Hosts`]: false,
    });

    rerender(at(`${alpha.vault_id}-entry`));
    await settle();

    expect(isOpen("Journal")).toBe(true);
    expect(isOpen("Journal/Hosts")).toBe(false);
    expect(record).toEqual({
      [`${alpha.vault_id}\u0001Journal/Hosts`]: false,
    });
  });

  it("narrowing to one Vault renders exactly today's explorer, with the count-or-condition slot on the Notes head", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[1].vault_id,
      vaultNoteCounts: { [THREE_VAULTS[1].vault_id]: 12 },
      tree: TREE,
    });

    expect(accordionHeads()).toHaveLength(0);
    const notesHead = screen.getByText("Notes").closest(".side-head");
    expect(notesHead).not.toBeNull();
    // Beta is indexing in the THREE_VAULTS fixture set, so its slot shows the
    // indexing placeholder rather than a plain count.
    expect(notesHead?.querySelector(".vault-slot-indexing")).not.toBeNull();
  });

  it("widening restores the accordion with the Vault just left unfolded", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    renderStatefulPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: THREE_VAULTS[2].vault_id,
      locationPathname: "/",
    });

    fireEvent.click(scopeZone().getByRole("radio", { name: /^All Vaults/ }));

    expect(headFor("Gamma")).toHaveAttribute("data-open", "true");
  });
});

describe("ExplorerPane scope-change motion (#147)", () => {
  const OTHER_TREE: ExplorerFolder = {
    name: "Vault",
    folders: [],
    notes: [{ vault_id: VAULT_ID, title: "Narrowed note", slug: "narrowed" }],
  };

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  function renderPaneStateful(
    overrides: Partial<Parameters<typeof ExplorerPane>[0]> = {},
  ) {
    const props = { ...defaultPaneProps(), ...overrides };
    const { rerender } = render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
        <ExplorerPane {...props} />
      </MemoryRouter>,
    );
    return (next: Partial<Parameters<typeof ExplorerPane>[0]>) => {
      Object.assign(props, next);
      rerender(
        <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/home`]}>
          <ExplorerPane {...props} />
        </MemoryRouter>,
      );
    };
  }

  it("holds the outgoing tree on screen with no skeleton before the 200ms hold elapses", () => {
    const rerenderWith = renderPaneStateful({ loadingTree: false, tree: TREE });

    rerenderWith({ loadingTree: true });

    // "10-topics" is unique to the folder tree — unlike "Home", which also
    // appears in the always-rendered Recently viewed list. The folder rather
    // than the note inside it: a collapsed folder renders no children.
    expect(screen.getByText("10-topics")).toBeInTheDocument();
    expect(document.querySelector(".skeleton-list")).toBeNull();

    act(() => {
      vi.advanceTimersByTime(199);
    });

    expect(screen.getByText("10-topics")).toBeInTheDocument();
    expect(document.querySelector(".skeleton-list")).toBeNull();
  });

  it("gives way to the skeleton, replacing the outgoing tree, once the hold elapses", () => {
    const rerenderWith = renderPaneStateful({ loadingTree: false, tree: TREE });
    rerenderWith({ loadingTree: true });

    act(() => {
      vi.advanceTimersByTime(200);
    });

    expect(document.querySelector(".skeleton-list")).not.toBeNull();
    expect(screen.queryByText("10-topics")).not.toBeInTheDocument();
  });

  it("swaps straight to the narrowed answer with no skeleton flash once it lands", () => {
    const rerenderWith = renderPaneStateful({ loadingTree: false, tree: TREE });
    rerenderWith({ loadingTree: true });
    rerenderWith({ loadingTree: false, tree: OTHER_TREE });

    expect(document.querySelector(".skeleton-list")).toBeNull();
    expect(screen.getByText("Narrowed note")).toBeInTheDocument();
  });

  it("never shows the empty/error state while a scope change is in flight", () => {
    const rerenderWith = renderPaneStateful({
      loadingTree: false,
      tree: null,
      treeError: "Vault unavailable",
    });

    expect(screen.getByText("Explorer Unavailable")).toBeInTheDocument();

    rerenderWith({ loadingTree: true });

    expect(screen.queryByText("Explorer Unavailable")).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(200);
    });

    // Still nothing to say yet — the skeleton is on screen, not a stale
    // error and not an empty state pretending to be an answer.
    expect(screen.queryByText("Explorer Unavailable")).not.toBeInTheDocument();
    expect(document.querySelector(".skeleton-list")).not.toBeNull();
  });

  it("shows the skeleton immediately on a cold mount — there is no prior content to hold", () => {
    renderPaneStateful({ loadingTree: true, tree: null });

    // No 200ms wait: a first load has nothing to hold, so it keeps the
    // pre-#147 immediate skeleton rather than a silent blank pause.
    expect(document.querySelector(".skeleton-list")).not.toBeNull();
  });

  it("holds the outgoing accordion untouched — never pairs the narrowed Vault's header with the stale all-Vaults tree", () => {
    const vaultTrees = THREE_VAULTS.map((vault) => vaultTreeFor(vault));
    const target = THREE_VAULTS[1];
    const rerenderWith = renderPaneStateful({
      scope: "all",
      vaults: THREE_VAULTS,
      vaultTrees,
      tree: TREE,
      loadingTree: false,
    });

    expect(accordionHeads().length).toBeGreaterThan(0);

    // The user narrows to Beta. `scope` and the Scope zone update at once;
    // the fetch is in flight but `tree`/`vaultTrees` haven't landed yet.
    rerenderWith({ scope: target.vault_id, loadingTree: true });

    // Still the outgoing accordion, not Beta's slot header stapled onto
    // still-merged all-Vaults data.
    expect(accordionHeads().length).toBeGreaterThan(0);
    expect(document.querySelector(".vault-accordion-head")).not.toBeNull();

    // The narrowed answer lands.
    const narrowedTree = vaultTreeFor(target).tree;
    rerenderWith({
      loadingTree: false,
      tree: narrowedTree,
      vaultTrees: [vaultTreeFor(target)],
    });

    expect(document.querySelector(".vault-accordion-head")).toBeNull();
    expect(accordionHeads()).toHaveLength(0);
  });
});

describe("ExplorerPane folder subtrees", () => {
  afterEach(cleanup);

  /** "10-topics" holds "Finance"; the Vault root holds "Home". A folder opens
   * when it is on the active note's path, so the route decides which of the
   * two is expanded without reaching for the persisted expansion map. */
  function renderAt(slug: string) {
    render(
      <MemoryRouter initialEntries={[`/v/${VAULT_ID}/n/${slug}`]}>
        <ExplorerPane
          {...defaultPaneProps()}
          tree={TREE}
          locationPathname={`/v/${VAULT_ID}/n/${slug}`}
        />
      </MemoryRouter>,
    );
  }

  it("renders nothing inside a closed folder", () => {
    renderAt("home");

    expect(screen.getByText("10-topics")).toBeInTheDocument();
    expect(
      screen.queryByRole("treeitem", { name: "Finance" }),
    ).not.toBeInTheDocument();
  });

  it("renders the notes of the folder holding the active note", () => {
    renderAt("finance");

    expect(
      screen.getByRole("treeitem", { name: "Finance" }),
    ).toBeInTheDocument();
  });
});

describe("Changed on disk tells a failed read apart from a quiet one (#334)", () => {
  afterEach(cleanup);

  it("renders a failed recent read as a failure with Retry, never as nothing has changed", () => {
    const props = renderPane({
      vaults: THREE_VAULTS,
      modifiedNotes: [],
      modifiedNotesError: "Request timed out",
    });
    openChanges();

    const panel = screen.getByRole("region", {
      name: "Recently changed notes",
    });
    expect(
      within(panel).queryByText("Nothing has changed on disk yet."),
    ).not.toBeInTheDocument();
    expect(within(panel).getByText("Could Not Load")).toBeInTheDocument();
    expect(within(panel).getByText("Request timed out")).toBeInTheDocument();
    fireEvent.click(within(panel).getByRole("button", { name: "Retry" }));
    expect(props.onRetryModifiedNotes).toHaveBeenCalledTimes(1);
  });
});

describe("Explorer tree tells the truth about a partial read (#334)", () => {
  afterEach(cleanup);

  it("offers Try again under a tree that could not be read (#845)", () => {
    const props = renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[0].vault_id,
      tree: null,
      treeError: "Could not reach the Hatchdoor server.",
    });

    expect(
      screen.getByText("Could not reach the Hatchdoor server."),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(props.onRefreshTree).toHaveBeenCalledTimes(1);
  });

  it("names the Vaults the tree read left out in a trailing line under a narrowed tree", () => {
    renderPane({
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[0].vault_id,
      tree: TREE,
      treePartial: true,
      treeMissingVaults: [THREE_VAULTS[0].name],
    });

    expect(
      screen.getByText(`${THREE_VAULTS[0].name} did not answer.`),
    ).toHaveClass("explorer-tree-partial");
    // Still the tree, not a banner in its place.
    expect(screen.getByText("Home")).toBeInTheDocument();
  });

  it("says an unfolded Vault the read left out did not answer, instead of an empty section", () => {
    const vaultTrees = [THREE_VAULTS[0], THREE_VAULTS[2]].map((vault) =>
      vaultTreeFor(vault),
    );
    renderPane({
      vaults: THREE_VAULTS,
      vaultTrees,
      scope: "all",
      tree: TREE,
      treePartial: true,
      treeMissingVaults: [THREE_VAULTS[1].name],
      locationPathname: `/v/${THREE_VAULTS[1].vault_id}/n/home`,
    });

    expect(headFor(THREE_VAULTS[1].name)).toHaveAttribute("data-open", "true");
    const lines = screen.getAllByText(
      `${THREE_VAULTS[1].name} did not answer.`,
    );
    // One under the unfolded head, one trailing line for the whole read.
    expect(lines).toHaveLength(2);
  });

  it("shows no trailing line for a fresh read", () => {
    renderPane({ vaults: THREE_VAULTS, scope: THREE_VAULTS[0].vault_id });
    expect(screen.queryByText(/did not answer/)).not.toBeInTheDocument();
  });

  it("replaces a blank pane with an error block and Retry when the read answered with no tree at all", () => {
    const solo = healthyVault("Solo");
    const props = renderPane({
      vaults: [solo],
      scope: "all",
      tree: null,
      vaultTrees: [],
      treePartial: true,
      treeMissingVaults: ["Solo"],
    });

    expect(screen.getByText("Nothing Found")).toBeInTheDocument();
    expect(screen.getByText("Solo did not answer.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(props.onRefreshTree).toHaveBeenCalledTimes(1);
  });
});

describe("Single-Vault instances surface the Vault's health (#334)", () => {
  afterEach(cleanup);

  it.each([
    ["conflict", conflictVault("Solo")],
    ["sync failed", syncFailedVault("Solo")],
    ["stale", staleVault("Solo")],
  ])(
    "shows %s on the Notes head at one enabled Vault under the default all scope",
    (word, vault) => {
      renderPane({ vaults: [vault], scope: "all", tree: TREE });

      const notesHead = screen.getByText("Notes").closest(".side-head");
      expect(notesHead).not.toBeNull();
      expect(
        within(notesHead as HTMLElement).getByText(word),
      ).toBeInTheDocument();
    },
  );

  it("shows the one Vault's note count on the Notes head when it is healthy", () => {
    const solo = healthyVault("Solo");
    renderPane({
      vaults: [solo],
      scope: "all",
      tree: TREE,
      vaultNoteCounts: { [solo.vault_id]: 42 },
    });

    const notesHead = screen.getByText("Notes").closest(".side-head");
    expect(notesHead).toHaveTextContent("42");
  });

  it("pins the Notes head while it carries the one Vault's condition", () => {
    renderPane({ vaults: [conflictVault("Solo")], scope: "all", tree: TREE });

    const notesHead = screen.getByText("Notes").closest(".side-head");
    expect(notesHead).toHaveClass("is-pinned");
  });

  it("leaves a healthy single-Vault Notes head unpinned", () => {
    const solo = healthyVault("Solo");
    renderPane({
      vaults: [solo],
      scope: "all",
      tree: TREE,
      vaultNoteCounts: { [solo.vault_id]: 42 },
    });

    const notesHead = screen.getByText("Notes").closest(".side-head");
    expect(notesHead).not.toHaveClass("is-pinned");
  });

  it("does not pin a narrowed head when more than one Vault is enabled", () => {
    const vaults = [conflictVault("Solo"), healthyVault("Other")];
    renderPane({ vaults, scope: vaults[0].vault_id, tree: TREE });

    const notesHead = screen.getByText("Notes").closest(".side-head");
    expect(notesHead).not.toHaveClass("is-pinned");
  });
});

describe("ExplorerPane sidebar switches (#684)", () => {
  afterEach(cleanup);

  const first = () =>
    document.querySelector(".explorer-nav")?.firstElementChild ?? null;

  it("shows both lists by default", () => {
    renderPane();
    expect(
      screen.getByRole("button", { name: /^Changed on disk/ }),
    ).toBeInTheDocument();
    expect(screen.getByTestId("recent-notes")).toBeInTheDocument();
  });

  it("draws nothing of Changed on disk when it is switched off, heading included", () => {
    renderPane({ sections: { changedOnDisk: false, recentlyViewed: true } });
    expect(
      screen.queryByRole("button", { name: /^Changed on disk/ }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("region", { name: "Recently changed notes" }),
    ).not.toBeInTheDocument();
    expect(screen.getByTestId("recent-notes")).toBeInTheDocument();
  });

  it("draws nothing of Recently viewed when it is switched off, heading included", () => {
    renderPane({ sections: { changedOnDisk: true, recentlyViewed: false } });
    expect(screen.queryByTestId("recent-notes")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /^Recently viewed/ }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^Changed on disk/ }),
    ).toBeInTheDocument();
  });

  it("puts the tree first with both off, and leaves each list's stored fold alone", () => {
    window.localStorage.setItem(CHANGES_COLLAPSED_KEY, "0");
    renderPane({ sections: { changedOnDisk: false, recentlyViewed: false } });
    expect(first()).not.toHaveClass("explorer-changes");
    expect(first()).not.toHaveClass("recent-notes");
    expect(screen.queryByTestId("recent-notes")).not.toBeInTheDocument();
    expect(window.localStorage.getItem(CHANGES_COLLAPSED_KEY)).toBe("0");

    cleanup();
    renderPane();
    expect(
      screen.getByRole("button", { name: /^Changed on disk/ }),
    ).toHaveAttribute("aria-expanded", "true");
  });
});
