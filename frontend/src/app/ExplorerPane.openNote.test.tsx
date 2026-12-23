import { useRef, useState } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ExplorerPane } from "./ExplorerPane";
import { getStoredUnfoldedVault } from "./vaultAccordion";
import * as treeRows from "../lib/treeRows";
import { THREE_VAULTS, unavailableVault } from "../test/fixtures/vaults";
import type { RecentNote, VaultScope, VaultTree } from "../types";

const [ALPHA, BETA, GAMMA] = THREE_VAULTS;

/** Each Vault holds Journal/<name> entry, and <name> home at its top. */
function treeOf(vault: { vault_id: string; name: string }): VaultTree {
  const note = (title: string, slug: string) => ({
    vault_id: vault.vault_id,
    title,
    slug,
  });
  return {
    vault_id: vault.vault_id,
    vault_name: vault.name,
    tree: {
      name: vault.name,
      folders: [
        {
          name: "Journal",
          folders: [],
          notes: [note(`${vault.name} entry`, "entry")],
        },
      ],
      notes: [note(`${vault.name} home`, "home")],
    },
  };
}

type State = {
  path: string;
  scope: VaultScope;
  vaultTrees: VaultTree[];
  recentNotes: RecentNote[];
  drawerOpen: boolean;
  loadingTree: boolean;
};

let nav: { current: HTMLElement | null };
let record: Record<string, boolean>;

function renderPane(initial: Partial<State> = {}, vaults = THREE_VAULTS) {
  let state: State = {
    path: "/",
    scope: "all",
    vaultTrees: vaults.map(treeOf),
    recentNotes: [],
    drawerOpen: false,
    loadingTree: false,
    ...initial,
  };
  function Pane(props: State) {
    const scrollRef = useRef<HTMLElement | null>(null);
    nav = scrollRef;
    const [expandedFolders, setExpandedFolders] = useState<
      Record<string, boolean>
    >({});
    record = expandedFolders;
    return (
      <ExplorerPane
        explorerScrollRef={scrollRef}
        drawerOpen={props.drawerOpen}
        isMobile={false}
        writeEnabled={false}
        onCreateNoteInFolder={vi.fn()}
        locationPathname={props.path}
        recentNotes={props.recentNotes}
        modifiedNotes={[]}
        modifiedNotesTotal={0}
        moreModifiedNotesLinkState={{ changedRows: 31, era: "now" }}
        modifiedNotesPartial={false}
        modifiedNotesMissingVaults={[]}
        modifiedNotesError={null}
        onRetryModifiedNotes={vi.fn()}
        loadingTree={props.loadingTree}
        treeError={null}
        treePartial={false}
        treeMissingVaults={[]}
        tree={props.vaultTrees[0].tree}
        vaultTrees={props.vaultTrees}
        expandedFolders={expandedFolders}
        recentCollapsed={false}
        onRecentCollapsedChange={vi.fn()}
        onExpandedFoldersChange={setExpandedFolders}
        onCloseDrawer={vi.fn()}
        onRefreshTree={vi.fn()}
        onScrollTopChange={vi.fn()}
        vaults={vaults}
        scope={props.scope}
        onScopeChange={vi.fn()}
        viewingVaultId={undefined}
        vaultNoteCounts={{}}
        scopeZoneCollapsed
        onScopeZoneCollapsedChange={vi.fn()}
        scopeFocusRequestId={0}
        onRestoreScopeFocus={vi.fn()}
      />
    );
  }
  const view = () => (
    <MemoryRouter>
      <Pane {...state} />
    </MemoryRouter>
  );
  const { rerender } = render(view());
  return (next: Partial<State>) => {
    state = { ...state, ...next };
    rerender(view());
  };
}

const notePath = (vault: { vault_id: string }, slug = "entry") =>
  `/v/${vault.vault_id}/n/${slug}`;

function head(name: string): HTMLElement {
  const found = [
    ...document.querySelectorAll<HTMLElement>(".vault-accordion-head"),
  ].find((element) => element.textContent?.includes(name));
  if (!found) throw new Error(`No head for ${name}`);
  return found;
}

const unfolded = () =>
  THREE_VAULTS.filter(
    (vault) => head(vault.name).getAttribute("data-open") === "true",
  ).map((vault) => vault.name);

const openRow = () => document.querySelector('[aria-current="page"]');

