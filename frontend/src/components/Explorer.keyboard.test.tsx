import { useEffect, useState } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useTreeMemory } from "../hooks/useTreeMemory";
import { FolderTree } from "./Explorer";
import type { ExplorerFolder } from "../types";

const VAULT_ID = "vault-1";

function note(slug: string) {
  return { vault_id: VAULT_ID, title: slug, slug };
}

function canvas(relative_path: string) {
  const name = relative_path.split("/").at(-1) ?? relative_path;
  return { vault_id: VAULT_ID, name, relative_path };
}

// Every row in order, all folders open:
//   homelab / hosts / h1 / top / board.canvas / archive / old / home / Plan.canvas
const TREE: ExplorerFolder = {
  name: "Vault",
  folders: [
    {
      name: "homelab",
      folders: [{ name: "hosts", folders: [], notes: [note("h1")] }],
      notes: [note("top")],
      files: [canvas("homelab/board.canvas")],
    },
    { name: "archive", folders: [], notes: [note("old")] },
  ],
  notes: [note("home")],
  files: [canvas("Plan.canvas")],
};

const onCreate = vi.fn();
let record: Record<string, boolean> = {};

function Tree({
  initial,
  path,
}: {
  initial: Record<string, boolean>;
  path?: string;
}) {
  const [expandedFolders, setExpandedFolders] = useState(initial);
  useEffect(() => {
    record = expandedFolders;
  }, [expandedFolders]);
  const { pathname } = useLocation();
  const currentPath = path ?? pathname;
  const memory = useTreeMemory(currentPath);
  return (
    <>
      <output>{pathname}</output>
      <FolderTree
        root={TREE}
        label="Notes"
        currentPath={currentPath}
        expandedFolders={expandedFolders}
        onExpandedFoldersChange={setExpandedFolders}
        memory={memory}
        writeEnabled
        onCreateNoteInFolder={onCreate}
      />
      <button type="button">after</button>
    </>
  );
}

function renderTree(
  initial: Record<string, boolean> = {},
  openSlug?: string,
): { openNote: (slug: string) => void } {
  const at = (slug?: string) => (
    <MemoryRouter>
      <Tree
        initial={initial}
        path={slug ? `/v/${VAULT_ID}/n/${slug}` : undefined}
      />
    </MemoryRouter>
  );
  const { rerender } = render(at(openSlug));
  return { openNote: (slug) => rerender(at(slug)) };
}

const row = (name: string) => screen.getByRole("treeitem", { name });

/** Presses a key where focus is, as a browser does. */
function press(key: string, init: KeyboardEventInit = {}) {
  return fireEvent.keyDown(document.activeElement ?? document.body, {
    key,
    ...init,
  });
}

/** Everything Tab can land on inside the tree. */
function tabStops() {
  return [
    ...screen
      .getByRole("tree")
      .querySelectorAll<HTMLElement>('[tabindex="0"], button, a'),
  ]
    .filter((element) => element.tabIndex === 0)
    .map(
      (element) =>
        element.getAttribute("aria-label") ??
        element.querySelector(".note-label")?.textContent,
    );
}

afterEach(() => {
  cleanup();
  onCreate.mockReset();
});

