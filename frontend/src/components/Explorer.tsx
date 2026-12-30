import { Link, NavLink } from "react-router-dom";
import { memo, useMemo, type ReactNode } from "react";

import type {
  ExplorerFolder,
  ExplorerFile,
  ExplorerNote,
  RecentNote,
  VaultSummary,
} from "../types";
import { withAccessToken } from "../api/api";
import { useTreeKeys } from "../hooks/useTreeKeys";
import type { TreeMemory } from "../hooks/useTreeMemory";
import { AddIcon, CanvasIcon } from "./icons";
import { UiPanel, VaultPrefix } from "./ui";
import { pathToNoteIdentity, type NoteIdentity } from "../lib/notePath";

/** Section header: `01 · RECENT · ──── · 04`, per §05 of the design system.
 * `slot`, when given, replaces the plain mono `count` with arbitrary
 * trailing content (the count-or-condition slot, #142); `disabled` marks a
 * collapsible head `aria-disabled` and inert without removing it from the
 * tab order (#116's precedent, same as the rail's Settings slot). */
export function SideHead({
  label,
  count,
  slot,
  collapsible,
  open,
  controls,
  onToggle,
  disabled,
  linkTo,
  linkTitle,
  className,
}: {
  label: string;
  count?: number;
  slot?: ReactNode;
  collapsible?: boolean;
  open?: boolean;
  controls?: string;
  onToggle?: () => void;
  disabled?: boolean;
  /** Where the head leads when it has nothing to unfold. An unavailable
   * Vault's head was greyed and dead, with the reason and Try again only on
   * its Settings page (#844, chosen 2026-12-23). */
  linkTo?: string;
  linkTitle?: string;
  className?: string;
}) {
  const inner = (
    <>
      {collapsible ? <span className="side-caret" aria-hidden="true" /> : null}
      <span className="side-label">{label}</span>
      <span className="side-rule" />
      {slot !== undefined ? (
        slot
      ) : count === undefined ? null : (
        <span className="side-count">{String(count).padStart(2, "0")}</span>
      )}
    </>
  );

  const classes = className ? `side-head ${className}` : "side-head";

  if (!collapsible) {
    return <div className={classes}>{inner}</div>;
  }

  if (linkTo) {
    return (
      <NavLink className={`${classes} is-link`} to={linkTo} title={linkTitle}>
        {inner}
      </NavLink>
    );
  }

  return (
    <button
      type="button"
      className={classes}
      data-open={open}
      aria-expanded={disabled ? undefined : open}
      aria-disabled={disabled || undefined}
      aria-controls={controls}
      onClick={disabled ? undefined : onToggle}
    >
      {inner}
    </button>
  );
}

export function RecentNotesList({
  notes,
  onNavigate,
  collapsed,
  onToggleCollapsed,
  vaults,
}: {
  notes: RecentNote[];
  onNavigate: () => void;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  vaults: VaultSummary[];
}) {
  // A note whose Vault has left the collection cannot be opened — its link
  // resolves to "Vault definition was not found" — and it has no name to show
  // but its own raw UUID. Drop those rather than offer a dead row. Discovery
  // in flight leaves `vaults` a temporary `[]`, which would empty the list on
  // every load, so filter only once the real collection has arrived.
  const known =
    vaults.length === 0
      ? notes
      : notes.filter((note) =>
          vaults.some((vault) => vault.vault_id === note.vaultId),
        );
  if (known.length === 0) {
    return null;
  }
  const recent = known.slice(0, 5);
  // This is a viewing history, not a collection read: it spans Vaults
  // whatever the browsing scope is, so provenance follows the Vault count
  // alone. Keying it to `scope === "all"` stripped the prefix at a narrowed
  // scope while other Vaults' rows stayed listed (#334).
  const showVaultPrefix = vaults.length > 1;

  return (
    <UiPanel className="recent-notes" data-testid="recent-notes">
      <SideHead
        label="Recently viewed"
        count={recent.length}
        collapsible
        open={!collapsed}
        controls="recent-notes-list"
        onToggle={onToggleCollapsed}
      />
      {collapsed ? null : (
        <ul id="recent-notes-list" className="tree root-tree">
          {recent.map((note, index) => (
            // A slug is unique only within its Vault (#137).
            <li key={`${note.vaultId}-${note.slug}`} className="note-item">
              {/* No active-note class here. The highlight is canonical in the
                  tree only; applying it in several lists at once is the bug
                  issue #12 reported. */}
              <NavLink
                className="note-link"
                to={`/v/${encodeURIComponent(note.vaultId)}/n/${note.slug}`}
                onClick={onNavigate}
                title={`${note.relativePath}.md`}
              >
                <span className="idx" aria-hidden="true">
                  {String(index + 1).padStart(3, "0")}
                </span>
                {showVaultPrefix ? (
                  <VaultPrefix
                    name={
                      vaults.find((vault) => vault.vault_id === note.vaultId)
                        ?.name ?? note.vaultId
                    }
                  />
                ) : null}
                <span className="note-label">{note.title}</span>
              </NavLink>
            </li>
          ))}
        </ul>
      )}
    </UiPanel>
  );
}

