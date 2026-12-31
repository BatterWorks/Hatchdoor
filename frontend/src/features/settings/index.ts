// What other features may use from Settings. Settings' own screens are
// imported by the shell directly.
export { CopyLine } from "./CopyLine";
export { FolderPicker } from "./FolderPicker";
export { OpenLine, SettingsLine } from "./OpenLine";
export { formatWhen } from "./relativeTime";
export { BackLink, KeptNotice, SettingsPart, type Back } from "./SettingsPart";
export { SettingsModal } from "./SettingsModal";
export { UnsavedAreLost } from "./UnsavedAreLost";
export { useHasUnsavedSettings } from "./unsavedSettings";
export { NoHomeFolders } from "./NoHomeFolders";
export { createVault, folderSource } from "./vaultCreation";
export { patchSettings, saveProved, switchAgents } from "./settingsApi";
export {
  ALL_SIDEBAR_SECTIONS,
  DEFAULT_NOTE_WIDTH,
  useLayoutSettings,
  type NoteWidth,
  type SidebarSections,
} from "./layoutSettings";
