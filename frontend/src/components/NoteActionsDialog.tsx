import { EditorView } from "@codemirror/view";
import { useEffect, useRef, useState } from "react";

import { UiButton } from "./ui";
import type { VaultId } from "../types";
import {
  clearCreateDraft,
  loadCreateDraft,
  saveCreateDraft,
} from "../lib/writeDrafts";

/** The Vaults a note can be created in, in the order the picker lists them. */
export type DialogVault = {
  vaultId: VaultId;
  name: string;
  /** False for a Vault that cannot take a new note now (read-only, or its
   * folder is out of reach). It stays in the list, named and unselectable,
   * so the writer sees why it is not on offer (#844). Absent means it can. */
  writable?: boolean;
};

export type NoteActionDialogKind =
  "create" | "rename" | "move" | "archive" | "delete";

const DIALOG_TITLE: Record<NoteActionDialogKind, string> = {
  create: "Create note",
  rename: "Rename note",
  move: "Move note",
  archive: "Archive note",
  delete: "Delete note",
};

const FOCUSABLE_SELECTOR =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Where the caret is in an editable `element`, or `null` when it is not. */
function caretIn(element: HTMLElement): Range | null {
  const selection = document.getSelection();
  if (!element.isContentEditable || !selection?.rangeCount) {
    return null;
  }
  const range = selection.getRangeAt(0);
  return element.contains(range.startContainer) ? range.cloneRange() : null;
}

export function NoteActionsDialog({
  kind,
  error,
  vaults = [],
  folderPathsByVault = {},
  initialVaultId,
  initialFolder = "",
  initialName,
  noteTitle = "",
  noteFolder = "",
  onClose,
  onCreate,
  onRename,
  onMove,
  onArchive,
  onDelete,
}: {
  kind: NoteActionDialogKind;
  error: string | null;
  /** Rename and delete: the title of the note they act on, so the rename
   * field opens on the name being changed and the delete question names
   * what it deletes (#844). */
  noteTitle?: string;
  /** Move: the folder the note is in now, where the picker starts. It used
   * to start on the Vault root whatever the note's place (#844). */
  noteFolder?: string;
  vaults?: DialogVault[];
  /** Each Vault's own folders. A Vault whose tree has not loaded is absent
   * rather than empty-listed; both offer the root and a new folder. */
  folderPathsByVault?: Record<VaultId, string[]>;
  /** Create: the Vault to start on — the one the writer clicked in, or the one
   * holding the open note. Move: the Vault the note already lives in, which is
   * the only one it can move within. */
  initialVaultId?: VaultId;
  initialFolder?: string;
  /** Create: the name a missing link asked for (#851). With one, the dialog
   * starts from the link's values and leaves a stored draft alone. */
  initialName?: string;
  onClose: () => void;
  onCreate: (vaultId: VaultId, relativePath: string) => void;
  onRename: (newTitle: string) => void;
  onMove: (targetFolder: string) => void;
  onArchive: () => void;
  onDelete: () => void;
}) {
  const backdropRef = useRef<HTMLDivElement>(null);

  // Focus goes back to whatever opened the dialog when it closes, as in
  // `SettingsModal` (#648). Read once at mount, before the effect below moves
  // focus inside: that effect re-runs when `kind` or `onClose` changes, and by
  // then the focused element is the dialog's own.
  useEffect(() => {
    const opener =
      document.activeElement instanceof HTMLElement &&
      document.activeElement !== document.body
        ? document.activeElement
        : null;
    const caret = opener ? caretIn(opener) : null;
    return () => {
      if (!opener?.isConnected) return;
      // The page behind has not moved, and must not. The live editor is one
      // tall field: focused as a plain element it scrolls to its top, and the
      // browser puts the caret there too, so the editor does it itself (#851).
      const editor = EditorView.findFromDOM(opener);
      if (editor?.contentDOM === opener) {
        editor.focus();
      } else {
        opener.focus({ preventScroll: true });
        // A table cell in the editor is a small editable field of its own.
        if (caret && opener.contains(caret.startContainer)) {
          const selection = document.getSelection();
          selection?.removeAllRanges();
          selection?.addRange(caret);
        }
      }
    };
  }, []);

  useEffect(() => {
    const root = backdropRef.current;
    if (!root) {
      return;
    }

    const focusable = () =>
      Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));

    // A dialog whose first button destroys something starts on the way out
    // instead, so a stray Enter or Space cancels (#844).
    (
      root.querySelector<HTMLElement>("[data-initial-focus]") ?? focusable()[0]
    )?.focus();

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
        return;
      }
      if (event.key !== "Tab") {
        return;
      }
      const items = focusable();
      if (items.length === 0) {
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };

    root.addEventListener("keydown", onKeyDown);
    return () => root.removeEventListener("keydown", onKeyDown);
  }, [kind, onClose]);

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      ref={backdropRef}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <section
        className="modal-panel"
        role="dialog"
        aria-modal="true"
        aria-label={DIALOG_TITLE[kind]}
      >
        {kind === "create" ? (
          <CreateForm
            error={error}
            vaults={vaults}
            folderPathsByVault={folderPathsByVault}
            initialVaultId={initialVaultId}
            initialFolder={initialFolder}
            initialName={initialName}
            onClose={onClose}
            onCreate={onCreate}
          />
        ) : null}
        {kind === "rename" ? (
          <RenameForm
            error={error}
            noteTitle={noteTitle}
            onClose={onClose}
            onRename={onRename}
          />
        ) : null}
        {kind === "move" ? (
          <MoveForm
            error={error}
            folderPaths={
              initialVaultId ? (folderPathsByVault[initialVaultId] ?? []) : []
            }
            noteFolder={noteFolder}
            onClose={onClose}
            onMove={onMove}
          />
        ) : null}
        {kind === "archive" ? (
          <ArchiveForm error={error} onClose={onClose} onArchive={onArchive} />
        ) : null}
        {kind === "delete" ? (
          <DeleteForm
            error={error}
            noteTitle={noteTitle}
            onClose={onClose}
            onDelete={onDelete}
          />
        ) : null}
      </section>
    </div>
  );
}

