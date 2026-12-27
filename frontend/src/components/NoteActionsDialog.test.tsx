import { EditorView } from "@codemirror/view";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NoteActionsDialog } from "./NoteActionsDialog";
import { createDraftKey } from "../lib/writeDrafts";

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

const VAULTS = [
  { vaultId: "work", name: "Work notes" },
  { vaultId: "personal", name: "Personal" },
];

const FOLDERS_BY_VAULT = {
  work: ["10-topics", "10-topics/Launch"],
  personal: ["Journal"],
};

function renderCreateDialog(
  props: Partial<
    Parameters<typeof NoteActionsDialog>[0] & { onCreate: () => void }
  > = {},
) {
  render(
    <NoteActionsDialog
      kind="create"
      error={null}
      vaults={VAULTS}
      folderPathsByVault={FOLDERS_BY_VAULT}
      initialVaultId="work"
      initialFolder=""
      onClose={() => {}}
      onCreate={() => {}}
      onRename={() => {}}
      onMove={() => {}}
      onArchive={() => {}}
      onDelete={() => {}}
      {...props}
    />,
  );
}

describe("NoteActionsDialog folder picker", () => {
  it("offers only the selected Vault's folders, prefixes included", () => {
    renderCreateDialog();

    // Numeric prefixes are the real folder names and encode a deliberate
    // order, so they are never stripped or prettified.
    const select = screen.getByLabelText("Folder");
    expect(
      within(select).getByRole("option", { name: "Vault root" }),
    ).toBeInTheDocument();
    expect(
      within(select).getByRole("option", { name: "10-topics" }),
    ).toBeInTheDocument();
    expect(
      within(select).getByRole("option", { name: "10-topics/Launch" }),
    ).toBeInTheDocument();
    // Another Vault's folder is never offered here: the folder list and the
    // Vault it belongs to have to agree.
    expect(
      within(select).queryByRole("option", { name: "Journal" }),
    ).not.toBeInTheDocument();
  });

  it("swaps the folder list when the Vault changes", () => {
    renderCreateDialog();

    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "10-topics" },
    });
    fireEvent.change(screen.getByLabelText("Vault"), {
      target: { value: "personal" },
    });

    const select = screen.getByLabelText("Folder");
    expect(
      within(select).getByRole("option", { name: "Journal" }),
    ).toBeInTheDocument();
    expect(
      within(select).queryByRole("option", { name: "10-topics" }),
    ).not.toBeInTheDocument();
    // The previously chosen folder does not survive the switch; it named a
    // path in a Vault that is no longer the destination.
    expect((select as HTMLSelectElement).value).toBe("");
  });

  it("hides the Vault field when there is only one Vault", () => {
    renderCreateDialog({ vaults: [VAULTS[0]] });

    expect(screen.queryByLabelText("Vault")).not.toBeInTheDocument();
  });

  it("reveals a name field when creating a new folder", () => {
    renderCreateDialog();

    expect(screen.queryByLabelText("New folder name")).not.toBeInTheDocument();

    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "//new-folder" },
    });

    expect(screen.getByLabelText("New folder name")).toBeInTheDocument();
  });

  it("previews the Vault and path that will be created", () => {
    renderCreateDialog();

    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "10-topics" },
    });
    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "Weekly review" },
    });

    expect(
      screen.getByText("Work notes / 10-topics / Weekly review.md"),
    ).toBeInTheDocument();
  });
});

describe("NoteActionsDialog create", () => {
  it("creates in the chosen Vault, not the one the shell would infer", () => {
    const onCreate = vi.fn();
    renderCreateDialog({ onCreate });

    fireEvent.change(screen.getByLabelText("Vault"), {
      target: { value: "personal" },
    });
    fireEvent.change(screen.getByLabelText("Folder"), {
      target: { value: "Journal" },
    });
    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "Monday" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create and open" }));

    expect(onCreate).toHaveBeenCalledWith("personal", "Journal/Monday");
  });

  it("collects no body: the note is written after it opens", () => {
    renderCreateDialog();

    expect(screen.queryByLabelText("Markdown content")).not.toBeInTheDocument();
  });
});