/** A change to the folder-open record, applied by its owner to the latest
 * state. Two folders toggling in one batch each get the other's write, which
 * a whole next record built from a render's snapshot would drop (#305). */
export type ExpandedFoldersUpdate = (
  previous: Record<string, boolean>,
) => Record<string, boolean>;

/** The sidebar's folder tree. For the keyboard and a screen reader it is a
 * tree (#847): `useTreeKeys` moves between its rows and keeps one of them the
 * Tab stop, and it reads the rows from the markup below, so the roles here are
 * what the keys work from as well as what is announced. */
export function FolderTree({
  root,
  label,
  currentPath,
  expandedFolders,
  onExpandedFoldersChange,
  memory,
  writeEnabled,
  onCreateNoteInFolder,
}: {
  root: ExplorerFolder;
  /** What a screen reader calls the tree: the head it sits under. */
  label: string;
  currentPath: string;
  expandedFolders: Record<string, boolean>;
  onExpandedFoldersChange: (update: ExpandedFoldersUpdate) => void;
  memory: TreeMemory;
  writeEnabled: boolean;
  onCreateNoteInFolder: (folderPath: string) => void;
}) {
  const { closedByReader, setClosedByReader, lastRowsRef } = memory;
  const treeKeys = useTreeKeys(label, lastRowsRef);
  // Keyed on the pathname: `pathToNoteIdentity` returns a fresh object every
  // call, so depending on that would walk the whole tree on every render.
  const openNote = useMemo(
    () => pathToNoteIdentity(currentPath),
    [currentPath],
  );
  const activePathFolders = useMemo(
    () => collectAncestorFolderPaths(root, openNote),
    [openNote, root],
  );

  // Above the open note the record has no say: it is kept apart for each
  // scope, and another scope's would open a folder the reader just closed.
  const isFolderOpen = (path: string) =>
    activePathFolders.has(path)
      ? !closedByReader.has(path)
      : expandedFolders[path] === true;

  const onToggleFolder = (path: string) => {
    const open = !isFolderOpen(path);
    // Showing a note's folders is temporary and never saved (#365), so a
    // close above the open note is remembered apart from the record. Only a
    // folder above that note: another Vault's folder may share its path.
    if (activePathFolders.has(path)) {
      setClosedByReader(path, !open);
    }
    onExpandedFoldersChange((previous) => ({ ...previous, [path]: open }));
  };

  return (
    <ul className="tree root-tree" role="tree" aria-label={label} {...treeKeys}>
      <FolderContents
        folder={root}
        folderPath=""
        level={1}
        openNote={openNote}
        isFolderOpen={isFolderOpen}
        writeEnabled={writeEnabled}
        onCreateNoteInFolder={onCreateNoteInFolder}
        onToggleFolder={onToggleFolder}
      />
    </ul>
  );
}

type FolderRowsProps = {
  folder: ExplorerFolder;
  folderPath: string;
  /** Depth in the tree, counted from 1 as `aria-level` does. */
  level: number;
  openNote: NoteIdentity | null;
  isFolderOpen: (path: string) => boolean;
  writeEnabled: boolean;
  onCreateNoteInFolder: (folderPath: string) => void;
  onToggleFolder: (path: string) => void;
};

/** A folder's rows in their one order: folders, notes, then files. */
function FolderContents({ folder, folderPath, ...shared }: FolderRowsProps) {
  return (
    <>
      {folder.folders.map((child) => (
        <FolderNode
          key={`folder-${child.name}`}
          {...shared}
          folder={child}
          folderPath={folderPath ? `${folderPath}/${child.name}` : child.name}
        />
      ))}
      {folder.notes.map((note, index) => (
        <NoteNode
          key={note.slug}
          note={note}
          index={index}
          level={shared.level}
          isOpenNote={isNote(note, shared.openNote)}
        />
      ))}
      {folder.files?.map((file) => (
        <FileNode
          key={`file-${file.vault_id}-${file.relative_path}`}
          file={file}
          level={shared.level}
        />
      ))}
    </>
  );
}

