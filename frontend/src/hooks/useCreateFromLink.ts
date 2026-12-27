import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { readJson } from "../api/apiError";
import {
  newNoteFromLink,
  type NoteLinkRef,
} from "../components/note-page/missingLinks";
import { collectFolderPaths } from "../lib/folderPaths";
import { attributeVaultTree } from "../lib/vaultTrees";
import type { VaultId, VaultReadProjection, WireVaultTree } from "../types";
import type { SetWriteNotice } from "./useWriteMode";

export const LINK_CHECK_FAILED =
  "Could not reach the Hatchdoor server to look this link up. Try again when the connection is back.";

/**
 * Opens the New note dialog for a link to a note that does not exist (#851).
 *
 * The folder a link names is read against the Vault's own folders. The sidebar
 * holds those of the Vaults in scope only, and a note outside it opens all the
 * same, so its Vault's folders are fetched then. The dialog this opens gets
 * them too, in `foldersByVault`, the sidebar's lists and the fetched ones; any
 * other dialog must not, since nothing keeps the fetched ones current.
 */
export function useCreateFromLink({
  folderPathsByVault,
  dialogOpen,
  openCreateDialog,
  setWriteNotice,
}: {
  folderPathsByVault: Record<VaultId, string[]>;
  /** A dialog that takes the keyboard is open: a note action's, or search. */
  dialogOpen: boolean;
  openCreateDialog: (folder: string, vaultId: VaultId, name: string) => void;
  setWriteNotice: SetWriteNotice;
}) {
  const [fetched, setFetched] = useState<Record<VaultId, string[]>>({});
  const foldersByVault = useMemo(
    () => ({ ...fetched, ...folderPathsByVault }),
    [fetched, folderPathsByVault],
  );
  const dialogOpenRef = useRef(dialogOpen);
  useEffect(() => {
    dialogOpenRef.current = dialogOpen;
  }, [dialogOpen]);

  const createNoteFromLink = useCallback(
    async (vaultId: VaultId, link: NoteLinkRef, notePath: string) => {
      const page = window.location.pathname;
      // The answers take a moment: a dialog opened since, or another page, is
      // what the person is doing now.
      const movedOn = () =>
        dialogOpenRef.current || window.location.pathname !== page;
      let folders = folderPathsByVault[vaultId];
      if (!folders) {
        try {
          folders = await readFolders(vaultId);
        } catch {
          if (!movedOn()) {
            setWriteNotice(LINK_CHECK_FAILED);
          }
          return;
        }
        const read = folders;
        setFetched((current) => ({ ...current, [vaultId]: read }));
      }
      if (movedOn()) {
        return;
      }
      const asked = newNoteFromLink(link, notePath, folders);
      if (asked) {
        openCreateDialog(asked.folder, vaultId, asked.name);
      }
    },
    [folderPathsByVault, openCreateDialog, setWriteNotice],
  );

  return { createNoteFromLink, foldersByVault };
}

async function readFolders(vaultId: VaultId): Promise<string[]> {
  const projection = await readJson<VaultReadProjection<WireVaultTree[]>>(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/tree`,
    "Failed loading folders",
  );
  const tree = projection.data
    .map(attributeVaultTree)
    .find((candidate) => candidate.vault_id === vaultId);
  if (!tree) {
    throw new Error("The Vault did not answer.");
  }
  return collectFolderPaths(tree.tree);
}