let scrolled: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  window.localStorage.clear();
  scrolled = vi.spyOn(treeRows, "scrollRowIntoView");
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("The sidebar shows the open note (#847)", () => {
  it("unfolds the Vault of a note opened from inside the app, and folds the other", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    expect(unfolded()).toEqual([ALPHA.name]);

    update({ path: notePath(GAMMA) });

    expect(unfolded()).toEqual([GAMMA.name]);
    expect(openRow()).toHaveTextContent(`${GAMMA.name} entry`);
    expect(getStoredUnfoldedVault()).toBe(GAMMA.vault_id);
    expect(record).toEqual({});
  });

  it("unfolds it from Home, where no Vault was unfolded", () => {
    const update = renderPane();
    expect(unfolded()).toEqual([]);
    update({ path: notePath(BETA) });
    expect(unfolded()).toEqual([BETA.name]);
  });

  it("keeps a Vault folded, or another one open, until another note opens", () => {
    const update = renderPane({ path: notePath(ALPHA) });

    fireEvent.click(head(ALPHA.name));
    update({ vaultTrees: THREE_VAULTS.map(treeOf) });
    expect(unfolded()).toEqual([]);

    fireEvent.click(head(GAMMA.name));
    update({ vaultTrees: THREE_VAULTS.map(treeOf) });
    expect(unfolded()).toEqual([GAMMA.name]);

    update({ path: notePath(ALPHA, "home") });
    expect(unfolded()).toEqual([ALPHA.name]);
  });

  it("keeps a folder closed by the reader while its Vault folds and unfolds, until another note opens", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    fireEvent.click(screen.getByTitle("Journal"));
    expect(openRow()).toBeNull();

    fireEvent.click(head(GAMMA.name));
    // Another Vault's folder of the same name is a folder of its own.
    fireEvent.click(screen.getByTitle("Journal"));
    fireEvent.click(head(ALPHA.name));
    expect(screen.getByTitle("Journal")).toHaveAttribute(
      "aria-expanded",
      "false",
    );

    update({ path: notePath(ALPHA, "home") });
    update({ path: notePath(ALPHA) });
    expect(openRow()).toHaveTextContent(`${ALPHA.name} entry`);
  });

  it("leaves the accordion alone for a note whose Vault cannot unfold", () => {
    const unavailable = unavailableVault();
    const vaults = [ALPHA, unavailable];
    const update = renderPane({ path: notePath(ALPHA) }, vaults);
    update({ path: notePath(unavailable) });
    expect(head(ALPHA.name)).toHaveAttribute("data-open", "true");
  });

  it("shows a note of another Vault, opened in a narrowed scope, once the scope widens", () => {
    const update = renderPane({
      scope: BETA.vault_id,
      vaultTrees: [treeOf(BETA)],
      path: notePath(BETA),
    });
    update({ path: notePath(GAMMA) });
    expect(openRow()).toBeNull();

    update({ scope: "all", vaultTrees: THREE_VAULTS.map(treeOf) });

    expect(unfolded()).toEqual([GAMMA.name]);
    expect(openRow()).toHaveTextContent(`${GAMMA.name} entry`);
  });

  it("scrolls to the row once per opening, and not when only the scope changes", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    expect(scrolled).toHaveBeenCalledTimes(1);
    expect(scrolled.mock.calls[0][0]).toHaveTextContent(`${ALPHA.name} entry`);

    update({ vaultTrees: THREE_VAULTS.map(treeOf) });
    update({ scope: ALPHA.vault_id });
    update({ vaultTrees: [treeOf(ALPHA)] });
    expect(scrolled).toHaveBeenCalledTimes(1);

    update({ path: notePath(ALPHA, "home") });
    expect(scrolled).toHaveBeenCalledTimes(2);
    update({ path: "/" });
    update({ path: notePath(ALPHA, "home") });
    expect(scrolled).toHaveBeenCalledTimes(3);
  });

  it("waits for the new scope's tree before scrolling in it", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    update({ scope: GAMMA.vault_id, path: notePath(GAMMA) });
    expect(scrolled).toHaveBeenCalledTimes(1);

    update({ vaultTrees: [treeOf(GAMMA)] });
    expect(scrolled).toHaveBeenCalledTimes(2);
    expect(scrolled.mock.lastCall?.[0]).toHaveTextContent(
      `${GAMMA.name} entry`,
    );
  });

  it("scrolls to a note whose row arrives later, as after creating it", () => {
    const update = renderPane({ path: notePath(ALPHA, "fresh") });
    expect(scrolled).not.toHaveBeenCalled();

    const tree = treeOf(ALPHA);
    tree.tree.notes.push({
      vault_id: ALPHA.vault_id,
      title: "Fresh",
      slug: "fresh",
    });
    update({ vaultTrees: [tree, treeOf(BETA), treeOf(GAMMA)] });

    expect(scrolled).toHaveBeenCalledTimes(1);
  });

  const recent = (slug: string): RecentNote => ({
    vaultId: ALPHA.vault_id,
    title: slug,
    slug,
    relativePath: slug,
    viewedAt: 1,
  });

  it("looks once more when Recently viewed takes the note in, and never on a later save", () => {
    const update = renderPane({
      path: notePath(ALPHA),
      recentNotes: [recent("home")],
    });
    update({ recentNotes: [recent("entry"), recent("home")] });
    expect(scrolled).toHaveBeenCalledTimes(2);

    // Every save hands over a new list with the same note first.
    update({ recentNotes: [recent("entry"), recent("home")] });
    expect(scrolled).toHaveBeenCalledTimes(2);
  });

  it("does not look again when the reader has scrolled meanwhile", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    if (nav.current) nav.current.scrollTop = 40;
    update({ recentNotes: [recent("entry")] });
    expect(scrolled).toHaveBeenCalledTimes(1);
  });

  it("waits until every list of the sidebar has loaded, so the skeleton cannot undo the scroll", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    update({
      scope: GAMMA.vault_id,
      path: notePath(GAMMA),
      loadingTree: true,
    });
    // The tree has answered and the changed notes have not.
    update({ vaultTrees: [treeOf(GAMMA)] });
    expect(scrolled).toHaveBeenCalledTimes(1);

    update({ loadingTree: false });
    expect(scrolled).toHaveBeenCalledTimes(2);
  });

  it("keeps what the reader folded through a visit to Settings, and opens it for a note picked on Home", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    fireEvent.click(screen.getByTitle("Journal"));
    update({ path: "/settings" });
    update({ path: notePath(ALPHA) });
    expect(openRow()).toBeNull();

    fireEvent.click(head(ALPHA.name));
    update({ path: "/settings" });
    update({ path: notePath(ALPHA) });
    expect(unfolded()).toEqual([]);

    update({ path: "/" });
    update({ path: notePath(ALPHA) });
    expect(openRow()).toHaveTextContent(`${ALPHA.name} entry`);
  });

  it("has the row in view when the drawer opens", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    update({ drawerOpen: true });
    expect(scrolled).toHaveBeenCalledTimes(2);
  });

  it("never moves focus into the sidebar", () => {
    const update = renderPane({ path: notePath(ALPHA) });
    head(BETA.name).focus();
    update({ path: notePath(GAMMA) });
    expect(head(BETA.name)).toHaveFocus();
  });
});

