import { useState } from "react";

import type { VaultAccess, VaultSummary } from "../../types";
import { movesBetween, type Moves } from "./reach";

/** What a change would take away, Vault by Vault. */
export type Effect = { vault: VaultSummary; moves: Moves };

/** The Vaults where `change` makes somebody lose the Vault or drop to read. */
export const effectsOf = (
  vaults: VaultSummary[],
  change: (access: VaultAccess) => VaultAccess,
): Effect[] =>
  vaults.flatMap((vault) => {
    if (!vault.access) {
      return [];
    }
    const moves = movesBetween(vault.access, change(vault.access));
    return moves.lose.length > 0 || moves.drop.length > 0
      ? [{ vault, moves }]
      : [];
  });

/** `effects`, held as they were from when the change is sent: the list is read
 * again before the dialog that shows them closes. */
export function useHeldEffects(effects: Effect[]) {
  const [held, setHeld] = useState<Effect[] | null>(null);
  return {
    effects: held ?? effects,
    hold: () => setHeld(effects),
    letGo: () => setHeld(null),
  };
}
