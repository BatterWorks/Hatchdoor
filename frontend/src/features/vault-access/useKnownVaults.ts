import {
  getVaultCollectionSnapshot,
  useVaultCollection,
  type VaultCollectionState,
} from "../../vaults";

const knownIn = ({
  allVaults,
  unreadableVaults,
  readState,
  recovery,
}: VaultCollectionState) => ({
  vaults: [...allVaults, ...unreadableVaults],
  isListRead: readState !== "loading" && readState !== "error" && !recovery,
});

/** Every Vault the reader may know of: what they can open and what they
 * manage. `isListRead` is false while the list could not be read. Nothing can
 * be said then of who reaches what, and an empty list is no answer. */
export const useKnownVaults = () => knownIn(useVaultCollection());

/** The same at this moment, for a change that waited for another. */
export const knownVaultsNow = () => knownIn(getVaultCollectionSnapshot());