/** Sentinel option value; not a path, so it cannot collide with a real folder. */
const NEW_FOLDER = "//new-folder";

/**
 * Folder chooser, shared by create and move.
 *
 * Replaces a free-text box plus every folder rendered as a chip, which did not
 * scale and gave no hint that the field wanted a path. Folder names are shown
 * verbatim, numeric prefixes included: those prefixes are the real names and
 * encode a deliberate order.
 *
 * Typing a new folder name stays possible through the last option. The string
 * is passed straight through — `useNoteActions` runs `validateNotePath` on it
 * and the backend's `vault/write` path checks remain authoritative. Nothing
 * here is a safety boundary.
 */
function FolderPicker({
  label,
  folderPaths,
  value,
  onChange,
}: {
  label: string;
  folderPaths: string[];
  value: string;
  onChange: (next: string) => void;
}) {
  const [creating, setCreating] = useState(
    value !== "" && !folderPaths.includes(value),
  );

  return (
    <div className="field">
      <label className="field-label" htmlFor="folder-picker">
        {label}
      </label>
      <select
        id="folder-picker"
        className="field-input"
        aria-label={label}
        value={creating ? NEW_FOLDER : value}
        onChange={(event) => {
          if (event.target.value === NEW_FOLDER) {
            setCreating(true);
            onChange("");
            return;
          }
          setCreating(false);
          onChange(event.target.value);
        }}
      >
        <option value="">Vault root</option>
        {folderPaths.map((path) => (
          <option key={path} value={path}>
            {path}
          </option>
        ))}
        <option value={NEW_FOLDER}>New folder…</option>
      </select>
      {creating ? (
        <input
          className="field-input field-input-nested"
          aria-label="New folder name"
          placeholder="10-topics/subfolder"
          value={value}
          onChange={(event) => onChange(event.target.value)}
        />
      ) : null}
    </div>
  );
}

