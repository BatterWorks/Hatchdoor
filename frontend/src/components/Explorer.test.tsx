import { useState } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";

import { useTreeMemory } from "../hooks/useTreeMemory";
import { FolderTree } from "./Explorer";
import type { ExplorerFolder } from "../types";

const VAULT_ID = "vault-1";

function note(slug: string) {
  return { vault_id: VAULT_ID, title: `${slug} note`, slug };
}

// homelab/hosts/rack holds a note three levels down; archive sits beside
// homelab so a test can prove an unrelated folder's entry survives.
const TREE: ExplorerFolder = {
  name: "Vault",
  folders: [
    {
      name: "homelab",
      folders: [
        {
          name: "hosts",
          folders: [{ name: "rack", folders: [], notes: [note("r1")] }],
          notes: [note("h1")],
        },
      ],
      notes: [note("top")],
    },
    { name: "archive", folders: [], notes: [note("old")] },
  ],
  notes: [],
};

/** Renders `FolderTree` over real state, with the React setter as the change
 * callback so the component's updates land exactly as `App.tsx`'s do.
 * `record()` reads the latest committed record; `openNote()` moves the open
 * note the way navigation does, keeping the record and the component state. */
function renderTree({
  initial = {},
  currentPath = "/",
  frozenRecord = false,
}: {
  initial?: Record<string, boolean>;
  currentPath?: string;
  /** Stands in for a record that did not get the reader's change, as when the
   * scope has changed since and brought its own. */
  frozenRecord?: boolean;
} = {}) {
  let latest = initial;
  function Wrapper({ path }: { path: string }) {
    const [expandedFolders, setExpandedFolders] = useState(initial);
    latest = expandedFolders;
    const memory = useTreeMemory(path);
    return (
      <FolderTree
        root={TREE}
        label="Notes"
        memory={memory}
        currentPath={path}
        expandedFolders={expandedFolders}
        onExpandedFoldersChange={frozenRecord ? () => {} : setExpandedFolders}
        writeEnabled={false}
        onCreateNoteInFolder={() => {}}
      />
    );
  }
  const utils = render(
    <MemoryRouter>
      <Wrapper path={currentPath} />
    </MemoryRouter>,
  );
  const openNote = async (slug: string) => {
    utils.rerender(
      <MemoryRouter>
        <Wrapper path={`/v/${VAULT_ID}/n/${slug}`} />
      </MemoryRouter>,
    );
    await settle();
  };
  return { ...utils, record: () => latest, openNote };
}

/** Lets a click and the renders it causes land. */
async function settle() {
  await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
}

function folder(path: string): HTMLElement {
  return screen.getByTitle(path);
}

function isOpen(path: string): boolean {
  return folder(path).getAttribute("aria-expanded") === "true";
}

/** Opens or closes a folder the way the reader does, by clicking its row. */
async function setOpen(path: string, open: boolean) {
  if (isOpen(path) !== open) {
    fireEvent.click(folder(path));
  }
  await settle();
}

/** Every folder the reader sees open must show its contents. */
function expectNoOpenEmptyFolder() {
  for (const row of document.querySelectorAll('[aria-expanded="true"]')) {
    expect(
      row.nextElementSibling?.children.length,
      `open folder ${row.getAttribute("title")} is empty`,
    ).toBeGreaterThan(0);
  }
}

