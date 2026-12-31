export const SIDEBAR_WIDTH_KEY = "hatchdoor.sidebarWidth";
export const DRAWER_OPEN_KEY = "hatchdoor.drawerOpen";
export const RECENT_NOTES_KEY = "hatchdoor.recentNotes";
export const EXPANDED_FOLDERS_KEY = "hatchdoor.expandedFolders";
export const EXPLORER_SCROLL_TOP_KEY = "hatchdoor.explorerScrollTop";
export const RECENT_NOTES_COLLAPSED_KEY = "hatchdoor.recentNotesCollapsed";
export const SCOPE_ZONE_COLLAPSED_KEY = "hatchdoor.scopeZoneCollapsed";
// Changed on disk is a folding section of the explorer (#530), remembered
// the same way Recently viewed is; folded unless this reads "0".
export const CHANGES_COLLAPSED_KEY = "hatchdoor.changesCollapsed";
// The sign-in name last signed in here, so that the page asking for a
// sign-in again can say whose it was. Forgotten by signing out.
export const SIGNED_IN_AS_KEY = "hatchdoor.signedInAs";
// Set by signing out until the next sign-in, so that a server that goes straight
// to the outside sign-in service does not sign the reader back in at once.
export const SIGNED_OUT_KEY = "hatchdoor.signedOut";
// Where the web app of 2.x kept the token everybody shared. It opens the setup
// page after an update, and is removed once somebody has set Hatchdoor up.
export const TOKEN_OF_2X_KEY = "hatchdoor_web_token";
// The same person's id, which a rename leaves as it is (`lib/appPerson.ts`).
export const SIGNED_IN_ID_KEY = "hatchdoor.signedInId";
export const LAST_NOTE_KEY = "hatchdoor.lastNote";
// Every Vault's own last-viewed note, as `vaultId -> slug`. Switching the
// browsing scope to one Vault reads it to bring back the note that Vault was
// left on, the way LAST_NOTE_KEY restores the last note on a fresh load.
export const LAST_NOTE_BY_VAULT_KEY = "hatchdoor.lastNoteByVault";
export const NOTE_PROPERTIES_COLLAPSED_KEY =
  "hatchdoor.notePropertiesCollapsed";
export const THEME_KEY = "hatchdoor.theme";
// Selected Vault scope (one Vault ID, or "all"), persisted per browser and
// mirrored in the URL. The Scope zone (#138) and the mobile scope row and
// sheet (#145) both read and write it.
export const VAULT_SCOPE_KEY = "hatchdoor.vaultScope";
// The explorer accordion's last-unfolded Vault under `all` (#142), persisted
// per browser the same way VAULT_SCOPE_KEY is.
export const LAST_UNFOLDED_VAULT_KEY = "hatchdoor.lastUnfoldedVault";
// Set once the one-time post-#137 browser-state cleanup
// (clearLegacyNoteScopedBrowserState) has run, so it never repeats and wipe
// state a returning user has legitimately rebuilt since (#151).
export const LEGACY_BROWSER_STATE_CLEARED_KEY =
  "hatchdoor.legacyBrowserStateCleared";
