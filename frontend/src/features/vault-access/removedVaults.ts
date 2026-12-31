// What an admin does about a Vault as a whole (ADR-60): give it to somebody
// else, bring back a removed one, delete the files of one, and take one whose
// folder is gone off the list.

import { useCallback, useEffect, useState } from "react";

import { apiFetch } from "../../api/api";
import type { VaultId } from "../../types";
import {
  fetchRegistryRevision,
  refreshVaultCollection,
  useVaultCollection,
} from "../../vaults";
import { NOT_REACHED, send, type Refusal } from "../signing-in";

export type RemovedVault = {
  vault_id: VaultId;
  name: string;
  removed_at: string;
  /** Whose it is when it comes back, `null` when they were removed. */
  owner: { person_id: string; sign_in_name: string } | null;
  /** A public demo leaves it out. */
  folder?: string;
  folder_present: boolean;
};

/** A large folder on its way to another disk takes longer than a read. */
const FOLDER_TIMEOUT_MS = 30 * 60_000;

/** What a refusal says after a change to a folder. No answer is no refusal
 * then: the server goes on with a large folder after the page gave up. */
const orStillBusy = (refusal: Refusal): Refusal =>
  refusal === NOT_REACHED
    ? {
        ...NOT_REACHED,
        message:
          "The server didn't answer. It may still be busy with the folder: look here again in a few minutes before you try again.",
      }
    : refusal;

/** The Vaults that were removed, `null` until the server said so and for
 * whoever is no admin. `reload` reads them again after a change. */
export function useRemovedVaults(isAdmin: boolean): {
  removed: RemovedVault[] | null;
  reload: () => Promise<void>;
} {
  const { registryRevision } = useVaultCollection();
  const [removed, setRemoved] = useState<RemovedVault[] | null>(null);
  const reload = useCallback(async () => {
    try {
      const response = await apiFetch("/api/v1/removed-vaults");
      if (response.ok) {
        const listed = (await response.json()) as { vaults: RemovedVault[] };
        setRemoved(listed.vaults);
      }
    } catch {
      // Away. The page shows what it has.
    }
  }, []);
  useEffect(() => {
    if (isAdmin) {
      void reload();
    }
  }, [isAdmin, registryRevision, reload]);
  return { removed: isAdmin ? removed : null, reload };
}

/** Send a change that has to know the list of Vaults as it is now. */
async function change(
  url: string,
  body: object,
  method: "POST" | "PUT",
): Promise<Response | Refusal> {
  const revision = await fetchRegistryRevision();
  if (revision === null) {
    // Nothing was sent, unlike a refusal that is NOT_REACHED itself.
    return { ...NOT_REACHED };
  }
  const answer = await send(
    url,
    { expected_registry_revision: revision, ...body },
    method,
    FOLDER_TIMEOUT_MS,
  );
  await refreshVaultCollection();
  return !(answer instanceof Response) &&
    answer.code === "registry_revision_conflict"
    ? {
        ...answer,
        message: "The list of Vaults changed elsewhere just now. Try again.",
      }
    : answer;
}

const refusalOf = (answer: Response | Refusal): Refusal | null =>
  answer instanceof Response ? null : answer;

/** `leftBehind`: the folder it was copied from, when some of that could not be
 * removed. */
export async function giveVault(
  vaultId: VaultId,
  personId: string,
): Promise<{ leftBehind: string | null } | Refusal> {
  const answer = await change(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/owner`,
    { person_id: personId },
    "PUT",
  );
  if (!(answer instanceof Response)) {
    return orStillBusy(answer);
  }
  const given = (await answer.json().catch(() => ({}))) as {
    left_behind?: string;
  };
  return { leftBehind: given.left_behind ?? null };
}

const removedVaultUrl = ({ vault_id }: RemovedVault) =>
  `/api/v1/removed-vaults/${encodeURIComponent(vault_id)}`;

export const bringBack = async (vault: RemovedVault) =>
  refusalOf(await change(`${removedVaultUrl(vault)}/bring-back`, {}, "POST"));

/** For one whose folder is gone. */
export const takeOffTheList = async (vault: RemovedVault) =>
  refusalOf(await send(removedVaultUrl(vault), {}, "DELETE"));

export async function deleteFiles(
  vault: RemovedVault,
  proof?: string,
): Promise<Refusal | null> {
  const answer = await send(
    `${removedVaultUrl(vault)}/delete-files`,
    { proof },
    "POST",
    FOLDER_TIMEOUT_MS,
  );
  return answer instanceof Response ? null : orStillBusy(answer);
}