describe("FolderTree nested folders (#305)", () => {
  afterEach(cleanup);

  it("opening a folder inside an open folder shows its contents and records both", async () => {
    const { record } = renderTree();

    await setOpen("homelab", true);
    await setOpen("homelab/hosts", true);

    expect(screen.getByText("h1 note")).toBeInTheDocument();
    expect(screen.getByTitle("homelab/hosts/rack")).toBeInTheDocument();
    expect(record()).toEqual({ homelab: true, "homelab/hosts": true });
    expectNoOpenEmptyFolder();
  });

  it("holds three levels deep", async () => {
    const { record } = renderTree();

    await setOpen("homelab", true);
    await setOpen("homelab/hosts", true);
    await setOpen("homelab/hosts/rack", true);

    expect(screen.getByText("r1 note")).toBeInTheDocument();
    expect(record()).toEqual({
      homelab: true,
      "homelab/hosts": true,
      "homelab/hosts/rack": true,
    });
    expectNoOpenEmptyFolder();
  });

  it("closing a nested folder closes only that folder", async () => {
    const { record } = renderTree({
      initial: { homelab: true, "homelab/hosts": true },
    });

    await setOpen("homelab/hosts", false);

    expect(isOpen("homelab")).toBe(true);
    expect(screen.getByText("top note")).toBeInTheDocument();
    expect(screen.queryByText("h1 note")).toBeNull();
    expect(record()).toEqual({ homelab: true, "homelab/hosts": false });
  });

  it("showing a deep note leaves other folders' entries alone", async () => {
    const { record } = renderTree({
      initial: { archive: true },
      currentPath: `/v/${VAULT_ID}/n/h1`,
    });

    expect(record()).toEqual({ archive: true });
    expect(isOpen("homelab")).toBe(true);
    expect(isOpen("homelab/hosts")).toBe(true);
    expect(isOpen("archive")).toBe(true);
    expect(screen.getByText("h1 note")).toBeInTheDocument();
    expectNoOpenEmptyFolder();
  });

  it("restores nested folders from the stored record, as after a reload", async () => {
    const first = renderTree();
    await setOpen("homelab", true);
    await setOpen("homelab/hosts", true);
    const saved = first.record();
    first.unmount();

    renderTree({ initial: saved });

    expect(isOpen("homelab/hosts")).toBe(true);
    expect(screen.getByText("h1 note")).toBeInTheDocument();
  });
});

describe("FolderTree folders shown for the open note (#365)", () => {
  afterEach(cleanup);

  const DEEP_FOLDERS = ["homelab", "homelab/hosts", "homelab/hosts/rack"];

  it("shows a deep note's folders without saving them", async () => {
    const { record } = renderTree({ currentPath: `/v/${VAULT_ID}/n/r1` });

    for (const path of DEEP_FOLDERS) {
      expect(isOpen(path)).toBe(true);
    }
    expect(screen.getByText("r1 note")).toBeInTheDocument();
    expect(record()).toEqual({});
    expectNoOpenEmptyFolder();
  });

  it("closes them again when a note elsewhere opens", async () => {
    const { record, openNote } = renderTree({
      currentPath: `/v/${VAULT_ID}/n/r1`,
    });

    await openNote("old");

    expect(isOpen("homelab")).toBe(false);
    expect(screen.queryByTitle("homelab/hosts")).toBeNull();
    expect(isOpen("archive")).toBe(true);
    expect(record()).toEqual({});
    expectNoOpenEmptyFolder();
  });

  it("keeps a folder the reader opened, while its note-opened children close", async () => {
    const { record, openNote } = renderTree();
    await setOpen("homelab", true);

    await openNote("r1");
    await openNote("old");

    expect(isOpen("homelab")).toBe(true);
    expect(isOpen("homelab/hosts")).toBe(false);
    expect(screen.queryByTitle("homelab/hosts/rack")).toBeNull();
    expect(record()).toEqual({ homelab: true });
    expectNoOpenEmptyFolder();
  });

  it("respects the reader closing the folder that holds the open note", async () => {
    const { record, openNote } = renderTree({
      currentPath: `/v/${VAULT_ID}/n/h1`,
    });

    await setOpen("homelab/hosts", false);
    // The same note again: a re-render must not reopen it.
    await openNote("h1");

    expect(isOpen("homelab/hosts")).toBe(false);
    expect(screen.queryByText("h1 note")).toBeNull();
    expect(record()).toEqual({ "homelab/hosts": false });
  });

  it("opens a closed folder again when a note inside it opens", async () => {
    const { record, openNote } = renderTree({
      currentPath: `/v/${VAULT_ID}/n/h1`,
    });
    await setOpen("homelab/hosts", false);

    await openNote("r1");

    expect(isOpen("homelab/hosts")).toBe(true);
    expect(isOpen("homelab/hosts/rack")).toBe(true);
    expect(screen.getByText("r1 note")).toBeInTheDocument();
    expect(record()).toEqual({ "homelab/hosts": false });
    expectNoOpenEmptyFolder();
  });

  it("opens a closed folder again when the reader returns to the note it was closed at", async () => {
    const { openNote } = renderTree({ currentPath: `/v/${VAULT_ID}/n/top` });
    await setOpen("homelab", false);

    await openNote("old");
    await openNote("top");

    expect(isOpen("homelab")).toBe(true);
    expect(screen.getByText("top note")).toBeInTheDocument();
    expectNoOpenEmptyFolder();
  });

  it("keeps a folder closed that the record of another scope has open (#847)", async () => {
    renderTree({
      initial: { homelab: true },
      currentPath: `/v/${VAULT_ID}/n/top`,
      frozenRecord: true,
    });

    await setOpen("homelab", false);

    expect(isOpen("homelab")).toBe(false);
  });

  it("leaves a closed folder closed when a note outside it opens", async () => {
    const { record, openNote } = renderTree({
      currentPath: `/v/${VAULT_ID}/n/top`,
    });
    await setOpen("homelab", false);

    await openNote("old");

    expect(isOpen("homelab")).toBe(false);
    expect(record()).toEqual({ homelab: false });
  });

  it("saves a folder the reader reopens above the open note, and keeps it open elsewhere", async () => {
    const { record, openNote } = renderTree({
      currentPath: `/v/${VAULT_ID}/n/top`,
    });
    await setOpen("homelab", false);
    await setOpen("homelab", true);

    expect(record()).toEqual({ homelab: true });
    await openNote("old");

    expect(isOpen("homelab")).toBe(true);
    expect(record()).toEqual({ homelab: true });
    expectNoOpenEmptyFolder();
  });

  it("shows the open note's folders after a reload, whatever the record says, and writes nothing", async () => {
    const saved = { homelab: false, "homelab/hosts": false, archive: true };
    const { record } = renderTree({
      initial: saved,
      currentPath: `/v/${VAULT_ID}/n/h1`,
    });

    expect(isOpen("homelab")).toBe(true);
    expect(isOpen("homelab/hosts")).toBe(true);
    expect(screen.getByText("h1 note")).toBeInTheDocument();
    expect(record()).toEqual(saved);
    expectNoOpenEmptyFolder();
  });
});

