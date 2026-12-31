// Who can open a Vault, as the reader changes it. What is known of it comes
// with the Vault itself (`access` in `GET /api/v1/vaults`), which is read again
// after every change.

import type {
  GrantLevel,
  VaultAccess,
  VaultId,
  VaultSummary,
} from "../../types";
import { refreshVaultCollection } from "../../vaults";
import { send, type Refusal } from "../signing-in";
import type { Holder, Level } from "./reach";

export const LEVELS: Record<GrantLevel, string> = {
  read: "Read",
  read_write: "Read and write",
};

/** The same, with what an owner has. */
export const LEVEL_WORDS: Record<Level, string> = {
  ...LEVELS,
  owner: "Owner",
};

/** "read and change", to go after "You can". */
export const canDo = (level: VaultAccess["level"]) =>
  level === "read" ? "read" : "read and change";

/** Whether the reader decides about a Vault. Where nobody signs in, there is
 * nobody to keep out. */
export const manages = ({ access }: VaultSummary) => access?.manages ?? true;

/** Whether the reader opens its notes. An admin may only manage it. */
export const canRead = ({ access }: VaultSummary) =>
  !access || access.level !== undefined;

/** Whether the reader changes its notes, as far as sharing goes. */
export const canChange = ({ access }: VaultSummary) =>
  !access || access.level === "owner" || access.level === "read_write";

/** Whose a Vault is, for the line under its name. */
export const whose = ({ owner }: VaultAccess) =>
  !owner ? "No owner" : owner.you ? "Yours" : `${owner.sign_in_name} owns it`;

async function change(
  vaultId: VaultId,
  holder: Holder,
  body: object,
  method: "PUT" | "DELETE",
): Promise<Refusal | null> {
  const who =
    "group_id" in holder
      ? `groups/${encodeURIComponent(holder.group_id)}`
      : encodeURIComponent(holder.person_id);
  const answer = await send(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/access/${who}`,
    body,
    method,
  );
  await refreshVaultCollection();
  return answer instanceof Response ? null : answer;
}

/** Share it with somebody or a group, or change what they can do with it. An
 * admin's own ID gives them access. */
export const share = (vaultId: VaultId, holder: Holder, level: GrantLevel) =>
  change(vaultId, holder, { level }, "PUT");

/** Take somebody or a group out of it. One's own ID leaves it. */
export async function stopSharing(
  vaultId: VaultId,
  holder: Holder,
): Promise<Refusal | null> {
  const refusal = await change(vaultId, holder, {}, "DELETE");
  // Out already, which is what was asked for.
  return refusal?.code === "vault_not_shared" ? null : refusal;
}

/** Whether a Vault is the reader's own, as every one is where nobody signs in. */
export const isOwn = ({ access }: VaultSummary): boolean =>
  !access || access.level === "owner";
