import type { GrantLevel, VaultId } from "../../types";
import { joinNames } from "../signing-in";
import { levelOf, useKnownVaults } from "../vault-access";
import type { KeyOwner, KeyVaults } from "./agentKeys";

/** A Vault its person reaches, which a key of theirs can be limited to. */
export type KeyVault = { id: VaultId; name: string; level: GrantLevel };

/** The Vaults somebody reaches, as far as the reader can tell. */
export function useVaultsOf({ id, you }: Pick<KeyOwner, "id" | "you">): {
  vaults: KeyVault[];
  isListRead: boolean;
} {
  const { vaults, isListRead } = useKnownVaults();
  return {
    isListRead,
    vaults: vaults.flatMap(({ vault_id, name, access }) => {
      const level = access && (you ? access.level : levelOf(access, id));
      return level
        ? [
            {
              id: vault_id,
              name,
              level: level === "read" ? ("read" as const) : "read_write",
            },
          ]
        : [];
    }),
  };
}

/** The names of the picked Vaults, as "Garden plans and House papers". `null`
 * while they cannot be told. */
export function useNamesOf(): (vaults: KeyVaults) => string | null {
  const { vaults } = useKnownVaults();
  return (reached) => {
    if (reached === "every") {
      return null;
    }
    const names = vaults
      .filter(({ vault_id }) => reached.picked.includes(vault_id))
      .map(({ name }) => name);
    return names.length > 0 ? joinNames(names) : null;
  };
}
