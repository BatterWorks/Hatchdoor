import { useCallback, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";

import type { NoteActionDialogKind } from "../components/NoteActionsDialog";
import { forgetResolvedTargets } from "../components/note-page/wikilinks";
import type { ActiveNoteMeta, VaultId, VaultSummary } from "../types";
import { clearCreateDraft } from "../lib/writeDrafts";
import { validateNotePath } from "../lib/writePaths";
import { resolvePrimaryVaultId } from "./useVaultScope";
import type { SetWriteNotice, WriteNoticeAction } from "./useWriteMode";
import {
  archiveNote,
  createNote,
  deleteNote,
  describeUndoneDelete,
  describeWriteOutcome,
  isUndoUnavailableError,
  moveNote,
  renameNote,
  undoDelete,
} from "../api/writeApi";

/** What to say when a write failed. A request that never got an answer
 * (offline, a server mid-restart, a timeout) rejects with the browser's own
 * words, "Failed to fetch" or "Load failed", which name neither the cause nor
 * what to do (#844). Anything the server said is passed on as it is. */
export function describeWriteFailure(error: unknown, fallback: string): string {
  if (
    error instanceof TypeError ||
    (error instanceof DOMException && error.name === "AbortError")
  ) {
    return "Could not reach the Hatchdoor server. Nothing was changed: try again when the connection is back.";
  }
  // The server's own sentence for this one names two content hashes, which
  // tell the person nothing (#844).
  // Only that one: a name already taken is refused under the same code, and
  // its sentence ("'x.md' already exists") says what to change. Told apart
  // by how the server's sentence starts, since it sends one code for both;
  // anything else is passed on as the server wrote it.
  if (
    error instanceof Error &&
    error.name === "ConflictError" &&
    error.message.startsWith("note changed since it was read")
  ) {
    return "This note changed after it was opened, so nothing was done. Close this, look at the note as it is now, then try again.";
  }
  return error instanceof Error ? error.message : fallback;
}

interface UseNoteActionsParams {
  activeNote: ActiveNoteMeta | null;
  vaults: VaultSummary[];
  refreshVault: () => Promise<void>;
  setWriteNotice: SetWriteNotice;
  /** A demo_read_only refusal takes over entirely (#152): the dialog closes
   * with no retry and the shell's own sentence lands in the notice strip
   * instead of this dialog's inline error. Returns whether the error was a
   * demo refusal (and so already handled) so each catch block can fall back
   * to its ordinary inline-error path otherwise. */
  onDemoRefusal?: (error: unknown) => boolean;
  /** A note was deleted: the shell forgets it, so it does not stay in
   * Recently viewed or come back as the note to reopen (#844). */
  onNoteDeleted?: (vaultId: VaultId, slug: string) => void;
}

/**
 * Router state a Rename, Move or Archive leaves on the note it opens (#627).
 * The note page treats its note's path as its identity and refuses to adopt
 * another file under the same slug; a slug that stayed while its own file
 * moved looks exactly like that from the page. This names the move, so the
 * page follows its note instead of reporting another note at its address.
 */
export type NoteMovedHere = { movedFrom: string; movedTo: string };

function noteMovedHere(
  from: string,
  to: string | null | undefined,
): NoteMovedHere | undefined {
  return to ? { movedFrom: from, movedTo: to } : undefined;
}

/**
 * Owns the note-action dialog (create/rename/move/archive/delete) and the
 * handlers that perform each write, refresh the vault, and navigate to the
 * result. Depends on the current note, the enabled-Vault list (to resolve a
 * target Vault for a brand-new note with none open — see
 * `resolvePrimaryVaultId`), the vault refresher, and the write-notice setter,
 * which are threaded in from the shell.
 */
export function useNoteActions({
  activeNote,
  vaults,
  refreshVault,
  setWriteNotice,
  onDemoRefusal,
  onNoteDeleted,
}: UseNoteActionsParams) {
  const navigate = useNavigate();
  const [noteActionDialog, setNoteActionDialog] =
    useState<NoteActionDialogKind | null>(null);
  const [noteActionError, setNoteActionError] = useState<string | null>(null);
  const [noteActionInitialFolder, setNoteActionInitialFolder] = useState("");
  // Set only by a missing link (#851), whose name the dialog starts from.
  const [noteActionInitialName, setNoteActionInitialName] = useState<
    string | undefined
  >(undefined);
  // Set only when a caller (draft recovery, #151) needs the note created in a
  // specific Vault rather than whichever one `resolvePrimaryVaultId` would
  // otherwise infer from the currently open note.
  const [createTargetVaultId, setCreateTargetVaultId] =
    useState<VaultId | null>(null);

  const openCreateDialog = useCallback(
    (folder: string, targetVaultId?: VaultId, name?: string) => {
      setNoteActionError(null);
      setNoteActionInitialFolder(folder);
      setNoteActionInitialName(name);
      setCreateTargetVaultId(targetVaultId ?? null);
      setNoteActionDialog("create");
    },
    [],
  );

  const openActionDialog = useCallback((kind: NoteActionDialogKind) => {
    setNoteActionError(null);
    setNoteActionDialog(kind);
  }, []);

  const closeNoteActionDialog = useCallback(() => {
    setNoteActionDialog(null);
    setNoteActionError(null);
    setNoteActionInitialFolder("");
    setNoteActionInitialName(undefined);
    setCreateTargetVaultId(null);
  }, []);

  // Shared by every write handler's catch block below: a demo_read_only
  // refusal closes the dialog with no retry and defers to the shell's own
  // notice-strip sentence, rather than this dialog's inline error (#152).
  const handleDemoRefusal = useCallback(
    (error: unknown): boolean => {
      if (!onDemoRefusal?.(error)) {
        return false;
      }
      setNoteActionDialog(null);
      return true;
    },
    [onDemoRefusal],
  );

  const requireActiveNoteHash = useCallback(() => {
    if (!activeNote?.slug || !activeNote.contentHash) {
      throw new Error("Current note is not ready for write actions");
    }
    return {
      vaultId: activeNote.vaultId,
      slug: activeNote.slug,
      contentHash: activeNote.contentHash,
      relativePath: activeNote.relativePath,
    };
  }, [activeNote]);

  const handleCreateNote = useCallback(
    async (targetVaultId: VaultId, relativePath: string) => {
      setNoteActionError(null);
      const pathError = validateNotePath(relativePath, { label: "Note path" });
      if (pathError) {
        setNoteActionError(pathError);
        return;
      }
      if (!targetVaultId) {
        setNoteActionError("No Vault is available to create a note in.");
        return;
      }
      try {
        // Empty: the note is written in place once it opens, so there is
        // nothing for the dialog to collect first.
        const outcome = await createNote(targetVaultId, relativePath, "");
        clearCreateDraft();
        // Links to it were remembered as missing (#851).
        forgetResolvedTargets(targetVaultId);
        setNoteActionDialog(null);
        setWriteNotice(describeWriteOutcome(outcome));
        await refreshVault();
        if (outcome.slug) {
          // `created`: the page puts the caret in the new note, which is
          // what "Create and open" was pressed for (#844).
          navigate(
            `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
            { state: { created: true } },
          );
        }
      } catch (error) {
        if (handleDemoRefusal(error)) {
          return;
        }
        setNoteActionError(describeWriteFailure(error, "Create failed"));
      }
    },
    [handleDemoRefusal, navigate, refreshVault, setWriteNotice],
  );

  /**
   * Recovery for a held draft that still carries a body (Settings, #151).
   * The create dialog has no content field to hand it back through, so the
   * note is written with that body directly and opened. Reports success so
   * the caller only discards the held draft once the text is safely on disk.
   */
  const restoreCreateDraft = useCallback(
    async (
      targetVaultId: VaultId,
      relativePath: string,
      content: string,
    ): Promise<boolean> => {
      const pathError = validateNotePath(relativePath, { label: "Note path" });
      if (pathError) {
        setWriteNotice(pathError);
        return false;
      }
      try {
        const outcome = await createNote(targetVaultId, relativePath, content);
        forgetResolvedTargets(targetVaultId);
        setWriteNotice(describeWriteOutcome(outcome));
        await refreshVault();
        if (outcome.slug) {
          navigate(
            `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
          );
        }
        return true;
      } catch (error) {
        if (handleDemoRefusal(error)) {
          return false;
        }
        setWriteNotice(describeWriteFailure(error, "Create failed"));
        return false;
      }
    },
    [handleDemoRefusal, navigate, refreshVault, setWriteNotice],
  );

  const handleRenameNote = useCallback(
    async (newTitle: string) => {
      setNoteActionError(null);
      const trimmed = newTitle.trim();
      if (!trimmed) {
        setNoteActionError("New title is required.");
        return;
      }
      try {
        const { vaultId, slug, contentHash, relativePath } =
          requireActiveNoteHash();
        const outcome = await renameNote(vaultId, slug, trimmed, contentHash);
        forgetResolvedTargets(vaultId);
        setNoteActionDialog(null);
        setWriteNotice(describeWriteOutcome(outcome));
        await refreshVault();
        if (outcome.slug) {
          navigate(
            `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
            {
              // The old address names nothing now: it leaves the history,
              // where Back used to find "Note not found", and the list of
              // recently viewed notes (#844).
              replace: true,
              state: noteMovedHere(relativePath, outcome.relative_path),
            },
          );
          if (outcome.slug !== slug) {
            onNoteDeleted?.(vaultId, slug);
          }
        }
      } catch (error) {
        if (handleDemoRefusal(error)) {
          return;
        }
        setNoteActionError(describeWriteFailure(error, "Rename failed"));
      }
    },
    [
      handleDemoRefusal,
      navigate,
      onNoteDeleted,
      refreshVault,
      requireActiveNoteHash,
      setWriteNotice,
    ],
  );

  const handleMoveNote = useCallback(
    async (targetFolder: string) => {
      setNoteActionError(null);
      const pathError = validateNotePath(targetFolder, {
        allowEmpty: true,
        label: "Target folder",
      });
      if (pathError) {
        setNoteActionError(pathError);
        return;
      }
      try {
        const { vaultId, slug, contentHash, relativePath } =
          requireActiveNoteHash();
        const outcome = await moveNote(
          vaultId,
          slug,
          targetFolder,
          contentHash,
        );
        forgetResolvedTargets(vaultId);
        setNoteActionDialog(null);
        setWriteNotice(describeWriteOutcome(outcome));
        await refreshVault();
        if (outcome.slug) {
          navigate(
            `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
            {
              // The old address names nothing now: it leaves the history,
              // where Back used to find "Note not found", and the list of
              // recently viewed notes (#844).
              replace: true,
              state: noteMovedHere(relativePath, outcome.relative_path),
            },
          );
          if (outcome.slug !== slug) {
            onNoteDeleted?.(vaultId, slug);
          }
        }
      } catch (error) {
        if (handleDemoRefusal(error)) {
          return;
        }
        setNoteActionError(describeWriteFailure(error, "Move failed"));
      }
    },
    [
      handleDemoRefusal,
      navigate,
      onNoteDeleted,
      refreshVault,
      requireActiveNoteHash,
      setWriteNotice,
    ],
  );

  const handleArchiveNote = useCallback(async () => {
    setNoteActionError(null);
    try {
      const { vaultId, slug, contentHash, relativePath } =
        requireActiveNoteHash();
      const outcome = await archiveNote(vaultId, slug, contentHash);
      forgetResolvedTargets(vaultId);
      setNoteActionDialog(null);
      setWriteNotice(describeWriteOutcome(outcome));
      await refreshVault();
      if (outcome.slug) {
        navigate(
          `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
          {
            replace: true,
            state: noteMovedHere(relativePath, outcome.relative_path),
          },
        );
        if (outcome.slug !== slug) {
          onNoteDeleted?.(vaultId, slug);
        }
      }
    } catch (error) {
      if (handleDemoRefusal(error)) {
        return;
      }
      setNoteActionError(describeWriteFailure(error, "Archive failed"));
    }
  }, [
    handleDemoRefusal,
    navigate,
    onNoteDeleted,
    refreshVault,
    requireActiveNoteHash,
    setWriteNotice,
  ]);

  // Undo can be pressed long after its delete, in another scope, and must then
  // reload what is on screen now.
  const refreshVaultRef = useRef(refreshVault);
  refreshVaultRef.current = refreshVault;
  // The Undo last offered or pressed. One still running when another note is
  // deleted must not take that delete's notice, or the reader, away.
  const latestUndoRef = useRef<WriteNoticeAction | null>(null);

  // The button on the notice a delete leaves (#848). It names the delete by
  // Vault and trashed path, so it still works from any other page.
  const undoAction = useCallback(
    (vaultId: VaultId, trashedPath: string): WriteNoticeAction => {
      const action: WriteNoticeAction = {
        label: "Undo",
        run: async () => {
          latestUndoRef.current = action;
          try {
            const outcome = await undoDelete(vaultId, trashedPath);
            forgetResolvedTargets(vaultId);
            const superseded = latestUndoRef.current !== action;
            if (!superseded) {
              setWriteNotice(describeUndoneDelete(outcome));
            }
            await refreshVaultRef.current();
            if (outcome.slug && !superseded) {
              // `restored`: the address can be the one on screen, held by a
              // note of the same name since the delete.
              navigate(
                `/v/${encodeURIComponent(outcome.vault_id)}/n/${encodeURIComponent(outcome.slug)}`,
                { state: { restored: true } },
              );
            }
          } catch (error) {
            if (handleDemoRefusal(error)) {
              return;
            }
            // The button stays for a refusal that can pass, such as another
            // note at the old path or a server out of reach.
            setWriteNotice(
              describeWriteFailure(error, "Undo failed"),
              isUndoUnavailableError(error) ? undefined : action,
            );
          }
        },
      };
      latestUndoRef.current = action;
      return action;
    },
    [handleDemoRefusal, navigate, setWriteNotice],
  );

  const handleDeleteNote = useCallback(async () => {
    setNoteActionError(null);
    try {
      const { vaultId, slug, contentHash } = requireActiveNoteHash();
      const outcome = await deleteNote(vaultId, slug, contentHash);
      forgetResolvedTargets(vaultId);
      setNoteActionDialog(null);
      setWriteNotice(
        describeWriteOutcome(outcome),
        outcome.trashed_path
          ? undoAction(vaultId, outcome.trashed_path)
          : undefined,
      );
      // Leave the deleted note's address before anything else: while the
      // collection reloaded, the page it left open re-read a note that was
      // gone and showed "Note not found", and stayed there when the reload
      // failed (#844).
      onNoteDeleted?.(vaultId, slug);
      navigate("/");
      await refreshVault();
    } catch (error) {
      if (handleDemoRefusal(error)) {
        return;
      }
      setNoteActionError(describeWriteFailure(error, "Delete failed"));
    }
  }, [
    handleDemoRefusal,
    navigate,
    onNoteDeleted,
    refreshVault,
    requireActiveNoteHash,
    setWriteNotice,
    undoAction,
  ]);

  // Create starts on the Vault the writer clicked in, falling back to the one
  // holding the open note. Every other action addresses the open note, so it
  // can only concern that note's own Vault.
  const noteActionInitialVaultId =
    noteActionDialog === "create"
      ? (createTargetVaultId ??
        resolvePrimaryVaultId(activeNote?.vaultId, vaults))
      : activeNote?.vaultId;

  return {
    noteActionDialog,
    noteActionError,
    noteActionInitialFolder,
    noteActionInitialName,
    noteActionInitialVaultId,
    openCreateDialog,
    openActionDialog,
    closeNoteActionDialog,
    handleCreateNote,
    restoreCreateDraft,
    handleRenameNote,
    handleMoveNote,
    handleArchiveNote,
    handleDeleteNote,
  };
}