function CreateForm({
  error,
  vaults,
  folderPathsByVault,
  initialVaultId,
  initialFolder,
  initialName,
  onClose,
  onCreate,
}: {
  error: string | null;
  vaults: DialogVault[];
  folderPathsByVault: Record<VaultId, string[]>;
  initialVaultId?: VaultId;
  initialFolder: string;
  initialName?: string;
  onClose: () => void;
  onCreate: (vaultId: VaultId, relativePath: string) => void;
}) {
  // Restore any draft persisted from a previous session (e.g. a half-typed
  // name wiped by a service-worker autoUpdate reload). Fall back to props.
  // A drafted Vault that has since been disabled is dropped rather than
  // preselected, since it can no longer be written to.
  // A link's values win over it, and Cancel leaves it as it was for the next
  // time the dialog opens on its own (#851). Creating the note clears it, as
  // every create does.
  const fromLink = initialName !== undefined;
  const [draft] = useState(() => (fromLink ? null : loadCreateDraft()));
  const canTake = (id: VaultId | undefined) =>
    id !== undefined &&
    vaults.some((vault) => vault.vaultId === id && vault.writable !== false);
  const draftVaultId = canTake(draft?.vaultId) ? draft?.vaultId : undefined;
  const [vaultId, setVaultId] = useState<VaultId | "">(
    draftVaultId ??
      (canTake(initialVaultId) ? initialVaultId : undefined) ??
      vaults.find((vault) => vault.writable !== false)?.vaultId ??
      vaults[0]?.vaultId ??
      "",
  );
  // The folder offered belongs to the Vault asked for; on another Vault it
  // would name a folder that Vault may not have.
  const [folder, setFolder] = useState(
    draft?.folder ?? (canTake(initialVaultId) ? initialFolder : ""),
  );
  const [name, setName] = useState(draft?.name ?? initialName ?? "");

  const vaultName = vaults.find((vault) => vault.vaultId === vaultId)?.name;
  const folderPaths = vaultId ? (folderPathsByVault[vaultId] ?? []) : [];

  const persist = (next: {
    vaultId: VaultId | "";
    folder: string;
    name: string;
  }) => {
    if (fromLink) {
      return;
    }
    if (!next.folder && !next.name) {
      clearCreateDraft();
      return;
    }
    saveCreateDraft({
      vaultId: next.vaultId || undefined,
      folder: next.folder,
      name: next.name,
      savedAt: Date.now(),
    });
  };

  return (
    <form
      onKeyDown={(event) => {
        // Enter still held from the link that opened this dialog would press
        // Create in the filled-in form (#851).
        if (event.key === "Enter" && event.repeat) {
          event.preventDefault();
        }
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (!vaultId) {
          return;
        }
        const trimmedFolder = folder.trim();
        // The line under the field promises "Untitled.md" for an empty
        // name; submitting one used to create nothing and say nothing (#844).
        const trimmedName = name.trim() || "Untitled";
        const relativePath = trimmedFolder
          ? `${trimmedFolder}/${trimmedName}`
          : trimmedName;
        onCreate(vaultId, relativePath);
      }}
    >
      <h2>Create note</h2>
      {/* One Vault means no choice to make, so the field is absent rather than
          a select with a single option. */}
      {vaults.length > 1 ? (
        <div className="field">
          <label className="field-label" htmlFor="create-note-vault">
            Vault
          </label>
          <select
            id="create-note-vault"
            className="field-input"
            aria-label="Vault"
            value={vaultId}
            onChange={(event) => {
              const nextVaultId = event.target.value;
              setVaultId(nextVaultId);
              // Folders belong to one Vault. Carrying the chosen path across
              // would silently create a folder in the new Vault that only
              // looked like the one that was picked.
              setFolder("");
              persist({ vaultId: nextVaultId, folder: "", name });
            }}
          >
            {vaults.map((vault) => (
              <option
                key={vault.vaultId}
                value={vault.vaultId}
                disabled={vault.writable === false}
              >
                {vault.writable === false
                  ? `${vault.name} (cannot take notes now)`
                  : vault.name}
              </option>
            ))}
          </select>
        </div>
      ) : null}
      <FolderPicker
        // Remounts with the Vault so the picker's own "new folder" state does
        // not outlive the folder list it was opened against.
        key={vaultId}
        label="Folder"
        folderPaths={folderPaths}
        value={folder}
        onChange={(next) => {
          setFolder(next);
          persist({ vaultId, folder: next, name });
        }}
      />
      <div className="field">
        <label className="field-label" htmlFor="create-note-name">
          Note name
        </label>
        <input
          id="create-note-name"
          className="field-input"
          name="name"
          aria-label="Note name"
          // Where typing starts: the dialog used to open on the Vault list,
          // and a name typed straight away changed the Vault instead (#844).
          data-initial-focus
          value={name}
          onChange={(event) => {
            setName(event.target.value);
            persist({ vaultId, folder, name: event.target.value });
          }}
          placeholder="My Note"
        />
      </div>
      {/* Nothing previously said what you were about to make or where. This
          also surfaces the numeric folder prefixes at the moment they matter,
          and names the Vault even when there is only one field above it. */}
      <p className="field-path">
        {vaultName ? `${vaultName} / ` : ""}
        {folder.trim() ? `${folder.trim()} / ` : ""}
        {name.trim() || "Untitled"}.md
      </p>
      {error ? <p className="note-editor-error">{error}</p> : null}
      <div className="modal-actions">
        <UiButton type="submit" className="is-primary">
          Create and open
        </UiButton>
        <UiButton type="button" className="close-note" onClick={onClose}>
          Cancel
        </UiButton>
      </div>
    </form>
  );
}