describe("FolderTree canvas files (#579)", () => {
  afterEach(cleanup);

  const WITH_FILES: ExplorerFolder = {
    name: "Vault",
    folders: [
      {
        name: "boards",
        folders: [],
        notes: [note("b1")],
        files: [
          {
            vault_id: VAULT_ID,
            name: "Road map.canvas",
            relative_path: "boards/Road map.canvas",
          },
        ],
      },
    ],
    notes: [note("top")],
    files: [
      { vault_id: VAULT_ID, name: "Plan.canvas", relative_path: "Plan.canvas" },
    ],
  };

  function WithFiles({
    expandedFolders,
  }: {
    expandedFolders: Record<string, boolean>;
  }) {
    return (
      <FolderTree
        root={WITH_FILES}
        label="Notes"
        memory={useTreeMemory(null)}
        currentPath="/"
        expandedFolders={expandedFolders}
        onExpandedFoldersChange={() => {}}
        writeEnabled={false}
        onCreateNoteInFolder={() => {}}
      />
    );
  }

  function renderWithFiles(expandedFolders: Record<string, boolean>) {
    render(
      <MemoryRouter>
        <WithFiles expandedFolders={expandedFolders} />
      </MemoryRouter>,
    );
  }

  it("lists a canvas after the notes as a download, not a route", () => {
    renderWithFiles({});

    const link = screen.getByRole("treeitem", { name: "Plan.canvas" });
    expect(link).toHaveAttribute(
      "href",
      "/api/v1/vaults/vault-1/assets/Plan.canvas",
    );
    expect(link).toHaveAttribute("download", "Plan.canvas");
    expect(link).toHaveAttribute("title", "Download Plan.canvas");
    const rows = [...document.querySelectorAll(".root-tree > li")];
    expect(rows.at(-1)).toContainElement(link);
    expect(screen.queryByText("Road map.canvas")).toBeNull();
  });

  it("lists a folder's canvas when the folder is open, with its path encoded", () => {
    renderWithFiles({ boards: true });

    expect(
      screen.getByRole("treeitem", { name: "Road map.canvas" }),
    ).toHaveAttribute(
      "href",
      "/api/v1/vaults/vault-1/assets/boards/Road%20map.canvas",
    );
  });
});