function FolderNode(props: FolderRowsProps) {
  const {
    folder,
    folderPath,
    level,
    isFolderOpen,
    writeEnabled,
    onCreateNoteInFolder,
    onToggleFolder,
  } = props;
  const open = isFolderOpen(folderPath);

  return (
    <li className="folder-item" role="none">
      {/* Not a <details>: its summary has a role of its own, which cannot
          also say the row's level in the tree. */}
      <div
        className="folder-row"
        role="treeitem"
        aria-level={level}
        aria-expanded={open}
        aria-label={folder.name}
        tabIndex={-1}
        data-row-key={`folder:${folderPath}`}
        title={folderPath}
        onClick={() => onToggleFolder(folderPath)}
      >
        <span className="folder-label">{folder.name}</span>
        {writeEnabled ? (
          <button
            type="button"
            className="folder-new-note"
            tabIndex={-1}
            aria-label={`New note in ${folderPath}`}
            title={`New note in ${folderPath}`}
            onClick={(event) => {
              event.stopPropagation();
              onCreateNoteInFolder(folderPath);
            }}
          >
            <AddIcon />
          </button>
        ) : null}
      </div>
      {/* A closed folder renders nothing inside it: on a whole Vault that is
          the difference between a handful of rows and one per note. The cost
          is that find-in-page does not reach a note in a closed folder; the
          in-app search does. */}
      {open ? (
        <ul className="tree" role="group">
          <FolderContents {...props} level={level + 1} />
        </ul>
      ) : null}
    </li>
  );
}

/** Memoised, as `FileNode` is: a toggled folder renders the whole tree again,
 * and with a few thousand rows open the links are what takes the time (#847). */
const NoteNode = memo(function NoteNode({
  note,
  index,
  level,
  isOpenNote,
}: {
  note: ExplorerNote;
  index: number;
  level: number;
  isOpenNote: boolean;
}) {
  const to = `/v/${encodeURIComponent(note.vault_id)}/n/${note.slug}`;
  return (
    <li className="note-item" role="none">
      <Link
        className={isOpenNote ? "note-link active-note" : "note-link"}
        role="treeitem"
        aria-level={level}
        aria-current={isOpenNote ? "page" : undefined}
        tabIndex={-1}
        data-row-key={`note:${to}`}
        to={to}
        title={`${note.title}.md`}
      >
        {/* §05: folders carry the caret, notes carry a mono index. This is what
            tells the two row kinds apart without changing size or weight. */}
        <span className="idx" aria-hidden="true">
          {String(index + 1).padStart(3, "0")}
        </span>
        <span className="note-label">{note.title}</span>
      </Link>
    </li>
  );
});

/**
 * A canvas, listed after its folder's notes. Hatchdoor does not draw one, so
 * the row is a download and not a place to go (ADR-53): a plain link the
 * browser saves, never a route.
 */
const FileNode = memo(function FileNode({
  file,
  level,
}: {
  file: ExplorerFile;
  level: number;
}) {
  return (
    <li className="note-item" role="none">
      <a
        className="note-link file-link"
        role="treeitem"
        aria-level={level}
        tabIndex={-1}
        data-row-key={`file:${file.vault_id}/${file.relative_path}`}
        href={withAccessToken(
          `/api/v1/vaults/${encodeURIComponent(file.vault_id)}/assets/${file.relative_path
            .split("/")
            .map(encodeURIComponent)
            .join("/")}`,
        )}
        download={file.name}
        title={`Download ${file.name}`}
      >
        {/* §05: where a note carries its mono index, a file carries a glyph. */}
        <span className="idx file-glyph" aria-hidden="true">
          <CanvasIcon />
        </span>
        <span className="note-label">{file.name}</span>
      </a>
    </li>
  );
});

function isNote(note: ExplorerNote, identity: NoteIdentity | null): boolean {
  return note.slug === identity?.slug && note.vault_id === identity.vaultId;
}

function collectAncestorFolderPaths(
  root: ExplorerFolder,
  current: NoteIdentity | null,
): Set<string> {
  const paths = new Set<string>();
  if (!current) {
    return paths;
  }

  const visit = (folder: ExplorerFolder, folderPath: string): boolean => {
    if (folder.notes.some((note) => isNote(note, current))) {
      paths.add(folderPath);
      return true;
    }

    for (const child of folder.folders) {
      const childPath = `${folderPath}/${child.name}`;
      if (visit(child, childPath)) {
        paths.add(folderPath);
        return true;
      }
    }

    return false;
  };

  for (const folder of root.folders) {
    visit(folder, folder.name);
  }

  return paths;
}