describe("Folder tree keys with several Vaults (#847)", () => {
  const row = (name: string) => screen.getByRole("treeitem", { name });
  const press = (key: string) =>
    fireEvent.keyDown(document.activeElement ?? document.body, { key });

  it("work in the unfolded Vault's tree and stay inside it", () => {
    renderPane({ path: notePath(BETA, "home") });
    expect(screen.getByRole("tree", { name: BETA.name })).toBeInTheDocument();
    const home = `${BETA.name} home`;
    const entry = `${BETA.name} entry`;
    row(home).focus();

    press("ArrowDown");
    expect(row(home)).toHaveFocus();
    press("Home");
    expect(row("Journal")).toHaveFocus();
    press("ArrowUp");
    expect(row("Journal")).toHaveFocus();
    press("ArrowRight");
    expect(record).toEqual({ [`${BETA.vault_id}\u0001Journal`]: true });
    press("ArrowRight");
    expect(row(entry)).toHaveFocus();
    press("ArrowLeft");
    press("Enter");
    expect(row("Journal")).toHaveAttribute("aria-expanded", "false");
    press("End");
    expect(row(home)).toHaveFocus();
    expect(unfolded()).toEqual([BETA.name]);
  });

  it("come back to the last row used after its Vault was folded", () => {
    renderPane();
    fireEvent.click(head(ALPHA.name));
    row(`${ALPHA.name} home`).focus();

    fireEvent.click(head(GAMMA.name));
    expect(row("Journal").tabIndex).toBe(0);
    head(ALPHA.name).focus();
    fireEvent.click(head(ALPHA.name));

    expect(row(`${ALPHA.name} home`).tabIndex).toBe(0);
    expect(row("Journal").tabIndex).toBe(-1);
  });
});