function RenameForm({
  error,
  noteTitle,
  onClose,
  onRename,
}: {
  error: string | null;
  noteTitle: string;
  onClose: () => void;
  onRename: (newTitle: string) => void;
}) {
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        onRename(String(data.get("newTitle") ?? ""));
      }}
    >
      <h2>Rename note</h2>
      <div className="field">
        <label className="field-label" htmlFor="rename-note-title">
          New title
        </label>
        <input
          id="rename-note-title"
          className="field-input"
          name="newTitle"
          aria-label="New title"
          // Opens on the current title, selected: fixing a typo is an edit,
          // and typing straight away still replaces the whole name.
          defaultValue={noteTitle}
          onFocus={(event) => event.currentTarget.select()}
        />
      </div>
      {error ? <p className="note-editor-error">{error}</p> : null}
      <div className="modal-actions">
        <UiButton type="submit" className="is-primary">
          Rename
        </UiButton>
        <UiButton type="button" className="close-note" onClick={onClose}>
          Cancel
        </UiButton>
      </div>
    </form>
  );
}

function MoveForm({
  error,
  folderPaths,
  noteFolder,
  onClose,
  onMove,
}: {
  error: string | null;
  folderPaths: string[];
  noteFolder: string;
  onClose: () => void;
  onMove: (targetFolder: string) => void;
}) {
  // Starts where the note is, when the list knows that folder; a folder the
  // picker cannot show falls back to the root, as before.
  const [targetFolder, setTargetFolder] = useState(() =>
    folderPaths.includes(noteFolder) ? noteFolder : "",
  );
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        onMove(targetFolder);
      }}
    >
      <h2>Move note</h2>
      <FolderPicker
        label="Target folder"
        folderPaths={folderPaths}
        value={targetFolder}
        onChange={setTargetFolder}
      />
      {error ? <p className="note-editor-error">{error}</p> : null}
      <div className="modal-actions">
        <UiButton type="submit" className="is-primary">
          Move
        </UiButton>
        <UiButton type="button" className="close-note" onClick={onClose}>
          Cancel
        </UiButton>
      </div>
    </form>
  );
}

function ArchiveForm({
  error,
  onClose,
  onArchive,
}: {
  error: string | null;
  onClose: () => void;
  onArchive: () => void;
}) {
  return (
    <div>
      <h2>Archive note</h2>
      <p>This moves the note to Hatchdoor's configured archive folder.</p>
      {error ? <p className="note-editor-error">{error}</p> : null}
      <div className="modal-actions">
        <UiButton onClick={onArchive}>Archive</UiButton>
        <UiButton className="close-note" onClick={onClose}>
          Cancel
        </UiButton>
      </div>
    </div>
  );
}

function DeleteForm({
  error,
  noteTitle,
  onClose,
  onDelete,
}: {
  error: string | null;
  noteTitle: string;
  onClose: () => void;
  onDelete: () => void;
}) {
  return (
    <div>
      <h2>Delete note</h2>
      <p>
        This moves {noteTitle ? `"${noteTitle}"` : "the note"} to the hidden
        .hatchdoor-trash folder in its Vault.
      </p>
      {/* What happens elsewhere, said before rather than after (#844). */}
      <p>Links to it stay in your other notes and show as missing.</p>
      {error ? <p className="note-editor-error">{error}</p> : null}
      <div className="modal-actions">
        <UiButton className="is-destructive" onClick={onDelete}>
          Delete
        </UiButton>
        <UiButton className="close-note" onClick={onClose} data-initial-focus>
          Cancel
        </UiButton>
      </div>
    </div>
  );
}
