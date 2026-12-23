import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { THREE_VAULTS } from "../test/fixtures/vaults";
import type { ModifiedNote, RecentNote } from "../types";
import { HomePage } from "./HomePage";

const [ALPHA, BETA] = THREE_VAULTS;

function changed(vaultId: string, n: number): ModifiedNote[] {
  return Array.from({ length: n }, (_, i) => ({
    vault_id: vaultId,
    title: `Changed ${i}`,
    slug: `changed-${i}`,
    relative_path: `changed-${i}`,
    mtime_ns: (Date.now() - i * 60_000) * 1_000_000,
  }));
}

function viewed(vaultId: string, n: number): RecentNote[] {
  return Array.from({ length: n }, (_, i) => ({
    vaultId,
    title: `Viewed ${i}`,
    slug: `viewed-${i}`,
    relativePath: `viewed-${i}`,
    viewedAt: Date.now() - i * 60_000,
  }));
}

type HomeProps = Parameters<typeof HomePage>[0];

function growth(shown = 6, asked = shown): HomeProps["changedRows"] {
  return {
    shown,
    asked,
    showMore: vi.fn(),
    linkState: { changedRows: 31, era: "now" },
    linked: false,
    revealKey: null,
    visit: "here",
  };
}

function renderHome(overrides: Partial<HomeProps> = {}) {
  const props: HomeProps = {
    vaults: THREE_VAULTS,
    scope: "all" as const,
    noteCounts: {},
    modifiedNotes: [],
    modifiedNotesTotal: overrides.modifiedNotes?.length ?? 0,
    modifiedNotesError: null,
    moreModifiedNotesError: null,
    changedRows: growth(),
    onRetryMoreModifiedNotes: vi.fn(),
    recentNotes: [],
    writeEnabled: true,
    onNewNote: vi.fn(),
    onOpenSearch: vi.fn(),
    ...overrides,
  };
  const page = (next: Partial<HomeProps>) => (
    <MemoryRouter>
      <HomePage {...props} {...next} />
    </MemoryRouter>
  );
  const view = render(page({}));
  return {
    ...props,
    update: (next: Partial<HomeProps>) => view.rerender(page(next)),
  };
}