describe("NoteActionsDialog create draft persistence", () => {
  it("persists the destination so an auto-update reload does not lose it", () => {
    renderCreateDialog();

    fireEvent.change(screen.getByLabelText("Vault"), {
      target: { value: "personal" },
    });
    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "Half typed" },
    });

    // A service-worker autoUpdate reload wipes the DOM. Where the note was
    // going must survive in localStorage under the create-draft key.
    const persisted = window.localStorage.getItem(createDraftKey());
    expect(persisted).not.toBeNull();
    expect(persisted).toContain("Half typed");
    expect(persisted).toContain("personal");
  });
});

describe("NoteActionsDialog opened from a missing link (#851)", () => {
  function openFromLink(onCreate = vi.fn()) {
    render(
      <NoteActionsDialog
        kind="create"
        error={null}
        vaults={VAULTS}
        folderPathsByVault={FOLDERS_BY_VAULT}
        initialVaultId="work"
        initialFolder="Not There Yet"
        initialName="From the link"
        onClose={() => {}}
        onCreate={onCreate}
        onRename={() => {}}
        onMove={() => {}}
        onArchive={() => {}}
        onDelete={() => {}}
      />,
    );
    return onCreate;
  }

  it("does not create the note from the Enter still held on the link", () => {
    openFromLink();
    const name = screen.getByLabelText("Note name");
    expect(fireEvent.keyDown(name, { key: "Enter", repeat: true })).toBe(false);
    expect(fireEvent.keyDown(name, { key: "Enter" })).toBe(true);
  });

  it("starts from the link's values and leaves a stored draft alone", () => {
    const draft = JSON.stringify({
      vaultId: "personal",
      folder: "Drafts",
      name: "Half typed",
      savedAt: 1,
    });
    window.localStorage.setItem(createDraftKey(), draft);
    const onCreate = openFromLink();

    expect(screen.getByLabelText("Vault")).toHaveValue("work");
    expect(screen.getByLabelText("New folder name")).toHaveValue(
      "Not There Yet",
    );
    expect(screen.getByLabelText("Note name")).toHaveValue("From the link");

    fireEvent.change(screen.getByLabelText("Note name"), {
      target: { value: "Changed" },
    });
    expect(window.localStorage.getItem(createDraftKey())).toBe(draft);

    fireEvent.click(screen.getByRole("button", { name: "Create and open" }));
    expect(onCreate).toHaveBeenCalledWith("work", "Not There Yet/Changed");
  });
});

describe("NoteActionsDialog focus (#648)", () => {
  /** An opener button and the dialog it opens, as the shell wires them: the
   * dialog mounts on click and unmounts on close. A fresh `onClose` closure
   * every render, as a parent re-render hands it. */
  function Host({
    kind,
  }: {
    kind: Parameters<typeof NoteActionsDialog>[0]["kind"];
  }) {
    const [open, setOpen] = useState(false);
    const [, setTick] = useState(0);
    return (
      <>
        <button type="button" onClick={() => setOpen(true)}>
          Opener
        </button>
        <button type="button" onClick={() => setTick((n) => n + 1)}>
          Rerender
        </button>
        {open ? (
          <NoteActionsDialog
            kind={kind}
            error={null}
            vaults={VAULTS}
            folderPathsByVault={FOLDERS_BY_VAULT}
            initialVaultId="work"
            onClose={() => setOpen(false)}
            onCreate={() => {}}
            onRename={() => {}}
            onMove={() => {}}
            onArchive={() => {}}
            onDelete={() => {}}
          />
        ) : null}
      </>
    );
  }

  it.each(["create", "rename", "move", "archive", "delete"] as const)(
    "returns focus to the control that opened %s when Escape closes it",
    (kind) => {
      render(<Host kind={kind} />);
      const opener = screen.getByRole("button", { name: "Opener" });
      opener.focus();
      fireEvent.click(opener);
      const dialog = screen.getByRole("dialog");
      expect(dialog).toContainElement(document.activeElement as HTMLElement);

      fireEvent.keyDown(document.activeElement!, { key: "Escape" });

      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
      expect(opener).toHaveFocus();
    },
  );

  it("gives the live editor its caret back, not the start of the note (#851)", () => {
    const parent = document.body.appendChild(document.createElement("div"));
    const view = new EditorView({
      parent,
      doc: "First line\nSecond line",
      selection: { anchor: 14 },
    });
    view.focus();
    const { unmount } = render(
      <NoteActionsDialog
        kind="create"
        error={null}
        vaults={VAULTS}
        folderPathsByVault={FOLDERS_BY_VAULT}
        onClose={() => {}}
        onCreate={() => {}}
        onRename={() => {}}
        onMove={() => {}}
        onArchive={() => {}}
        onDelete={() => {}}
      />,
    );
    // What a browser does when a field in the dialog takes the caret.
    document.getSelection()!.removeAllRanges();

    unmount();

    expect(view.contentDOM).toHaveFocus();
    const caret = document.getSelection()!;
    expect(caret.focusNode?.textContent).toBe("Second line");
    expect(caret.focusOffset).toBe(3);
    view.destroy();
    parent.remove();
  });

  it("still returns focus to the opener after the parent re-renders", () => {
    render(<Host kind="rename" />);
    const opener = screen.getByRole("button", { name: "Opener" });
    opener.focus();
    fireEvent.click(opener);
    // A parent re-render while the dialog is open hands it a new onClose.
    fireEvent.click(screen.getByRole("button", { name: "Rerender" }));

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });

    expect(opener).toHaveFocus();
  });
});