describe("Folder tree keys (#847)", () => {
  it("Down and Up step through the visible rows, files included, and stop at the ends", () => {
    renderTree({ homelab: true });
    row("homelab").focus();

    const seen = [document.activeElement];
    for (let step = 0; step < 7; step += 1) {
      press("ArrowDown");
      seen.push(document.activeElement);
    }
    expect(seen).toEqual(
      [
        "homelab",
        "hosts",
        "top",
        "board.canvas",
        "archive",
        "home",
        "Plan.canvas",
        "Plan.canvas",
      ].map(row),
    );

    press("ArrowUp");
    expect(row("home")).toHaveFocus();
    row("homelab").focus();
    press("ArrowUp");
    expect(row("homelab")).toHaveFocus();
  });

  it("Right opens a closed folder, then steps into it", () => {
    renderTree();
    row("homelab").focus();

    press("ArrowRight");
    expect(row("homelab")).toHaveAttribute("aria-expanded", "true");
    expect(row("homelab")).toHaveFocus();
    expect(record).toEqual({ homelab: true });

    press("ArrowRight");
    expect(row("hosts")).toHaveFocus();
  });

  it("Left closes an open folder, and steps from anything else to its parent", () => {
    renderTree({ homelab: true, "homelab/hosts": true });
    row("h1").focus();

    press("ArrowLeft");
    expect(row("hosts")).toHaveFocus();
    press("ArrowLeft");
    expect(row("hosts")).toHaveAttribute("aria-expanded", "false");
    expect(row("hosts")).toHaveFocus();
    press("ArrowLeft");
    expect(row("homelab")).toHaveFocus();
    row("board.canvas").focus();
    press("ArrowLeft");
    expect(row("homelab")).toHaveFocus();
    row("home").focus();
    press("ArrowLeft");
    expect(row("home")).toHaveFocus();
  });

  it("Home and End go to the first and last visible row", () => {
    renderTree();
    row("archive").focus();

    press("End");
    expect(row("Plan.canvas")).toHaveFocus();
    press("Home");
    expect(row("homelab")).toHaveFocus();
  });

  it("Enter toggles a folder and is left to the browser on a note and a canvas", () => {
    renderTree();
    row("homelab").focus();

    press("Enter");
    expect(row("homelab")).toHaveAttribute("aria-expanded", "true");
    press("Enter");
    expect(row("homelab")).toHaveAttribute("aria-expanded", "false");

    // Both are links, which a browser follows on Enter unless a handler
    // stops it: `fireEvent` answers false when one did.
    row("home").focus();
    expect(press("Enter")).toBe(true);
    expect(row("home")).toHaveAttribute("href", `/v/${VAULT_ID}/n/home`);
    row("Plan.canvas").focus();
    expect(press("Enter")).toBe(true);
    expect(row("Plan.canvas")).toHaveAttribute("download", "Plan.canvas");
  });

  it("moving opens no note and saves nothing", () => {
    renderTree({ homelab: true });
    row("homelab").focus();

    for (const key of ["ArrowDown", "ArrowDown", "End", "ArrowUp", "Home"]) {
      press(key);
    }

    expect(screen.getByRole("status").textContent).toBe("/");
    expect(record).toEqual({ homelab: true });
  });

  it("leaves letters, `/` and keys held with a modifier alone", () => {
    renderTree();
    row("archive").focus();

    for (const key of ["e", "v", "/", "h"]) {
      expect(press(key)).toBe(true);
    }
    expect(press("ArrowLeft", { altKey: true })).toBe(true);
    expect(press("End", { ctrlKey: true })).toBe(true);
    expect(row("archive")).toHaveFocus();
  });

  it("moves on from a folder's own button, and leaves Enter on it to the button", () => {
    renderTree();
    const button = screen.getByRole("button", { name: "New note in homelab" });
    button.focus();

    expect(press("Enter")).toBe(true);
    expect(row("homelab")).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(button);
    expect(onCreate).toHaveBeenCalledWith("homelab");
    expect(row("homelab")).toHaveAttribute("aria-expanded", "false");

    press("ArrowDown");
    expect(row("archive")).toHaveFocus();
  });
});

describe("Folder tree Tab stop (#847)", () => {
  it("is the first row, with its own button, before any row is used", () => {
    renderTree();
    expect(tabStops()).toEqual(["homelab", "New note in homelab"]);
  });

  it("is the open note's row when it is visible, even after another row was used", () => {
    renderTree({}, "old");
    expect(tabStops()).toEqual(["old"]);

    row("old").focus();
    press("Home");
    expect(tabStops()).toEqual(["homelab", "New note in homelab"]);

    screen.getByRole("button", { name: "after" }).focus();
    expect(tabStops()).toEqual(["old"]);
  });

  it("is the last row used when no open note is visible", () => {
    renderTree();
    row("archive").focus();
    screen.getByRole("button", { name: "after" }).focus();
    expect(tabStops()).toEqual(["archive", "New note in archive"]);
  });

  it("falls back to the first row when the last one used is gone", () => {
    renderTree({ archive: true });
    row("old").focus();
    screen.getByRole("button", { name: "after" }).focus();
    fireEvent.click(row("archive"));
    expect(tabStops()).toEqual(["homelab", "New note in homelab"]);
  });

  it("follows the open note, and opening one moves no focus", () => {
    const { openNote } = renderTree({}, "old");
    const outside = screen.getByRole("button", { name: "after" });
    outside.focus();

    openNote("h1");

    expect(row("h1")).toHaveAttribute("aria-current", "page");
    expect(tabStops()).toEqual(["h1"]);
    expect(outside).toHaveFocus();
  });
});

describe("Folder tree for a screen reader (#847)", () => {
  it("is a named tree with levels, and says which folders are open", () => {
    renderTree({ homelab: true, "homelab/hosts": true });

    expect(screen.getByRole("tree", { name: "Notes" })).toBeInTheDocument();
    const levels = Object.fromEntries(
      screen
        .getAllByRole("treeitem")
        .map((item) => [
          item.getAttribute("aria-label") ??
            item.querySelector(".note-label")?.textContent,
          [item.getAttribute("aria-level"), item.getAttribute("aria-expanded")],
        ]),
    );
    expect(levels).toEqual({
      homelab: ["1", "true"],
      hosts: ["2", "true"],
      h1: ["3", null],
      top: ["2", null],
      "board.canvas": ["2", null],
      archive: ["1", "false"],
      home: ["1", null],
      "Plan.canvas": ["1", null],
    });
  });
});