describe("HomePage (#530)", () => {
  afterEach(cleanup);

  it("states the note total only once every Vault in scope has reported one", () => {
    renderHome({
      noteCounts: { [ALPHA.vault_id]: 5, [BETA.vault_id]: 7 },
    });
    expect(screen.getByText("3 Vaults")).toBeInTheDocument();

    cleanup();
    renderHome({
      noteCounts: Object.fromEntries(
        THREE_VAULTS.map((vault, i) => [vault.vault_id, i + 1]),
      ),
    });
    expect(screen.getByText("3 Vaults, 6 notes")).toBeInTheDocument();
  });

  it("says how many Vaults answer when some do not (#844)", () => {
    renderHome({
      vaults: [
        THREE_VAULTS[0],
        THREE_VAULTS[1],
        { ...THREE_VAULTS[2], activation: "unavailable" },
      ],
    });
    expect(screen.getByText("3 Vaults, 2 answering")).toBeInTheDocument();
  });

  it("names the narrowed Vault and counts within it", () => {
    renderHome({
      scope: BETA.vault_id,
      noteCounts: { [BETA.vault_id]: 1 },
    });
    expect(screen.getByText(BETA.name)).toBeInTheDocument();
    expect(screen.getByText("1 Vault, 1 note")).toBeInTheDocument();
  });

  it("shows six rows per list while the head counts the whole list", () => {
    renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 9),
      recentNotes: viewed(ALPHA.vault_id, 8),
    });
    const changedList = screen.getByRole("region", {
      name: "Changed on disk",
    });
    expect(within(changedList).getAllByRole("link")).toHaveLength(6);
    expect(within(changedList).getByText("09")).toBeInTheDocument();
    const recent = screen.getByRole("region", { name: "Recently viewed" });
    expect(within(recent).getAllByRole("link")).toHaveLength(6);
    expect(within(recent).getByText("08")).toBeInTheDocument();
  });

  it("gives the real total, and no way to more once every note is listed (#850)", () => {
    const home = renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 15),
      modifiedNotesTotal: 40,
      recentNotes: viewed(ALPHA.vault_id, 8),
    });
    const list = screen.getByRole("region", { name: "Changed on disk" });
    expect(within(list).getByText("40")).toBeInTheDocument();
    expect(
      within(list).getByText("The 6 most recent of 40."),
    ).toBeInTheDocument();
    // Recently viewed stays as it is.
    expect(screen.getAllByRole("button", { name: "Show more" })).toHaveLength(
      1,
    );

    home.update({
      modifiedNotes: changed(ALPHA.vault_id, 40),
      modifiedNotesTotal: 40,
      changedRows: growth(31, 56),
    });
    expect(within(list).getAllByRole("link")).toHaveLength(40);
    expect(within(list).queryByText(/most recent of/)).not.toBeInTheDocument();
    expect(within(list).queryByRole("button")).not.toBeInTheDocument();

    cleanup();
    renderHome({ modifiedNotes: changed(ALPHA.vault_id, 6) });
    expect(screen.queryByText(/most recent of/)).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Show more" }),
    ).not.toBeInTheDocument();
  });

  it("holds its rows until more arrive, then focuses the first new one (#850)", () => {
    const home = renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 15),
      modifiedNotesTotal: 40,
    });
    const list = screen.getByRole("region", { name: "Changed on disk" });
    const button = screen.getByRole("button", { name: "Show more" });
    button.focus();
    fireEvent.click(button);
    expect(home.changedRows.showMore).toHaveBeenCalledTimes(1);

    home.update({ changedRows: growth(6, 31) });
    expect(within(list).getAllByRole("link")).toHaveLength(6);
    const waiting = growth(6, 31);
    home.update({ changedRows: waiting });
    fireEvent.click(button);
    expect(waiting.showMore).not.toHaveBeenCalled();

    home.update({
      modifiedNotes: changed(ALPHA.vault_id, 31),
      changedRows: growth(6, 31),
    });
    const links = within(list).getAllByRole("link");
    expect(links).toHaveLength(31);
    expect(links[6]).toHaveFocus();
  });

  it("focuses the new row when the click focused the section, as in Safari (#850)", () => {
    const home = renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 15),
      modifiedNotesTotal: 40,
    });
    const list = screen.getByRole("region", { name: "Changed on disk" });
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    list.focus();
    home.update({
      modifiedNotes: changed(ALPHA.vault_id, 31),
      changedRows: growth(6, 31),
    });
    expect(within(list).getAllByRole("link")[6]).toHaveFocus();
  });

  it("leaves focus alone when the reader moved on before the rows came (#850)", () => {
    const home = renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 15),
      modifiedNotesTotal: 40,
    });
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    screen.getByRole("button", { name: "Search" }).focus();
    home.update({
      modifiedNotes: changed(ALPHA.vault_id, 31),
      changedRows: growth(6, 31),
    });
    expect(screen.getByRole("button", { name: "Search" })).toHaveFocus();
  });

  it("keeps the rows and offers to try again when loading more fails (#850)", () => {
    const home = renderHome({
      modifiedNotes: changed(ALPHA.vault_id, 15),
      modifiedNotesTotal: 40,
      changedRows: growth(6, 31),
      moreModifiedNotesError: "Could not load more notes.",
    });
    const list = screen.getByRole("region", { name: "Changed on disk" });
    expect(within(list).getAllByRole("link")).toHaveLength(6);
    expect(within(list).getByRole("alert")).toHaveTextContent(
      "Could not load more notes.",
    );
    fireEvent.click(within(list).getByRole("button", { name: "Try again" }));
    expect(home.onRetryMoreModifiedNotes).toHaveBeenCalledTimes(1);

    // A fresh visit asked for nothing, so nothing failed for it.
    home.update({ changedRows: growth() });
    expect(within(list).queryByRole("alert")).not.toBeInTheDocument();
    expect(
      within(list).getByRole("button", { name: "Show more" }),
    ).toBeInTheDocument();
  });

  it("reads Recently viewed through the browsing scope and drops departed Vaults", () => {
    renderHome({
      scope: BETA.vault_id,
      recentNotes: [
        ...viewed(ALPHA.vault_id, 2),
        ...viewed(BETA.vault_id, 1),
        ...viewed("gone", 1),
      ],
    });
    const recent = screen.getByRole("region", { name: "Recently viewed" });
    expect(within(recent).getAllByRole("link")).toHaveLength(1);
  });

  it("carries the Vault prefix only when more than one Vault is enabled", () => {
    renderHome({ modifiedNotes: changed(ALPHA.vault_id, 1) });
    expect(document.querySelector(".path-vault")).toHaveTextContent(ALPHA.name);

    cleanup();
    renderHome({
      vaults: [ALPHA],
      modifiedNotes: changed(ALPHA.vault_id, 1),
    });
    expect(document.querySelector(".path-vault")).toBeNull();
  });

  it("drops the Vault prefix once the scope is narrowed to one Vault (#844)", () => {
    renderHome({
      scope: ALPHA.vault_id,
      modifiedNotes: changed(ALPHA.vault_id, 1),
    });
    expect(document.querySelector(".path-vault")).toBeNull();
  });

  it("offers New note only with write mode, and Search always", () => {
    const props = renderHome({ writeEnabled: false });
    expect(
      screen.queryByRole("button", { name: "New note" }),
    ).not.toBeInTheDocument();
    screen.getByRole("button", { name: "Search" }).click();
    expect(props.onOpenSearch).toHaveBeenCalledTimes(1);

    cleanup();
    const withWrite = renderHome();
    screen.getByRole("button", { name: "New note" }).click();
    expect(withWrite.onNewNote).toHaveBeenCalledTimes(1);
  });

  it("says so when a list is empty", () => {
    renderHome();
    expect(
      screen.getByText("Nothing has changed on disk yet."),
    ).toBeInTheDocument();
    expect(screen.getByText(/Notes you open show up here/)).toBeInTheDocument();
  });

  it("does not say nothing has changed when it could not ask (#845)", () => {
    renderHome({ modifiedNotesError: "Could not check for changed notes." });
    const list = screen.getByRole("region", { name: "Changed on disk" });
    expect(
      within(list).getByText("Could not check for changed notes."),
    ).toBeInTheDocument();
    expect(
      within(list).queryByText("Nothing has changed on disk yet."),
    ).not.toBeInTheDocument();
    // A count of 0 would be the same false claim in the head.
    expect(within(list).queryByText("0")).not.toBeInTheDocument();
  });

  it("leaves out a list the sidebar switches off (#684)", () => {
    renderHome({ sections: { changedOnDisk: false, recentlyViewed: true } });
    expect(
      screen.queryByRole("region", { name: "Changed on disk" }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("region", { name: "Recently viewed" }),
    ).toBeInTheDocument();

    cleanup();
    renderHome({ sections: { changedOnDisk: true, recentlyViewed: false } });
    expect(
      screen.getByRole("region", { name: "Changed on disk" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("region", { name: "Recently viewed" }),
    ).not.toBeInTheDocument();

    cleanup();
    renderHome({ sections: { changedOnDisk: false, recentlyViewed: false } });
    expect(screen.queryAllByRole("region")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Search" })).toBeInTheDocument();
  });
});