describe("NoteActionsDialog on the open note (#844)", () => {
  function renderAction(
    kind: "rename" | "delete",
    props: Partial<Parameters<typeof NoteActionsDialog>[0]> = {},
  ) {
    render(
      <NoteActionsDialog
        kind={kind}
        error={null}
        noteTitle="Meeting notse"
        onClose={() => {}}
        onCreate={() => {}}
        onRename={() => {}}
        onMove={() => {}}
        onArchive={() => {}}
        onDelete={() => {}}
        {...props}
      />,
    );
  }

  it("opens the rename field on the current name, so a typo is an edit", () => {
    const onRename = vi.fn();
    renderAction("rename", { onRename });

    const field = screen.getByLabelText("New title");
    expect(field).toHaveValue("Meeting notse");

    fireEvent.change(field, { target: { value: "Meeting notes" } });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    expect(onRename).toHaveBeenCalledWith("Meeting notes");
  });

  it("names the note it deletes and starts on Cancel", () => {
    renderAction("delete");

    expect(screen.getByText(/"Meeting notse"/)).toBeInTheDocument();
    expect(
      screen.getByText(
        "Links to it stay in your other notes and show as missing.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  });
});

describe("NoteActionsDialog Vaults that cannot take a note (#844)", () => {
  const MIXED = [
    { vaultId: "archive", name: "Archive", writable: false },
    { vaultId: "work", name: "Work notes", writable: true },
  ];

  it("lists such a Vault unselectable, and says why", () => {
    renderCreateDialog({ vaults: MIXED, initialVaultId: "work" });

    const option = screen.getByRole("option", {
      name: "Archive (cannot take notes now)",
    });
    expect(option).toBeDisabled();
  });

  it("starts on a Vault that can take the note when the one asked for cannot", () => {
    renderCreateDialog({
      vaults: MIXED,
      initialVaultId: "archive",
      initialFolder: "Old",
    });

    expect(screen.getByLabelText("Vault")).toHaveValue("work");
    expect(screen.getByLabelText("Folder")).toHaveValue("");
  });

  it("starts the move on the folder the note is in (#844)", () => {
    render(
      <NoteActionsDialog
        kind="move"
        error={null}
        initialVaultId={"vault-a" as never}
        folderPathsByVault={{ "vault-a": ["inbox", "projects/alpha"] } as never}
        noteFolder="projects/alpha"
        onClose={vi.fn()}
        onCreate={vi.fn()}
        onRename={vi.fn()}
        onMove={vi.fn()}
        onArchive={vi.fn()}
        onDelete={vi.fn()}
      />,
    );
    expect(screen.getByLabelText("Target folder")).toHaveValue(
      "projects/alpha",
    );
  });

  it("creates Untitled, as the path line promises, when the name is left empty (#844)", () => {
    const onCreate = vi.fn();
    render(
      <NoteActionsDialog
        kind="create"
        error={null}
        initialVaultId={"vault-a" as never}
        vaults={[{ vaultId: "vault-a" as never, name: "Alpha" }]}
        folderPathsByVault={{ "vault-a": ["inbox"] } as never}
        initialFolder="inbox"
        onClose={vi.fn()}
        onCreate={onCreate}
        onRename={vi.fn()}
        onMove={vi.fn()}
        onArchive={vi.fn()}
        onDelete={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Create and open" }));
    expect(onCreate).toHaveBeenCalledWith("vault-a", "inbox/Untitled");
  });
});
